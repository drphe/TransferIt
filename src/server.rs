mod traffic;

use traffic::Traffic;
pub use traffic::TrafficTotals;

use crate::config::{Config, Language, ShareKind};
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use axum_server::{Handle, tls_rustls::RustlsConfig};
use base64::{Engine, engine::general_purpose::STANDARD};
use dav_server::{DavHandler, DavMethodSet, davpath::DavPath, localfs::LocalFs, memls::MemLs};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tokio::runtime::Runtime;

#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<LogState>>);

#[derive(Default)]
struct LogState {
    entries: VecDeque<String>,
    language: Language,
}

impl Log {
    pub fn add(&self, message: impl std::fmt::Display) {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            % 86400;
        if let Ok(mut inner) = self.0.lock() {
            let entries = &mut inner.entries;
            if entries.len() >= 250 {
                entries.pop_front();
            }
            entries.push_back(format!(
                "{:02}:{:02}:{:02} UTC   {message}",
                time / 3600,
                time / 60 % 60,
                time % 60
            ));
        }
    }

    pub fn entries(&self) -> Vec<String> {
        self.0
            .lock()
            .map(|inner| inner.entries.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut inner) = self.0.lock() {
            inner.entries.clear();
        }
    }

    pub fn language(&self) -> Language {
        self.0
            .lock()
            .map(|inner| inner.language)
            .unwrap_or_default()
    }

    pub fn set_language(&self, language: Language) {
        if let Ok(mut inner) = self.0.lock() {
            inner.language = language;
        }
    }
}

struct Mounted {
    base: PathBuf,
    prefix: String,
    dav: DavHandler,
    readonly: bool,
    kind: ShareKind,
}

struct Service {
    root: DavHandler,
    shares: BTreeMap<String, Mounted>,
    credentials: Vec<u8>,
    log: Log,
    _virtual_root: tempfile::TempDir,
    transfers: crate::transfer::Transfers,
}

pub fn is_link(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    info.file_type().is_symlink()
}

fn checked_path(share: &Mounted, url: &str) -> Option<PathBuf> {
    let mut path = DavPath::new(url).ok()?;
    let relative = path.as_bytes().strip_prefix(share.prefix.as_bytes())?;
    if !(relative.is_empty() || relative.starts_with(b"/")) {
        return None;
    }
    #[cfg(windows)]
    {
        let relative = std::str::from_utf8(relative).ok()?;
        if relative.split('/').any(|name| {
            let stem = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            name.ends_with(['.', ' '])
                || name.contains(['\\', ':', '<', '>', '|', '?', '*', '"'])
                || matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                || stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|s| {
                        matches!(
                            s,
                            "0" | "1"
                                | "2"
                                | "3"
                                | "4"
                                | "5"
                                | "6"
                                | "7"
                                | "8"
                                | "9"
                                | "¹"
                                | "²"
                                | "³"
                        )
                    })
        }) {
            return None;
        }
    }
    path.set_prefix(&share.prefix).ok()?;
    let mut absolute = share.base.clone();
    for component in path.as_rel_ospath().components() {
        let Component::Normal(part) = component else {
            return None;
        };
        absolute.push(part);
        match fs::symlink_metadata(&absolute) {
            Ok(info) if is_link(&info) => return None,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(absolute)
}

fn tree_has_no_links(root: &Path) -> std::io::Result<bool> {
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        let info = match fs::symlink_metadata(&path) {
            Ok(info) => info,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && path == root => continue,
            Err(e) => return Err(e),
        };
        if is_link(&info) {
            return Ok(false);
        }
        if info.is_dir() {
            for entry in fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        }
    }
    Ok(true)
}

async fn serve(State(state): State<Arc<Service>>, request: Request) -> Response {
    let method = request.method().clone();
    let path = request.uri().path();
    let uri = if path.starts_with(crate::transfer::PREFIX) {
        crate::transfer::PREFIX.to_owned()
    } else {
        path.to_owned()
    };
    let response = respond(&state, request).await;
    state.log.add(format_args!(
        "{method} {uri}   {}",
        response.status().as_u16()
    ));
    response
}

