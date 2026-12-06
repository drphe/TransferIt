use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setup {
    Device,
    Https,
    Policy,
    Domain,
    Port,
}

pub fn trusted_tailscale_url(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == "tailscale.com" || host.ends_with(".tailscale.com"))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Event {
    Login {
        value: String,
    },
    Setup {
        code: Setup,
        #[serde(default)]
        value: String,
        #[serde(default)]
        link: String,
    },
    Starting,
    Ready {
        value: String,
        ip: String,
    },
    Error {
        value: String,
    },
}

pub struct Funnel {
    child: Child,
    events: mpsc::Receiver<Event>,
    _executable_dir: Option<tempfile::TempDir>,
}

impl Funnel {
    pub fn launch(server: &crate::server::Server, name: &str) -> Result<Self> {
        let (program, executable_dir) = executable()?;
        let dir = crate::config::data_dir()?.join("tailscale");
        let cert = server
            .backend_certificate
            .as_deref()
            .unwrap_or_else(|| std::path::Path::new(""));
        let scheme = if server.backend_certificate.is_some() {
            "https"
        } else {
            "http"
        };
        let backend = format!("{scheme}://127.0.0.1:{}/", server.addr.port());
        let hostname = name.trim().trim_end_matches('.').trim_end_matches(".local");
        let hostname = if hostname.is_empty() {
            "tranferit"
        } else {
            hostname
        };
        let mut command = Command::new(program);
        command
            .args([
                dir.as_os_str(),
                hostname.as_ref(),
                backend.as_ref(),
                cert.as_os_str(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_remove("TS_AUTHKEY")
            .env_remove("TS_AUTH_KEY");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .spawn()
            .context("Could not start the embedded Tailscale service")?;
        let output = child.stdout.take().unwrap();
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str(&line) {
                    if sender.send(event).is_err() {
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            events,
            _executable_dir: executable_dir,
        })
    }

    pub fn next(&self) -> std::result::Result<Event, mpsc::TryRecvError> {
        self.events.try_recv()
    }
}

impl Drop for Funnel {
    fn drop(&mut self) {
        // Closing the pipe asks the helper to close its public listener.
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn executable() -> Result<(PathBuf, Option<tempfile::TempDir>)> {
    #[cfg(embedded_funnel)]
    {
        let dir = tempfile::tempdir()?;
        let name = if cfg!(windows) {
            "TranferitFunnel.exe"
        } else {
            "TranferitFunnel"
        };
        let program = dir.path().join(name);
        std::fs::write(&program, include_bytes!(env!("TRANFERIT_EMBEDDED_FUNNEL")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok((program, Some(dir)))
    }
    #[cfg(not(embedded_funnel))]
    {
        let name = if cfg!(windows) {
            "TranferitFunnel.exe"
        } else {
            "TranferitFunnel"
        };
        let program = std::env::current_exe()?.with_file_name(name);
        anyhow::ensure!(program.is_file(), "Tailscale Funnel helper is missing");
        Ok((program, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_optional_setup_details_and_checks_tailscale_links() -> Result<()> {
        let status: Event = serde_json::from_str(
            r#"{"kind":"setup","code":"device","link":"https://login.tailscale.com/admin/machines"}"#,
        )?;
        assert!(
            matches!(status, Event::Setup { code: Setup::Device, value, link } if value.is_empty() && trusted_tailscale_url(&link))
        );
        assert!(trusted_tailscale_url("https://tailscale.com/s/https"));
        assert!(!trusted_tailscale_url(
            "https://login.tailscale.com.example.com/"
        ));
        assert!(!trusted_tailscale_url(
            "https://login.tailscale.com@example.com/"
        ));
        assert!(!trusted_tailscale_url("http://login.tailscale.com/"));
        Ok(())
    }
}
