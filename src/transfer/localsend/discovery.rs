use super::{Info, PORT, Peer, Shared, lan_address, peer_client};
use anyhow::{Context, Result, bail, ensure};
use if_addrs::{IfAddr, IfOperStatus};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    future::pending,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::net::UdpSocket;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const TARGET: SocketAddrV4 = SocketAddrV4::new(GROUP, PORT);
const REGISTER_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Multicast {
    interfaces: Vec<Ipv4Addr>,
    receiver: Option<UdpSocket>,
    senders: Vec<UdpSocket>,
}

impl Multicast {
    fn refresh(&mut self, state: &Shared) {
        let mut interfaces = interfaces();
        if interfaces.is_empty() {
            interfaces.push(Ipv4Addr::UNSPECIFIED);
        }
        if self.interfaces == interfaces && self.receiver.is_some() && !self.senders.is_empty() {
            return;
        }
        self.receiver = None;
        self.senders.clear();
        let mut addresses = state.interfaces.lock().unwrap();
        *addresses = interfaces
            .iter()
            .copied()
            .filter(|ip| !ip.is_unspecified())
            .collect();
        drop(addresses);

        let result = listener(&interfaces);
        if let Err(error) = &result {
            if self.interfaces != interfaces {
                state
                    .log
                    .add(format_args!("LocalSend · UDP {PORT}: {error}"));
            }
        }
        self.receiver = result.ok();
        self.senders = interfaces
            .iter()
            .filter_map(|ip| sender(*ip).ok())
            .collect();
        self.interfaces = interfaces;
    }

    async fn announce(&self, info: &Info, announce: bool) {
        let mut outgoing = info.clone();
        outgoing.announce = Some(announce);
        let bytes = serde_json::to_vec(&outgoing).expect("serialize LocalSend announcement");
        for sender in &self.senders {
            let _ = sender.send_to(&bytes, TARGET).await;
        }
    }

    async fn receive(&self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        match &self.receiver {
            Some(socket) => socket.recv_from(buffer).await,
            None => pending().await,
        }
    }
}

fn interfaces() -> Vec<Ipv4Addr> {
    // Include Wi-Fi even when a VPN or Ethernet owns the default route.
    let mut addresses = BTreeSet::new();
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        if !matches!(
            interface.oper_status,
            IfOperStatus::Up | IfOperStatus::Unknown
        ) {
            continue;
        }
        if let IfAddr::V4(address) = interface.addr {
            if !address.ip.is_loopback() && !address.ip.is_unspecified() {
                addresses.insert(address.ip);
            }
        }
    }
    if addresses.is_empty() {
        addresses.extend(crate::server::local_ip());
    }
    addresses.into_iter().collect()
}

fn socket() -> io::Result<socket2::Socket> {
    socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
}

fn listener(interfaces: &[Ipv4Addr]) -> io::Result<UdpSocket> {
    let socket = socket()?;
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())?;
    let mut joined = false;
    let mut error = None;
    for ip in interfaces {
        match socket.join_multicast_v4(&GROUP, ip) {
            Ok(()) => joined = true,
            Err(cause) => error = Some(cause),
        }
    }
    if !joined {
        if let Some(error) = error {
            return Err(error);
        }
    }
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

fn sender(ip: Ipv4Addr) -> io::Result<UdpSocket> {
    let socket = socket()?;
    socket.bind(&SocketAddrV4::new(ip, 0).into())?;
    socket.set_multicast_if_v4(&ip)?;
    socket.set_multicast_ttl_v4(1)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

pub(super) async fn run(state: Arc<Shared>) {
    let mut multicast = Multicast::default();
    let mut timer = tokio::time::interval(Duration::from_secs(10));
    let budget = Arc::new(tokio::sync::Semaphore::new(12));
    let (legacy_reply, mut replies) = tokio::sync::mpsc::channel(12);
    let mut buffer = [0u8; 4096];
    loop {
        tokio::select! {
            _ = timer.tick() => {
                multicast.refresh(&state);
                multicast.announce(&state.info, true).await;
            }
            _ = state.refresh.notified() => {
                multicast.receiver = None;
                multicast.refresh(&state);
                multicast.announce(&state.info, true).await;
            }
            Some(()) = replies.recv() => multicast.announce(&state.info, false).await,
            result = multicast.receive(&mut buffer) => {
                let (length, addr) = match result {
                    Ok(packet) => packet,
                    Err(error) => {
                        state.log.add(format_args!("LocalSend · UDP {PORT}: {error}"));
                        multicast.receiver = None;
                        continue;
                    }
                };
                let Ok(info) = serde_json::from_slice::<Info>(&buffer[..length]) else { continue; };
                if !info.announces() {
                    state.remember(addr.ip(), info, false);
                    continue;
                }
                let Ok(permit) = budget.clone().try_acquire_owned() else { continue; };
                let use_legacy_reply = info.announce == Some(true) && matches!(info.version.as_str(), "2.0" | "2.1");
                let Some(peer) = state.remember(addr.ip(), info, true) else { continue; };
                let state = state.clone();
                let reply = legacy_reply.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(error) = dial(&state, &peer).await {
                        state.log.add(format_args!("LocalSend · {} · {error:#}", peer.addr));
                        if use_legacy_reply {
                            let _ = reply.try_send(());
                        }
                    }
                });
            }
        }
    }
}

async fn dial(state: &Shared, peer: &Peer) -> Result<()> {
    let info = peer
        .client(&state.identity)?
        .post(peer.endpoint("register"))
        .timeout(REGISTER_TIMEOUT)
        .json(&state.info)
        .send()
        .await?
        .error_for_status()?
        .json::<Info>()
        .await?;
    if peer
        .info
        .fingerprint
        .eq_ignore_ascii_case(&info.fingerprint)
    {
        state.remember(peer.addr.ip(), info, false);
    }
    Ok(())
}

pub(super) async fn find_at(state: Arc<Shared>, endpoint: SocketAddr) -> Result<Peer> {
    ensure!(
        lan_address(endpoint.ip()) && endpoint.port() != 0,
        "Enter a local IPv4 address"
    );
    // This request identifies the device. File sends use the observed TLS fingerprint.
    for scheme in ["https", "http"] {
        if let Ok(peer) = register_address(&state, endpoint, scheme).await {
            return Ok(peer);
        }
    }
    bail!("LocalSend · {endpoint}")
}

async fn register_address(state: &Shared, endpoint: SocketAddr, scheme: &str) -> Result<Peer> {
    let response = peer_client(&state.identity, scheme == "https", None)?
        .post(format!("{scheme}://{endpoint}{}/register", super::API))
        .timeout(REGISTER_TIMEOUT)
        .json(&state.info)
        .send()
        .await?
        .error_for_status()?;
    let certificate = if scheme == "https" {
        let der = response
            .extensions()
            .get::<reqwest::tls::TlsInfo>()
            .and_then(reqwest::tls::TlsInfo::peer_certificate)
            .context("Missing TLS certificate")?;
        Some(format!("{:X}", Sha256::digest(der)))
    } else {
        None
    };
    let mut info = response.json::<Info>().await?;
    info.protocol = scheme.into();
    info.port = endpoint.port();
    if let Some(fingerprint) = certificate {
        info.fingerprint = fingerprint;
    }
    state
        .remember(endpoint.ip(), info, false)
        .context("Invalid LocalSend device")
}
