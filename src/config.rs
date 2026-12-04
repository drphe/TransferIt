use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{env, fs, path::PathBuf};

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub port: String,
    pub lan: bool,
    pub local_name: String,
    pub prevent_sleep: bool,
    pub theme: Theme,
    #[serde(default)]
    pub start_server_on_launch: Option<bool>,
    pub https: bool,
    pub user: String,
    pub password: String,
    pub cert_file: PathBuf,
    pub transfer_dir: PathBuf,
    pub key_file: PathBuf,
    pub folders: Vec<Share>,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    #[default]
    #[serde(other)]
    System,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ShareKind {
    #[default]
    Media,
    Document,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Share {
    pub name: String,
    pub path: PathBuf,
    pub readonly: bool,
    pub kind: ShareKind,
}

impl Default for Share {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: PathBuf::new(),
            readonly: true,
            kind: ShareKind::Media,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: "5005".into(),
            lan: false,
            local_name: "bs-phe".into(),
            prevent_sleep: false,
            theme: Theme::System,
            start_server_on_launch: Some(false),
            https: false,
            user: "admin".into(),
            password: String::new(),
            cert_file: PathBuf::new(),
            transfer_dir: PathBuf::new(),
            key_file: PathBuf::new(),
            folders: Vec::new(),
        }
    }
}

fn path() -> Result<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").or_else(|| env::var_os("APPDATA"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config").into()))
    };
    Ok(
        PathBuf::from(base.context("Không tìm thấy thư mục cấu hình hệ điều hành")?)
            .join("MiniWebDAV")
            .join("settings-rust.json"),
    )
}

impl Config {
    pub fn hostname(&self) -> Result<Option<String>> {
        if !self.lan {
            return Ok(None);
        }
        let raw = self.local_name.trim().to_ascii_lowercase();
        let raw = if raw.is_empty() { "bs-phe" } else { &raw };
        let name = raw.strip_suffix('.').unwrap_or(raw);
        let label = name.strip_suffix(".local").unwrap_or(name);
        ensure!(
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "Tên .local chỉ dùng chữ cái ASCII, số và gạch ngang (ví dụ bs-phe)"
        );
        Ok(Some(format!("{label}.local")))
    }

    pub fn load() -> Result<Self> {
        let target = path()?;
        match fs::read(&target) {
            Ok(data) => return serde_json::from_slice(&data).context("Cấu hình Rust không hợp lệ"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("Không đọc được cấu hình"),
        }
        if cfg!(windows) {
            match fs::read(target.with_file_name("config_v3.json")) {
                Ok(data) => {
                    let mut legacy: serde_json::Value = serde_json::from_slice(&data)?;
                    let https = legacy["protocol"]
                        .as_str()
                        .is_some_and(|s| s.contains("HTTPS"));
                    legacy["https"] = serde_json::Value::Bool(https);
                    return serde_json::from_value(legacy).context("Cấu hình Python không hợp lệ");
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).context("Không đọc được cấu hình Python"),
            }
        }
        Ok(Self::default())
    }

    pub fn save(&self) -> Result<()> {
        let target = path()?;
        let directory = target.parent().context("Đường dẫn cấu hình không hợp lệ")?;
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(target).context("Không lưu được cấu hình")?;
        Ok(())
    }
}
