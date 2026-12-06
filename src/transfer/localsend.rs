mod receive;
pub use receive::Offer;

use super::{IDLE_TIMEOUT, MAX_BYTES, folders, shared_files};
use crate::{config::Language, server::Log};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    routing::{get, post},
};
use axum_server::{Handle, tls_rustls::RustlsConfig};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use tokio::{net::UdpSocket, runtime::Runtime, task::JoinHandle};
use tokio_util::io::ReaderStream;

const PORT: u16 = 53317;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const PEER_TTL: Duration = Duration::from_secs(45);
const API: &str = "/api/localsend/v2";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub alias: String,
    version: String,
    device_model: Option<String>,
    device_type: Option<String>,
    fingerprint: String,
    port: u16,
    protocol: String,
    #[serde(default)]
    announce: bool,
}

#[derive(Clone)]
pub struct Peer {
    pub info: Info,
    pub addr: SocketAddr,
    seen: Instant,
}

impl Peer {
    pub fn same_device(&self, other: &Self) -> bool {
        self.addr == other.addr && self.info.fingerprint == other.info.fingerprint
    }

    fn endpoint(&self, route: &str) -> String {
        format!("{}://{}{API}/{route}", self.info.protocol, self.addr)
    }

    fn client(&self, identity: &Identity) -> Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .read_timeout(IDLE_TIMEOUT);
        if self.info.protocol == "https" {
            let provider = rustls::crypto::ring::default_provider();
            let algorithms = provider.signature_verification_algorithms;
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(PinnedCert {
                    fingerprint: self.info.fingerprint.clone(),
                    algorithms,
                }))
                .with_client_auth_cert(vec![identity.cert.clone()], identity.key.clone_key())?;
            builder = builder.use_preconfigured_tls(config);
        }
        Ok(builder.build()?)
    }
}