async fn respond(state: &Service, request: Request) -> Response {
    if request.uri().path().starts_with("/.") {
        if request.uri().path().starts_with(crate::transfer::PREFIX)
            || request.uri().path() == crate::transfer::SCRIPT
        {
            return state
                .transfers
                .respond(request, &state.log)
                .await
                .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
        }
    }
    let authenticated = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        .and_then(|(_, token)| STANDARD.decode(token).ok())
        .is_some_and(|decoded| bool::from(decoded.ct_eq(&state.credentials)));
    if !authenticated {
        return (
            StatusCode::UNAUTHORIZED,
            [(
                header::WWW_AUTHENTICATE,
                "Basic realm=\"MiniWebDAV\", charset=\"UTF-8\"",
            )],
        )
            .into_response();
    }
    let url = request.uri().path();
    if url == crate::library::SCRIPT_PATH && request.method() == "GET" {
        return crate::library::script();
    }
    if url == "/" && request.method() == "GET" {
        let table = request
            .uri()
            .query()
            .is_some_and(|query| query.split('&').any(|item| item == "view=table"));
        return crate::library::landing(
            state
                .shares
                .iter()
                .map(|(name, share)| (name.as_str(), share.kind, share.readonly)),
            table,
        );
    }
    if url == "/" || (url == "*" && request.method() == "OPTIONS") {
        return state.root.handle(request).await.into_response();
    }
    let name = url
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    let Some(share) = state.shares.get(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(source) = checked_path(share, url) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let method = request.method().as_str();
    if source == share.base && !matches!(method, "GET" | "HEAD" | "OPTIONS" | "PROPFIND") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let document = share.kind == ShareKind::Document && matches!(method, "GET" | "HEAD");
    if document && method == "GET" && source.is_dir() {
        let options = crate::library::Options::parse(request.uri().query().unwrap_or_default());
        let base = share.base.clone();
        let name = name.to_owned();
        return tokio::task::spawn_blocking(move || {
            crate::library::render(&source, &base, &name, &options)
        })
        .await
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    if !share.readonly && matches!(method, "COPY" | "MOVE" | "DELETE") {
        let destination = if let Some(destination) = request.headers().get("destination") {
            let path = destination
                .to_str()
                .ok()
                .and_then(|raw| raw.parse::<axum::http::Uri>().ok())
                .and_then(|dest| {
                    let same_host = dest.authority().is_none_or(|authority| {
                        request
                            .headers()
                            .get(header::HOST)
                            .and_then(|h| h.to_str().ok())
                            .is_some_and(|host| host.eq_ignore_ascii_case(authority.as_str()))
                    });
                    same_host
                        .then(|| checked_path(share, dest.path()))
                        .flatten()
                });
            let Some(path) = path.filter(|path| *path != share.base) else {
                return StatusCode::FORBIDDEN.into_response();
            };
            Some(path)
        } else {
            None
        };
        let allowed = tokio::task::spawn_blocking(move || {
            tree_has_no_links(&source).unwrap_or(false)
                && destination.is_none_or(|path| tree_has_no_links(&path).unwrap_or(false))
        })
        .await
        .unwrap_or(false);
        if !allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
        return share.dav.handle(request).await.into_response();
    }
    let attachment = document
        && source.is_file()
        && !source
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    let mut response = share.dav.handle(request).await.into_response();
    if document && response.status().is_success() {
        response
            .headers_mut()
            .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
        if attachment {
            response
                .headers_mut()
                .insert(header::CONTENT_DISPOSITION, "attachment".parse().unwrap());
        }
    }
    response
}

struct Mdns {
    daemon: mdns_sd::ServiceDaemon,
    service: String,
}

impl Mdns {
    fn info(hostname: &str, port: u16, https: bool) -> Result<mdns_sd::ServiceInfo> {
        let kind = if https {
            "_webdavs._tcp.local."
        } else {
            "_webdav._tcp.local."
        };
        let instance = hostname.strip_suffix(".local").unwrap_or(hostname);
        Ok(mdns_sd::ServiceInfo::new(
            kind,
            instance,
            &format!("{hostname}."),
            "",
            port,
            &[("path", "/")][..],
        )?
        .enable_addr_auto())
    }

    fn register(
        hostname: &str,
        port: u16,
        https: bool,
        runtime: &Runtime,
        log: Log,
    ) -> Result<Self> {
        let info = Self::info(hostname, port, https)?;
        let registration = Self {
            daemon: mdns_sd::ServiceDaemon::new()?,
            service: info.get_fullname().to_owned(),
        };
        registration
            .daemon
            .disable_interface(mdns_sd::IfKind::IPv6)?;
        registration
            .daemon
            .disable_interface(mdns_sd::IfKind::LoopbackV4)?;
        let events = registration.daemon.monitor()?;
        registration.daemon.register(info)?;
        runtime.spawn(async move {
            while let Ok(event) = events.recv_async().await {
                match event {
                    mdns_sd::DaemonEvent::NameChange(change) => log.add(format_args!(
                        "mDNS · {} {} → {} ({})",
                        log.language().text("Trùng tên", "Name conflict"),
                        change.original,
                        change.new_name,
                        change.intf_name
                    )),
                    mdns_sd::DaemonEvent::Error(error) => log.add(format_args!("mDNS: {error}")),
                    _ => {}
                }
            }
        });
        Ok(registration)
    }

    fn rename(&mut self, hostname: &str, port: u16, https: bool) -> Result<()> {
        let info = Self::info(hostname, port, https)?;
        let fullname = info.get_fullname().to_owned();
        if fullname == self.service {
            return Ok(());
        }
        self.daemon.register(info)?;
        if let Err(error) = self.daemon.unregister(&self.service) {
            let _ = self.daemon.unregister(&fullname);
            return Err(error.into());
        }
        self.service = fullname;
        Ok(())
    }
}

impl Drop for Mdns {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.service);
        let _ = self.daemon.shutdown();
    }
}

