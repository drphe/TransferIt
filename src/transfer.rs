use crate::config::Language;
use anyhow::{Context, Result, ensure};
use axum::{
    body::Body,
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

pub const PREFIX: &str = "/.transfer/";
pub const SCRIPT: &str = "/.transfer.js";
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(600);
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Default)]
pub struct Transfers {
    incoming: Arc<Mutex<Option<Session>>>,
    outgoing: Arc<Mutex<Option<DownloadSession>>>,
    received: Option<mpsc::Sender<PathBuf>>,
}

struct DownloadSession {
    token: String,
    files: Vec<SharedFile>,
    expires: Instant,
}

#[derive(Clone)]
struct SharedFile {
    path: PathBuf,
    name: String,
    size: u64,
}

#[derive(Clone)]
struct Session {
    token: String,
    directory: PathBuf,
    expires: Instant,
    busy: bool,
}

pub struct Ticket {
    pub path: String,
    pub expires: Instant,
}

impl Transfers {
    pub fn new(received: Option<mpsc::Sender<PathBuf>>) -> Self {
        Self {
            received,
            ..Self::default()
        }
    }

    pub fn issue(&self, directory: &Path, lang: Language) -> Result<Ticket> {
        let directory = fs::canonicalize(directory).context(lang.text(
            "Không mở được thư mục lưu",
            "Could not open the destination folder",
        ))?;
        ensure!(
            directory.is_dir(),
            "{}",
            lang.text("Hãy chọn một thư mục lưu", "Choose a destination folder")
        );
        tempfile::tempfile_in(&directory).context(lang.text(
            "Không ghi được vào thư mục lưu",
            "Could not write to the destination folder",
        ))?;
        let (token, ticket) = new_ticket(lang)?;
        let expires = ticket.expires;
        let mut active = self.incoming.lock().map_err(|_| {
            anyhow::anyhow!(
                "{}",
                lang.text(
                    "Không mở được phiên truyền tệp",
                    "Could not open a transfer session"
                )
            )
        })?;
        *active = Some(Session {
            directory,
            expires,
            token: token.clone(),
            busy: false,
        });
        Ok(ticket)
    }