#[derive(Debug)]
struct PinnedCert {
    fingerprint: String,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedCert {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if format!("{:x}", Sha256::digest(certificate.as_ref()))
            .eq_ignore_ascii_case(&self.fingerprint)
        {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "LocalSend certificate does not match discovery".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, certificate, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

struct Identity {
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
}

struct Shared {
    identity: Arc<Identity>,
    info: Info,
    peers: Mutex<HashMap<SocketAddr, Peer>>,
    incoming: Mutex<receive::Incoming>,
    log: Log,
    received: Option<mpsc::Sender<PathBuf>>,
}

impl Shared {
    fn remember(&self, ip: IpAddr, info: Info) -> Option<(Peer, bool)> {
        if !lan_address(ip)
            || info.fingerprint == self.info.fingerprint
            || info.port == 0
            || !info.version.starts_with("2.")
            || !matches!(info.protocol.as_str(), "http" | "https")
            || info.alias.is_empty()
            || info.alias.len() > 128
            || info.alias.chars().any(char::is_control)
            || info.fingerprint.is_empty()
            || info.fingerprint.len() > 128
            || (info.protocol == "https" && !hex_sha256(&info.fingerprint))
        {
            return None;
        }
        let addr = SocketAddr::new(ip, info.port);
        let peer = Peer {
            info,
            addr,
            seen: Instant::now(),
        };
        let mut peers = self.peers.lock().unwrap();
        peers.retain(|_, peer| peer.seen.elapsed() < PEER_TTL);
        if peers.len() >= 128 && !peers.contains_key(&addr) {
            return None;
        }
        let previous = peers.insert(addr, peer.clone());
        let new = previous.is_none_or(|previous| !previous.same_device(&peer));
        Some((peer, new))
    }
}

pub struct LocalSend {
    shared: Arc<Shared>,
    handle: Handle<SocketAddr>,
    listener: JoinHandle<Result<()>>,
    discovery: JoinHandle<()>,
    expiry: JoinHandle<()>,
}

impl LocalSend {
    pub fn start(
        runtime: &Runtime,
        alias: String,
        log: Log,
        received: Option<mpsc::Sender<PathBuf>>,
    ) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))
            .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let key = rcgen::KeyPair::generate()?;
        let mut params = rcgen::CertificateParams::new(vec!["LocalSend".into()])?;
        params.extended_key_usages = vec![
            rcgen::ExtendedKeyUsagePurpose::ServerAuth,
            rcgen::ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let cert = params.self_signed(&key)?;
        let tls = runtime.block_on(RustlsConfig::from_pem(
            cert.pem().into_bytes(),
            key.serialize_pem().into_bytes(),
        ))?;
        let socket = multicast_socket()?;
        let shared = Arc::new(Shared {
            identity: Arc::new(Identity {
                cert: cert.der().clone(),
                key: PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            }),
            info: Info {
                alias,
                version: "2.1".into(),
                device_model: Some("Tranferit".into()),
                device_type: Some("desktop".into()),
                fingerprint: format!("{:X}", Sha256::digest(cert.der().as_ref())),
                port: addr.port(),
                protocol: "https".into(),
                announce: false,
            },
            peers: Mutex::default(),
            incoming: Mutex::default(),
            log,
            received,
        });
        let app = Router::new()
            .nest(
                API,
                Router::new()
                    .route("/info", get(info))
                    .route("/register", post(register))
                    .route("/prepare-upload", post(receive::prepare))
                    .route("/upload", post(receive::upload))
                    .route("/cancel", post(receive::cancel)),
            )
            .layer(DefaultBodyLimit::max(256 * 1024))
            .with_state(shared.clone());
        let handle = Handle::new();
        let server_handle = handle.clone();
        let listener = runtime.spawn(async move {
            axum_server::from_tcp_rustls(listener, tls)?
                .handle(server_handle)
                .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                .await?;
            Ok(())
        });
        let discovery = runtime.spawn(discover(socket, shared.clone()));
        let incoming = shared.clone();
        let expiry = runtime.spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_secs(2));
            loop {
                timer.tick().await;
                incoming.incoming.lock().unwrap().expire();
            }
        });
        Ok(Self {
            shared,
            handle,
            listener,
            discovery,
            expiry,
        })
    }

    pub fn peers(&self) -> Vec<Peer> {
        let peers = self.shared.peers.lock().unwrap();
        let mut result: Vec<Peer> = peers
            .values()
            .filter(|peer| peer.seen.elapsed() < PEER_TTL)
            .cloned()
            .collect();
        result.sort_by(|a, b| a.info.alias.cmp(&b.info.alias).then(a.addr.cmp(&b.addr)));
        result
    }

    pub fn listener_finished(&self) -> bool {
        self.listener.is_finished() || self.discovery.is_finished()
    }

    pub fn set_destination(&self, path: &std::path::Path, lang: Language) -> Result<()> {
        let path = super::destination(path, lang)?;
        self.shared.incoming.lock().unwrap().destination = Some(path);
        Ok(())
    }

    pub fn pending(&self) -> Option<Offer> {
        self.shared.incoming.lock().unwrap().offer()
    }

    pub fn decide(&self, id: &str, allow: bool) {
        self.shared.incoming.lock().unwrap().decide(id, allow);
    }

    pub fn send(
        &self,
        runtime: &Runtime,
        peer: Peer,
        files: Vec<PathBuf>,
        pin: String,
        lang: Language,
    ) -> JoinHandle<Result<usize>> {
        let info = self.shared.info.clone();
        let identity = self.shared.identity.clone();
        runtime.spawn(send_files(peer, info, identity, files, pin, lang))
    }
}

impl Drop for LocalSend {
    fn drop(&mut self) {
        self.shared.incoming.lock().unwrap().session = None;
        self.handle.shutdown();
        self.discovery.abort();
        self.expiry.abort();
        self.listener.abort();
    }
}