pub struct Server {
    pub addr: SocketAddr,
    handle: Handle<SocketAddr>,
    mdns: Option<Mdns>,
    pub finished: mpsc::Receiver<Result<()>>,
    pub transfers: crate::transfer::Transfers,
    traffic: Traffic,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Server {
    pub fn start(
        config: &Config,
        runtime: &Runtime,
        log: Log,
        received: Option<mpsc::Sender<PathBuf>>,
    ) -> Result<Self> {
        let lang = config.language;
        log.set_language(lang);
        let hostname = config.hostname()?;
        let port = config.port.trim().parse::<u16>().context(lang.text(
            "Cổng phải là số từ 1 đến 65535",
            "The port must be a number from 1 to 65535",
        ))?;
        ensure!(
            port != 0,
            "{}",
            lang.text(
                "Cổng phải nằm trong khoảng 1–65535",
                "The port must be between 1 and 65535"
            )
        );
        ensure!(
            !config.user.trim().is_empty()
                && !config.user.contains(':')
                && !config.password.is_empty(),
            "{}",
            lang.text(
                "Nhập tên đăng nhập (không có dấu :) và mật khẩu",
                "Enter a username without a colon and a password"
            )
        );
        let virtual_root = tempfile::tempdir()?;
        let mut shares = BTreeMap::new();
        for folder in &config.folders {
            let name = folder.name.trim().to_ascii_lowercase();
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
                "{}",
                lang.text(
                    "Tên chia sẻ chỉ dùng chữ cái ASCII, số, dấu gạch ngang và gạch dưới",
                    "Share names can use ASCII letters, digits, hyphens, and underscores"
                )
            );
            ensure!(
                !shares.contains_key(&name),
                "{} {name}",
                lang.text("Tên chia sẻ bị trùng", "Duplicate share name")
            );
            let base = fs::canonicalize(&folder.path).with_context(|| {
                format!(
                    "{} {}",
                    lang.text("Không tìm thấy thư mục", "Could not find folder"),
                    folder.path.display()
                )
            })?;
            ensure!(
                base.is_dir(),
                "{}",
                lang.text(
                    "Đường dẫn chia sẻ phải là thư mục",
                    "The share path must be a folder"
                )
            );
            let prefix = format!("/{name}");
            let mut builder = DavHandler::builder()
                .filesystem(LocalFs::new(&base, false, false, false))
                .strip_prefix(&prefix)
                .hide_symlinks(true)
                .autoindex(true);
            if folder.readonly {
                builder = builder.methods(DavMethodSet::WEBDAV_RO);
            } else {
                builder = builder.locksystem(MemLs::new());
            }
            fs::create_dir(virtual_root.path().join(&name))?;
            shares.insert(
                name,
                Mounted {
                    base,
                    prefix,
                    dav: builder.build_handler(),
                    readonly: folder.readonly,
                    kind: folder.kind,
                },
            );
        }
        let tls = if config.https {
            let _ = rustls::crypto::ring::default_provider().install_default();
            Some(
                runtime
                    .block_on(RustlsConfig::from_pem_file(
                        &config.cert_file,
                        &config.key_file,
                    ))
                    .context(lang.text(
                        "Không tải được chứng chỉ hoặc khóa riêng PEM",
                        "Could not load the PEM certificate or private key",
                    ))?,
            )
        } else {
            None
        };
        let ip = if config.lan {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let listener = TcpListener::bind((ip, port)).context(lang.text(
            "Không thể mở cổng đã chọn",
            "Could not open the selected port",
        ))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let mdns = hostname
            .as_deref()
            .map(|name| Mdns::register(name, port, config.https, runtime, log.clone()))
            .transpose()
            .context(lang.text(
                "Không khởi tạo được tên .local qua mDNS",
                "Could not register the .local hostname via mDNS",
            ))?;
        let root = DavHandler::builder()
            .filesystem(LocalFs::new(virtual_root.path(), false, false, false))
            .autoindex(true)
            .methods(DavMethodSet::WEBDAV_RO)
            .build_handler();
        let transfers = crate::transfer::Transfers::new(received);
        let state = Arc::new(Service {
            transfers: transfers.clone(),
            root,
            shares,
            log: log.clone(),
            _virtual_root: virtual_root,
            credentials: format!("{}:{}", config.user, config.password).into_bytes(),
        });
        let router = Router::new().fallback(serve).with_state(state);
        let handle = Handle::new();
        let server_handle = handle.clone();
        let traffic = Traffic::default();
        let acceptor = traffic.clone();
        let (sender, finished) = mpsc::channel();
        runtime.spawn(async move {
            let result = async {
                if let Some(tls) = tls {
                    axum_server::from_tcp_rustls(listener, tls)?
                        .map(|tls| tls.acceptor(acceptor))
                        .handle(server_handle)
                        .serve(router.into_make_service())
                        .await?;
                } else {
                    axum_server::from_tcp(listener)?
                        .acceptor(acceptor)
                        .handle(server_handle)
                        .serve(router.into_make_service())
                        .await?;
                }
                Ok(())
            }
            .await;
            let _ = sender.send(result);
        });
        log.add(format_args!(
            "{} {addr}",
            lang.text("Máy chủ đang lắng nghe tại", "Server listening at")
        ));
        Ok(Self {
            addr,
            handle,
            mdns,
            finished,
            transfers,
            traffic,
        })
    }

    pub fn traffic_totals(&self) -> TrafficTotals {
        self.traffic.totals()
    }

    pub fn rename_host(&mut self, hostname: &str, https: bool, lang: Language) -> Result<()> {
        self.mdns
            .as_mut()
            .context(lang.text("Máy chủ chưa bật LAN", "LAN access is disabled"))?
            .rename(hostname, self.addr.port(), https)
    }

    pub fn stop(&self) {
        self.transfers.revoke();
        self.handle.graceful_shutdown(Some(Duration::from_secs(2)));
    }
}

pub fn local_ip() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        _ => None,
    }
}