    pub fn offer(&self, paths: &[PathBuf], lang: Language) -> Result<Ticket> {
        ensure!(
            !paths.is_empty(),
            "{}",
            lang.text("Hãy chọn ít nhất một tệp", "Choose at least one file")
        );
        let files = paths
            .iter()
            .map(|selected| {
                let name = selected
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .context(lang.text("Tên tệp không hợp lệ", "Invalid file name"))?;
                let path = fs::canonicalize(selected).with_context(|| {
                    format!(
                        "{} {name}",
                        lang.text("Không mở được tệp", "Could not open file")
                    )
                })?;
                let metadata = fs::metadata(&path)?;
                ensure!(
                    metadata.is_file(),
                    "{name} {}",
                    lang.text("không phải là tệp", "is not a file")
                );
                Ok(SharedFile {
                    path,
                    name: name.to_owned(),
                    size: metadata.len(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let (token, ticket) = new_ticket(lang)?;
        let mut active = self.outgoing.lock().map_err(|_| {
            anyhow::anyhow!(
                "{}",
                lang.text(
                    "Không mở được phiên truyền tệp",
                    "Could not open a transfer session"
                )
            )
        })?;
        *active = Some(DownloadSession {
            token,
            files,
            expires: ticket.expires,
        });
        Ok(ticket)
    }

    pub fn revoke(&self) {
        self.revoke_incoming();
        self.revoke_outgoing();
    }

    pub fn revoke_outgoing(&self) {
        if let Ok(mut active) = self.outgoing.lock() {
            *active = None;
        }
    }

    pub fn revoke_incoming(&self) {
        if let Ok(mut active) = self.incoming.lock() {
            *active = None;
        }
    }

    fn valid(session: &Session, token: &str) -> bool {
        session.expires > Instant::now()
            && bool::from(session.token.as_bytes().ct_eq(token.as_bytes()))
    }

    pub async fn respond(&self, req: Request, log: &crate::server::Log) -> Option<Response> {
        if req.uri().path() == SCRIPT && req.method() == Method::GET {
            return Some(response(
                "application/javascript; charset=utf-8",
                include_str!("transfer.js"),
            ));
        }
        let target = req.uri().path().strip_prefix(PREFIX)?;
        let (token, item) = target
            .split_once('/')
            .map_or((target, None), |(token, item)| (token, Some(item)));
        let token = token.to_owned();
        if token.len() != 32
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        {
            return Some(StatusCode::NOT_FOUND.into_response());
        }
        if matches!(*req.method(), Method::GET | Method::HEAD) {
            let selected = self.outgoing.lock().ok().and_then(|active| {
                active
                    .as_ref()
                    .filter(|s| {
                        s.expires > Instant::now()
                            && bool::from(s.token.as_bytes().ct_eq(token.as_bytes()))
                    })
                    .map(|s| match item {
                        None => Ok(download_page(&s.files, &s.token)),
                        Some(index) => Err(index
                            .parse::<usize>()
                            .ok()
                            .and_then(|index| s.files.get(index).cloned())),
                    })
            });
            if let Some(selected) = selected {
                return Some(match selected {
                    Ok(page) if req.method() == Method::GET => page,
                    Ok(_) => StatusCode::METHOD_NOT_ALLOWED.into_response(),
                    Err(Some(file)) => download(file, req.method() == Method::HEAD, log).await,
                    Err(None) => StatusCode::NOT_FOUND.into_response(),
                });
            }
        }
        if item.is_some() {
            return Some((EXPIRED.0, EXPIRED.1).into_response());
        }
        if req.method() == Method::GET {
            if self
                .incoming
                .lock()
                .is_ok_and(|state| state.as_ref().is_some_and(|s| Self::valid(s, &token)))
            {
                return Some(response("text/html; charset=utf-8", PAGE));
            }
            return Some(
                (
                    StatusCode::GONE,
                    "Mã QR đã hết hạn. Hãy tạo mã mới trên máy tính.",
                )
                    .into_response(),
            );
        }
        if req.method() != Method::PUT {
            return Some(StatusCode::METHOD_NOT_ALLOWED.into_response());
        }
        Some(match self.upload(req, &token).await {
            Ok(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let message = (StatusCode::CREATED, format!("Đã nhận tệp {name}"));
                log.add(format_args!(
                    "{} {name}",
                    log.language().text("Đã nhận tệp", "File received")
                ));
                if let Some(received) = &self.received {
                    let _ = received.send(path);
                }
                message.into_response()
            }
            Err((status, message)) => (status, message).into_response(),
        })
    }

    async fn upload(
        &self,
        request: Request,
        token: &str,
    ) -> std::result::Result<PathBuf, UploadError> {
        let name = request
            .headers()
            .get("x-transfer-name")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                percent_encoding::percent_decode_str(value)
                    .decode_utf8()
                    .ok()
            })
            .filter(|value| valid_filename(value))
            .ok_or((StatusCode::BAD_REQUEST, "Tên tệp không hợp lệ."))?
            .into_owned();
        let length = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or((StatusCode::LENGTH_REQUIRED, "Thiếu kích thước tệp."))?;
        if length > MAX_BYTES {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "Tệp vượt quá 2 GB."));
        }
        let directory = {
            let mut active = self.incoming.lock().map_err(|_| IO_ERROR)?;
            let session = active
                .as_mut()
                .filter(|s| Self::valid(s, token))
                .ok_or(EXPIRED)?;
            if session.busy {
                return Err((StatusCode::CONFLICT, "Đang nhận một tệp khác. Hãy thử lại."));
            }
            session.busy = true;
            session.directory.clone()
        };
        let _slot = UploadSlot {
            transfers: self,
            token,
        };
        let directory = verify_folder(directory).await?;
        let temp = tempfile::Builder::new()
            .prefix(".mini-transfer-")
            .tempfile_in(&directory)
            .map_err(|_| IO_ERROR)?;
        let mut file = tokio::fs::File::from_std(temp.reopen().map_err(|_| IO_ERROR)?);
        let mut remaining = length;
        let mut stream = request.into_body().into_data_stream();
        while let Some(part) = tokio::time::timeout(IDLE_TIMEOUT, stream.next())
            .await
            .map_err(|_| {
                (
                    StatusCode::REQUEST_TIMEOUT,
                    "Kết nối nhận tệp đã hết thời gian chờ.",
                )
            })?
        {
            let bytes = part.map_err(|_| (StatusCode::BAD_REQUEST, "Tệp gửi chưa đầy đủ."))?;
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or((StatusCode::BAD_REQUEST, "Kích thước tệp không khớp."))?;
            file.write_all(&bytes).await.map_err(|_| IO_ERROR)?;
        }
        if remaining != 0 {
            return Err((StatusCode::BAD_REQUEST, "Tệp gửi chưa đầy đủ."));
        }
        file.sync_all().await.map_err(|_| IO_ERROR)?;
        drop(file);
        let final_path = verify_folder(directory).await?.join(&name);
        let active = self.incoming.lock().map_err(|_| IO_ERROR)?;
        active
            .as_ref()
            .filter(|s| s.token == token)
            .ok_or(EXPIRED)?;
        temp.persist_noclobber(&final_path).map_err(|error| {
            if error.error.kind() == io::ErrorKind::AlreadyExists {
                (StatusCode::CONFLICT, "Thư mục đích đã có tệp cùng tên.")
            } else {
                IO_ERROR
            }
        })?;
        Ok(final_path)
    }
}

fn new_ticket(lang: Language) -> Result<(String, Ticket)> {
    let mut random = [0; 24];
    getrandom::fill(&mut random).map_err(|_| {
        anyhow::anyhow!(
            "{}",
            lang.text(
                "Không tạo được mã ngẫu nhiên",
                "Could not create a random transfer code"
            )
        )
    })?;
    let token = URL_SAFE_NO_PAD.encode(random);
    let ticket = Ticket {
        path: format!("{PREFIX}{token}"),
        expires: Instant::now() + LIFETIME,
    };
    Ok((token, ticket))
}

fn download_page(files: &[SharedFile], token: &str) -> Response {
    use std::fmt::Write as _;
    let mut rows = String::new();
    for (index, file) in files.iter().enumerate() {
        let name = crate::library::escape(&file.name);
        let size = crate::library::format_size(file.size);
        let _ = write!(
            rows,
            "<li><div><strong>{name}</strong><small>{size}</small></div><a href=\"{PREFIX}{token}/{index}\" aria-label=\"Tải {name}\">Tải về</a></li>"
        );
    }
    response(
        "text/html; charset=utf-8",
        include_str!("download.html").replace("{{FILES}}", &rows),
    )
}

async fn download(file: SharedFile, headers_only: bool, log: &crate::server::Log) -> Response {
    let result = async {
        let canonical = tokio::fs::canonicalize(&file.path).await.ok()?;
        if canonical != file.path {
            return None;
        }
        let handle = tokio::fs::File::open(canonical).await.ok()?;
        let metadata = handle.metadata().await.ok()?;
        if !metadata.is_file() {
            return None;
        }
        let len = metadata.len();
        let body = if headers_only {
            Body::empty()
        } else {
            log.add(format_args!(
                "{} {}",
                log.language()
                    .text("Đã yêu cầu tải tệp", "File download requested"),
                file.name
            ));
            Body::from_stream(ReaderStream::new(handle.take(len)))
        };
        let filename =
            percent_encoding::utf8_percent_encode(&file.name, percent_encoding::NON_ALPHANUMERIC);
        Some(
            (
                [
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename*=UTF-8''{filename}"),
                    ),
                    (header::CONTENT_LENGTH, len.to_string()),
                ],
                body,
            )
                .into_response(),
        )
    }
    .await;
    let Some(mut response) = result else {
        return (StatusCode::NOT_FOUND, "Tệp không còn ở vị trí đã chọn.").into_response();
    };
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

type UploadError = (StatusCode, &'static str);
const EXPIRED: UploadError = (
    StatusCode::GONE,
    "Mã QR đã hết hạn. Hãy tạo mã mới trên máy tính.",
);
const IO_ERROR: UploadError = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "Máy tính không lưu được tệp.",
);

async fn verify_folder(directory: PathBuf) -> std::result::Result<PathBuf, UploadError> {
    let current = tokio::fs::canonicalize(&directory)
        .await
        .map_err(|_| IO_ERROR)?;
    if current != directory {
        return Err(IO_ERROR);
    }
    Ok(directory)
}

struct UploadSlot<'a> {
    transfers: &'a Transfers,
    token: &'a str,
}