fn multicast_socket() -> Result<std::net::UdpSocket> {
    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )?;
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())?;
    let interface = crate::server::local_ip().unwrap_or(Ipv4Addr::UNSPECIFIED);
    socket.join_multicast_v4(&GROUP, &interface)?;
    socket.set_multicast_if_v4(&interface)?;
    socket.set_multicast_ttl_v4(1)?;
    Ok(socket.into())
}

async fn info(State(state): State<Arc<Shared>>) -> Json<Info> {
    Json(state.info.clone())
}

async fn register(
    State(state): State<Arc<Shared>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(info): Json<Info>,
) -> Json<Info> {
    state.remember(addr.ip(), info);
    Json(state.info.clone())
}

async fn discover(socket: std::net::UdpSocket, state: Arc<Shared>) {
    let Ok(socket) = UdpSocket::from_std(socket) else {
        return;
    };
    let socket = Arc::new(socket);
    let group = SocketAddrV4::new(GROUP, PORT);
    let mut announcement = state.info.clone();
    announcement.announce = true;
    let payload = serde_json::to_vec(&announcement).unwrap();
    let mut timer = tokio::time::interval(Duration::from_secs(12));
    let budget = Arc::new(tokio::sync::Semaphore::new(8));
    let mut buffer = [0u8; 4096];
    loop {
        tokio::select! {
            _ = timer.tick() => { let _ = socket.send_to(&payload, group).await; }
            result = socket.recv_from(&mut buffer) => {
                let Ok((length, addr)) = result else { return; };
                let Ok(info) = serde_json::from_slice::<Info>(&buffer[..length]) else { continue; };
                let announce = info.announce;
                let Some((peer, is_new)) = state.remember(addr.ip(), info) else { continue; };
                if announce && is_new {
                    let Ok(permit) = budget.clone().try_acquire_owned() else { continue; };
                    let state = state.clone();
                    let socket = socket.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let registered = async {
                            let response = peer.client(&state.identity)?.post(peer.endpoint("register"))
                                .timeout(Duration::from_secs(4)).json(&state.info).send().await?
                                .error_for_status()?;
                            let info = response.json::<Info>().await?;
                            state.remember(peer.addr.ip(), info);
                            Ok::<(), anyhow::Error>(())
                        }.await;
                        if registered.is_err() {
                            let payload = serde_json::to_vec(&state.info).unwrap();
                            let _ = socket.send_to(&payload, group).await;
                        }
                    });
                } else if announce {
                    let payload = serde_json::to_vec(&state.info).unwrap();
                    let _ = socket.send_to(&payload, group).await;
                }
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    id: String,
    file_name: String,
    size: u64,
    file_type: String,
    sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Prepare {
    info: Info,
    files: BTreeMap<String, FileInfo>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Accepted {
    session_id: String,
    files: BTreeMap<String, String>,
}

async fn send_files(
    peer: Peer,
    info: Info,
    identity: Arc<Identity>,
    paths: Vec<PathBuf>,
    pin: String,
    lang: Language,
) -> Result<usize> {
    let files = tokio::task::spawn_blocking(move || -> Result<Vec<_>> {
        paths
            .iter()
            .map(|path| {
                if path.is_dir() {
                    folders::archive(path)
                } else {
                    shared_files(std::slice::from_ref(path), lang).map(|mut files| files.remove(0))
                }
            })
            .collect()
    })
    .await??;
    ensure!(
        !files.is_empty() && files.len() <= 128,
        "Choose 1 to 128 files or folders"
    );
    let mut manifest = BTreeMap::new();
    for (index, file) in files.iter().enumerate() {
        ensure!(file.size <= MAX_BYTES, "{} exceeds 2 GB", file.name);
        let id = index.to_string();
        manifest.insert(
            id.clone(),
            FileInfo {
                id,
                file_name: file.name.clone(),
                size: file.size,
                file_type: mime_guess::from_path(&file.name)
                    .first_or_octet_stream()
                    .to_string(),
                sha256: None,
            },
        );
    }
    let client = peer.client(&identity)?;
    let mut prepare = client.post(peer.endpoint("prepare-upload"));
    if !pin.is_empty() {
        prepare = prepare.query(&[("pin", pin.as_str())]);
    }
    let response = prepare
        .json(&Prepare {
            info,
            files: manifest,
        })
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        anyhow::bail!(
            "{}",
            lang.text(
                "Thiết bị yêu cầu mã PIN hợp lệ.",
                "The device requires a valid PIN."
            )
        );
    }
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        anyhow::bail!(
            "{}",
            lang.text(
                "Thiết bị đã từ chối nhận.",
                "The device declined the transfer."
            )
        );
    }
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(0);
    }
    let session: Accepted = response.error_for_status()?.json().await?;
    let result = async {
        let mut sent = 0;
        for (id, token) in &session.files {
            let file = files
                .get(id.parse::<usize>()?)
                .context("Unknown LocalSend file ID")?;
            let stream = ReaderStream::new(tokio::fs::File::open(&file.path).await?);
            client
                .post(peer.endpoint("upload"))
                .query(&[
                    ("sessionId", session.session_id.as_str()),
                    ("fileId", id.as_str()),
                    ("token", token.as_str()),
                ])
                .header(reqwest::header::CONTENT_LENGTH, file.size)
                .body(reqwest::Body::wrap_stream(stream))
                .send()
                .await?
                .error_for_status()?;
            sent += 1;
        }
        Ok(sent)
    }
    .await;
    if result.is_err() {
        let _ = client
            .post(peer.endpoint("cancel"))
            .query(&[("sessionId", &session.session_id)])
            .timeout(Duration::from_secs(4))
            .send()
            .await;
    }
    result
}

