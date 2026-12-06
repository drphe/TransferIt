#![cfg_attr(windows, windows_subsystem = "windows")]

mod cloudflare;
mod config;
mod library;
mod server;
mod transfer;
#[cfg(windows)]
mod tray;
mod ui;

use anyhow::{Context, Result, ensure};
use std::{env, fs};
use tokio::runtime::Runtime;

const APP_NAME: &str = "Tranferit";

fn main() {
    if let Err(error) = run() {
        if cfg!(windows) {
            rfd::MessageDialog::new()
                .set_title(APP_NAME)
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
        } else {
            eprintln!("{error:#}");
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let runtime = Runtime::new()?;
    let mut args = env::args_os().skip(1);
    let Some(mode) = args.next() else {
        return ui::launch(runtime, false);
    };
    if mode == "--tray" && cfg!(windows) {
        ensure!(args.next().is_none(), "--tray không nhận tham số");
        return ui::launch(runtime, true);
    }
    ensure!(
        mode == "--serve",
        "Cách dùng: tranferit [--serve <config.json>]"
    );
    let path = args.next().context("Thiếu đường dẫn cấu hình JSON")?;
    ensure!(args.next().is_none(), "Chỉ cần một đường dẫn cấu hình");
    let config = serde_json::from_slice(&fs::read(path)?)?;
    let server = server::Server::start(&config, &runtime, server::Log::default(), None)?;
    server.finished.recv()?
}
