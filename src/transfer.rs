use anyhow::{Context, Result, ensure};
use axum::{
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::io::AsyncWriteExt;

pub const PREFIX: &str = "/.transfer/";
pub const SCRIPT: &str = "/.transfer.js";
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(600);
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Default)]
pub struct Transfers(Arc<Mutex<Option<Session>>>);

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
    pub fn issue(&self, directory: &Path) -> Result<Ticket> {
        let directory = fs::canonicalize(directory).context("Không mở được thư mục lưu")?;
        ensure!(directory.is_dir(), "Hãy chọn một thư mục lưu");
        tempfile::tempfile_in(&directory).context("Không ghi được vào thư mục lưu")?;
        let mut random = [0; 24];
        getrandom::fill(&mut random)
            .map_err(|_| anyhow::anyhow!("Không tạo được mã ngẫu nhiên"))?;
        let token = URL_SAFE_NO_PAD.encode(random);
        let expires = Instant::now() + LIFETIME;
        let mut active = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("Không mở được phiên truyền tệp"))?;
        *active = Some(Session {
            directory,
            expires,
            token: token.clone(),
            busy: false,
        });
        Ok(Ticket {
            path: format!("{PREFIX}{token}"),
            expires,
        })
    }

    pub fn revoke(&self) {
        if let Ok(mut active) = self.0.lock() {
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
        let token = req.uri().path().strip_prefix(PREFIX)?.to_owned();
        if token.len() != 32
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        {
            return Some(StatusCode::NOT_FOUND.into_response());
        }
        if req.method() == Method::GET {
            if self
                .0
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
            Ok(name) => {
                log.add(format_args!("Đã nhận tệp: {name}"));
                (StatusCode::CREATED, format!("Đã nhận tệp {name}")).into_response()
            }
            Err((status, message)) => (status, message).into_response(),
        })
    }

    async fn upload(
        &self,
        request: Request,
        token: &str,
    ) -> std::result::Result<String, UploadError> {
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
            let mut active = self.0.lock().map_err(|_| IO_ERROR)?;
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
        let active = self.0.lock().map_err(|_| IO_ERROR)?;
        active
            .as_ref()
            .filter(|s| s.token == token)
            .ok_or(EXPIRED)?;
        temp.persist_noclobber(final_path).map_err(|error| {
            if error.error.kind() == io::ErrorKind::AlreadyExists {
                (StatusCode::CONFLICT, "Thư mục đích đã có tệp cùng tên.")
            } else {
                IO_ERROR
            }
        })?;
        Ok(name)
    }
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
        if let Ok(mut active) = self.transfers.0.lock() {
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

fn response(content_type: &'static str, body: &'static str) -> Response {
    ([
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"),
    ], body).into_response()
}

const PAGE: &str = include_str!("transfer.html");