fn hex_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn lan_address(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip else {
        return false;
    };
    let octets = ip.octets();
    ip.is_private()
        || ip.is_link_local()
        || ip.is_loopback()
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_transfers_to_a_peer_after_approval() -> Result<()> {
        let runtime = Runtime::new()?;
        let root = tempfile::tempdir()?;
        let inbox = root.path().join("inbox");
        std::fs::create_dir(&inbox)?;
        let payload = root.path().join("hello.txt");
        std::fs::write(&payload, b"LocalSend interoperability")?;
        let sender = LocalSend::start(&runtime, "Test sender".into(), Log::default(), None)?;
        let receiver = LocalSend::start(&runtime, "Test receiver".into(), Log::default(), None)?;
        receiver.set_destination(&inbox, Language::English)?;
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let (peer, _) = sender
            .shared
            .remember(ip, receiver.shared.info.clone())
            .unwrap();
        runtime.block_on(async {
            let remote = peer
                .client(&sender.shared.identity)?
                .post(peer.endpoint("register"))
                .json(&sender.shared.info)
                .send()
                .await?
                .error_for_status()?
                .json::<Info>()
                .await?;
            assert_eq!(remote.fingerprint, peer.info.fingerprint);
            assert!(
                receiver
                    .peers()
                    .iter()
                    .any(|peer| peer.info.alias == "Test sender")
            );

            let task = sender.send(
                &runtime,
                peer,
                vec![payload],
                String::new(),
                Language::English,
            );
            let offer = tokio::time::timeout(Duration::from_secs(6), async {
                loop {
                    if let Some(offer) = receiver.pending() {
                        break offer;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await?;
            assert_eq!(offer.count, 1);
            assert_eq!(offer.names, ["hello.txt"]);
            assert!(!inbox.join("hello.txt").exists());
            receiver.decide(&offer.id, true);
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(8), task).await???,
                1
            );
            assert_eq!(
                std::fs::read(inbox.join("hello.txt"))?,
                b"LocalSend interoperability"
            );
            Ok(())
        })
    }
}