impl Drop for UploadSlot<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.transfers.incoming.lock() {
            if let Some(session) = active.as_mut().filter(|s| s.token == self.token) {
                session.busy = false;
            }
        }
    }
}

fn valid_filename(name: &str) -> bool {
    if name.is_empty()
        || name.trim() != name
        || name.starts_with('.')
        || name.ends_with('.')
        || name.encode_utf16().count() > 240
        || name.len() > 255
        || name
            .chars()
            .any(|ch| ch.is_control() || "/\\:<>|\"?*".contains(ch))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn response(content_type: &'static str, body: impl IntoResponse) -> Response {
    ([
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"),
    ], body).into_response()
}

const PAGE: &str = include_str!("transfer.html");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifies_after_a_file_is_saved_and_keeps_its_destination() -> Result<()> {
        let inbox = tempfile::tempdir()?;
        let other_inbox = tempfile::tempdir()?;
        let (sender, receiver) = mpsc::channel();
        let transfers = Transfers::new(Some(sender));
        let ticket = transfers.issue(inbox.path(), Language::Vietnamese)?;
        let log = crate::server::Log::default();
        let request = || {
            Request::builder()
                .method(Method::PUT)
                .uri(&ticket.path)
                .header("x-transfer-name", "example.txt")
                .header(header::CONTENT_LENGTH, 4)
                .body(Body::from("test"))
                .unwrap()
        };
        tokio::runtime::Runtime::new()?.block_on(async {
            let response = transfers.respond(request(), &log).await.unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            let duplicate = transfers.respond(request(), &log).await.unwrap();
            assert_eq!(duplicate.status(), StatusCode::CONFLICT);
        });
        transfers.issue(other_inbox.path(), Language::Vietnamese)?;
        let path = receiver.try_recv()?;
        assert_eq!(path, fs::canonicalize(inbox.path())?.join("example.txt"));
        assert_eq!(fs::read(path)?, b"test");
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        Ok(())
    }

    #[test]
    fn outgoing_files_are_scoped_to_their_ticket_and_receive_stays_available() -> Result<()> {
        let root = tempfile::tempdir()?;
        let inbox = root.path().join("inbox");
        fs::create_dir(&inbox)?;
        let first = root.path().join("Sách & ghi chú.txt");
        let second = root.path().join("another.txt");
        fs::write(&first, b"first file")?;
        fs::write(&second, b"another file")?;
        let runtime = tokio::runtime::Runtime::new()?;
        runtime.block_on(async {
            let transfers = Transfers::default();
            let log = crate::server::Log::default();
            let incoming = transfers.issue(&inbox, Language::Vietnamese)?;
            let outgoing = transfers.offer(&[first, second], Language::Vietnamese)?;
            let request = |uri: &str, method: Method| {
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap()
            };
            let page = transfers
                .respond(request(&outgoing.path, Method::GET), &log)
                .await
                .unwrap();
            assert_eq!(page.status(), StatusCode::OK);
            let page = axum::body::to_bytes(page.into_body(), 65536).await?;
            let text = std::str::from_utf8(&page)?;
            assert!(text.contains("Sách &amp; ghi chú.txt"));
            assert!(text.contains("another.txt"));
            assert!(text.contains("Tải về"));
            let address = format!("{}/0", outgoing.path);
            let response = transfers
                .respond(request(&address, Method::HEAD), &log)
                .await
                .unwrap();
            assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
            let response = transfers
                .respond(request(&address, Method::GET), &log)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(
                response.headers()[header::CONTENT_DISPOSITION]
                    .to_str()?
                    .starts_with("attachment;")
            );
            assert_eq!(
                axum::body::to_bytes(response.into_body(), 1024)
                    .await?
                    .as_ref(),
                b"first file"
            );
            transfers.revoke_outgoing();
            assert_eq!(
                transfers
                    .respond(request(&address, Method::GET), &log)
                    .await
                    .unwrap()
                    .status(),
                StatusCode::GONE
            );
            assert_eq!(
                transfers
                    .respond(request(&incoming.path, Method::GET), &log)
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
            Ok(())
        })
    }
}
