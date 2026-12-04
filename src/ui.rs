mod style;

use crate::{
    config::{Config, Share, ShareKind, Theme},
    server::{self, Log, Server},
};
use anyhow::{Context as _, Result};
use eframe::egui::{
    self, Align, Color32, Context, CursorIcon, Frame, Layout, Margin, RichText, TextEdit, Ui, Vec2,
};
#[cfg(windows)]
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use std::{path::PathBuf, time::Duration};
use style::{ButtonStyle, Icon, Palette, button, card, heading, title};
use tokio::runtime::Runtime;

pub fn launch(runtime: Runtime, start_in_tray: bool) -> Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1080.0, 740.0])
        .with_min_inner_size([820.0, 560.0]);
    #[cfg(windows)]
    let viewport = viewport
        .with_icon(crate::tray::icon_data()?)
        .with_visible(!start_in_tray);
    eframe::run_native(
        crate::APP_NAME,
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| {
            style::install(&cc.egui_ctx);
            let mut app = App::new(runtime);
            apply_theme(&cc.egui_ctx, app.config.theme);
            if app.config.start_server_on_launch.unwrap_or(start_in_tray) && app.notice.is_none() {
                app.toggle_server();
            }
            #[cfg(windows)]
            let app = {
                match crate::tray::restore_autostart() {
                    Ok(enabled) => app.windows_autostart = enabled,
                    Err(error) => {
                        app.report(error.context("Không đọc được khởi động cùng Windows"))
                    }
                }
                let app = Rc::new(RefCell::new(app));
                app.borrow_mut()
                    .init_tray(cc, Rc::downgrade(&app), start_in_tray);
                DesktopApp(app)
            };
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

fn apply_theme(ctx: &Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::System => egui::ThemePreference::System,
    });
    ctx.request_repaint();
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Server,
    Transfer,
    Shares,
    Logs,
    Settings,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Server => "Kết nối",
            Self::Transfer => "Truyền tệp",
            Self::Shares => "Thư mục chia sẻ",
            Self::Logs => "Nhật ký",
            Self::Settings => "Cài đặt",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Server => Icon::Server,
            Self::Transfer => Icon::Transfer,
            Self::Shares => Icon::Folder,
            Self::Logs => Icon::Logs,
            Self::Settings => Icon::Settings,
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Server => "Địa chỉ, giao thức và quyền truy cập máy chủ WebDAV.",
            Self::Transfer => "Gửi và nhận tệp bằng mã QR trên cùng mạng Wi-Fi.",
            Self::Shares => "Quản lý các thư mục phục vụ qua WebDAV.",
            Self::Logs => "Theo dõi các yêu cầu máy chủ trong phiên hiện tại.",
            Self::Settings => "Cá nhân hóa giao diện và hành vi khi mở ứng dụng.",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TransferMode {
    Receive,
    Send,
}

struct TransferQr {
    url: String,
    ticket: crate::transfer::Ticket,
    texture: egui::TextureHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterStop {
    StayStopped,
    Restart,
}

struct App {
    runtime: Runtime,
    config: Config,
    local_name_edit: String,
    log: Log,
    server: Option<Server>,
    transfer_qr: Option<TransferQr>,
    transfer_mode: TransferMode,
    send_files: Vec<PathBuf>,
    send_qr: Option<TransferQr>,
    after_stop: Option<AfterStop>,
    dirty: bool,
    page: Page,
    show_password: bool,
    notice: Option<(bool, String)>,
    #[cfg(windows)]
    tray: Option<crate::tray::Tray>,
    #[cfg(windows)]
    tray_status: Option<(bool, bool)>,
    #[cfg(windows)]
    windows_autostart: bool,
}

impl App {
    fn new(runtime: Runtime) -> Self {
        let (mut config, notice) = match Config::load() {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some((false, format!("{error:#}")))),
        };
        if config.local_name.trim().is_empty() {
            config.local_name = Config::default().local_name;
        }
        let local_name_edit = config.local_name.clone();
        Self {
            runtime,
            config,
            local_name_edit,
            notice,
            log: Log::default(),
            server: None,
            transfer_qr: None,
            transfer_mode: TransferMode::Receive,
            send_files: Vec::new(),
            send_qr: None,
            after_stop: None,
            dirty: false,
            page: Page::Server,
            show_password: false,
            #[cfg(windows)]
            tray: None,
            #[cfg(windows)]
            tray_status: None,
            #[cfg(windows)]
            windows_autostart: false,
        }
    }

    fn save(&mut self) -> bool {
        match self.config.save() {
            Ok(()) => {
                self.dirty = false;
                self.notice = Some((true, "Đã lưu cấu hình.".into()));
                true
            }
            Err(error) => {
                self.report(error);
                false
            }
        }
    }

    fn report(&mut self, error: anyhow::Error) {
        self.log.add(format_args!("{error:#}"));
        self.notice = Some((false, format!("{error:#}")));
    }

    fn toggle_server(&mut self) {
        if self.after_stop.is_some() {
            return;
        }
        if self.server.is_some() {
            self.stop_server(AfterStop::StayStopped);
        } else {
            self.start_server();
        }
    }

    fn start_server(&mut self) {
        match Server::start(&self.config, &self.runtime, self.log.clone()) {
            Ok(server) => {
                self.server = Some(server);
                self.save();
            }
            Err(error) => self.report(error),
        }
    }

    fn stop_server(&mut self, after_stop: AfterStop) {
        if self.after_stop.is_some() {
            return;
        }
        if let Some(server) = &self.server {
            server.stop();
            self.after_stop = Some(after_stop);
            self.notice = None;
            self.transfer_qr = None;
            self.send_qr = None;
            if self.page == Page::Transfer {
                self.page = Page::Server;
            }
        }
    }

    fn poll_server(&mut self) {
        let outcome = self
            .server
            .as_ref()
            .and_then(|server| match server.finished.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("Máy chủ kết thúc bất thường")))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some(outcome) = outcome {
            self.server = None;
            let restart = self.after_stop.take() == Some(AfterStop::Restart);
            self.transfer_qr = None;
            self.send_qr = None;
            if self.page == Page::Transfer {
                self.page = Page::Server;
            }
            match outcome {
                Ok(()) => {
                    self.log.add("Máy chủ đã dừng");
                    if restart {
                        self.start_server();
                        if self.server.is_some() && self.notice.as_ref().is_some_and(|(ok, _)| *ok)
                        {
                            self.notice = Some((true, "Đã khởi động lại máy chủ.".into()));
                        }
                    }
                }
                Err(error) => self.report(error),
            }
        }
    }

    #[cfg(windows)]
    fn init_tray(
        &mut self,
        cc: &eframe::CreationContext<'_>,
        app: Weak<RefCell<App>>,
        autostart: bool,
    ) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let ctx = &cc.egui_ctx;
        let tray = (|| {
            let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
                anyhow::bail!("Không tìm thấy cửa sổ Windows");
            };
            let ctx = ctx.clone();
            crate::tray::Tray::new(handle.hwnd.get() as _, move |action| {
                let Some(app) = app.upgrade() else {
                    return false;
                };
                let Ok(mut app) = app.try_borrow_mut() else {
                    return false;
                };
                let accepted = app.tray_action(action);
                if !matches!(action, crate::tray::Action::Poll) {
                    ctx.request_repaint();
                }
                accepted
            })
        })();
        match tray {
            Ok(tray) => {
                self.tray = Some(tray);
                if autostart
                    && (self.config.start_server_on_launch == Some(false) || self.server.is_some())
                {
                    if let Some(tray) = &self.tray {
                        tray.hide();
                    }
                }
            }
            Err(error) => self.report(error),
        }
        self.sync_tray();
        if autostart
            && (self.tray.is_none()
                || (self.config.start_server_on_launch != Some(false) && self.server.is_none()))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
    }

    #[cfg(windows)]
    fn tray_action(&mut self, action: crate::tray::Action) -> bool {
        use crate::tray::{self, Action};
        match action {
            Action::Open => {}
            Action::Settings => {
                self.page = Page::Settings;
            }
            Action::Hide => {
                if self.dirty {
                    self.save();
                }
                return true;
            }
            Action::Toggle => self.toggle_server(),
            Action::Refresh => self.stop_server(AfterStop::Restart),
            Action::Poll => self.poll_server(),
            Action::Quit => {
                if self.dirty && !self.save() {
                    return false;
                }
                self.after_stop = None;
                if let Some(server) = &self.server {
                    server.stop();
                }
                let _ = tray::prevent_sleep(false);
                return true;
            }
        }
        self.sync_tray();
        true
    }

    #[cfg(windows)]
    fn sync_tray(&mut self) {
        let status = (self.server.is_some(), self.after_stop.is_some());
        if self.tray_status == Some(status) {
            return;
        }
        self.tray_status = Some(status);
        if let Some(tray) = &self.tray {
            tray.sync(status.0, status.1);
        }
        if self.config.prevent_sleep {
            if let Err(error) = crate::tray::prevent_sleep(status.0 && !status.1) {
                self.report(error);
            }
        }
    }

    #[cfg(windows)]
    fn set_windows_autostart(&mut self, enabled: bool) {
        match crate::tray::set_autostart(enabled) {
            Ok(()) => self.windows_autostart = enabled,
            Err(error) => self.report(error.context("Không cập nhật được khởi động cùng Windows")),
        }
    }

    #[cfg(windows)]
    fn set_prevent_sleep(&mut self, enabled: bool) {
        let active = self.server.is_some() && self.after_stop.is_none();
        if let Err(error) = crate::tray::prevent_sleep(enabled && active) {
            self.report(error);
            return;
        }
        self.config.prevent_sleep = enabled;
        self.dirty = true;
        self.save();
    }

    fn apply_local_name(&mut self) {
        let mut next = self.config.clone();
        next.local_name = self.local_name_edit.trim().to_owned();
        let result = (|| -> Result<()> {
            let hostname = next
                .hostname()?
                .context("Bật truy cập LAN trước khi đặt tên")?;
            if let Some(server) = &mut self.server {
                server.rename_host(&hostname, next.https)?;
            }
            next.local_name = hostname;
            Ok(())
        })();
        if let Err(error) = result {
            self.report(error);
            return;
        }
        self.local_name_edit.clone_from(&next.local_name);
        self.config = next;
        self.dirty = true;
        self.save();
    }

    fn url(&self, host: &str) -> String {
        let protocol = if self.config.https { "https" } else { "http" };
        let port = self
            .server
            .as_ref()
            .map(|server| server.addr.port().to_string())
            .unwrap_or_else(|| self.config.port.trim().to_owned());
        format!("{protocol}://{host}:{port}/")
    }

    fn server_page(&mut self, ui: &mut Ui) {
        let palette = Palette::get(ui);
        let ip = self.config.lan.then(server::local_ip).flatten();
        let host = self.config.hostname().ok().flatten();
        let endpoint = self.url(
            &host
                .clone()
                .or_else(|| ip.map(|addr| addr.to_string()))
                .unwrap_or_else(|| "127.0.0.1".into()),
        );
        card(ui, |ui| {
            ui.horizontal(|ui| {
                heading(ui, Icon::Link, "Địa chỉ WebDAV", 17.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Icon::Copy, "Sao chép URL", ButtonStyle::Secondary).clicked() {
                        ui.ctx().copy_text(endpoint.clone());
                    }
                });
            });
            ui.label(
                RichText::new(endpoint)
                    .monospace()
                    .size(17.0)
                    .color(palette.accent),
            );
            if let (Some(_), Some(ip)) = (&host, ip) {
                let fallback = self.url(&ip.to_string());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("Địa chỉ IP phụ: {fallback}")).color(palette.muted),
                    );
                    if ui.button("Sao chép IP").pointer().clicked() {
                        ui.ctx().copy_text(fallback);
                    }
                });
            }
            let access = if host.is_some() {
                "Tên .local hoạt động trong mạng LAN có hỗ trợ mDNS."
            } else if self.config.lan {
                "Cho phép kết nối qua địa chỉ IPv4."
            } else {
                "Chỉ cho phép kết nối từ máy này."
            };
            ui.label(RichText::new(access).color(palette.muted));
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            if self.config.lan {
                ui.add_enabled_ui(self.after_stop.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Tên WebDAV trong LAN");
                        let field = ui.add(
                            TextEdit::singleline(&mut self.local_name_edit).desired_width(176.0),
                        );
                        let changed = self.local_name_edit != self.config.local_name;
                        if ui
                            .add_enabled(changed, egui::Button::new("Áp dụng tên"))
                            .pointer()
                            .clicked()
                            || (changed
                                && field.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            self.apply_local_name();
                        }
                    });
                });
                ui.separator();
            }
            ui.add_enabled_ui(self.server.is_none(), |ui| {
                heading(ui, Icon::Shield, "Kết nối và xác thực", 17.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Giao thức");
                    self.dirty |= ui
                        .selectable_value(&mut self.config.https, false, "HTTP")
                        .pointer()
                        .changed();
                    self.dirty |= ui
                        .selectable_value(&mut self.config.https, true, "HTTPS")
                        .pointer()
                        .changed();
                    ui.add_space(17.0);
                    ui.label("Cổng");
                    self.dirty |= ui
                        .add(TextEdit::singleline(&mut self.config.port).desired_width(68.0))
                        .changed();
                });
                self.dirty |= ui
                    .checkbox(&mut self.config.lan, "Cho phép truy cập từ mạng LAN")
                    .pointer()
                    .changed();
                if self.config.lan && !self.config.https {
                    ui.label(
                        RichText::new("HTTP gửi thông tin đăng nhập qua mạng mà không mã hóa.")
                            .color(palette.error),
                    );
                }
                if self.config.https {
                    self.dirty |= choose_file(ui, "Chứng chỉ PEM", &mut self.config.cert_file);
                    self.dirty |= choose_file(ui, "Khóa riêng PEM", &mut self.config.key_file);
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.label("Tên đăng nhập");
                        self.dirty |= ui
                            .add(TextEdit::singleline(&mut self.config.user).desired_width(155.0))
                            .changed();
                    });
                    ui.vertical(|ui| {
                        ui.label("Mật khẩu");
                        self.dirty |= ui
                            .add(
                                TextEdit::singleline(&mut self.config.password)
                                    .password(!self.show_password)
                                    .desired_width(165.0),
                            )
                            .changed();
                    });
                    ui.vertical(|ui| {
                        ui.add_space(22.0);
                        ui.checkbox(&mut self.show_password, "Hiện").pointer();
                    });
                });
            });
        });
    }

    fn create_transfer_qr(&mut self, ctx: &Context) {
        let result = (|| -> Result<TransferQr> {
            let server = self.server.as_ref().context("Hãy kết nối máy chủ trước")?;
            anyhow::ensure!(
                self.config.lan,
                "Hãy bật truy cập từ mạng LAN trong Kết nối"
            );
            let host = if self.config.https {
                self.config
                    .hostname()?
                    .context("Chưa đặt tên máy cho HTTPS")?
            } else {
                server::local_ip()
                    .context("Không tìm thấy địa chỉ IPv4 của máy tính")?
                    .to_string()
            };
            let ticket = match self.transfer_mode {
                TransferMode::Receive => server.transfers.issue(&self.config.transfer_dir)?,
                TransferMode::Send => server.transfers.offer(&self.send_files)?,
            };
            let url = format!("{}{}", self.url(&host).trim_end_matches('/'), ticket.path);
            let qr = qrcode::QrCode::new(url.as_bytes())
                .map_err(|_| anyhow::anyhow!("Không tạo được mã QR"))?;
            let width = qr.width() + 8;
            let mut image = egui::ColorImage::filled([width, width], Color32::WHITE);
            for y in 0..qr.width() {
                for x in 0..qr.width() {
                    if qr[(x, y)] == qrcode::Color::Dark {
                        image.pixels[(y + 4) * width + x + 4] = Color32::BLACK;
                    }
                }
            }
            let texture = ctx.load_texture("transfer-qr", image, egui::TextureOptions::NEAREST);
            Ok(TransferQr {
                url,
                texture,
                ticket,
            })
        })();
        match result {
            Ok(qr) => match self.transfer_mode {
                TransferMode::Receive => self.transfer_qr = Some(qr),
                TransferMode::Send => self.send_qr = Some(qr),
            },
            Err(error) => self.report(error),
        }
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let palette = Palette::get(ui);
        card(ui, |ui| {
            heading(ui, Icon::Monitor, "Giao diện", 17.0);
            ui.label(
                RichText::new("Chọn cách hiển thị cho cửa sổ Tranferit.").color(palette.muted),
            );
            ui.horizontal_wrapped(|ui| {
                for (theme, icon, label) in [
                    (Theme::Light, Icon::Sun, "Sáng"),
                    (Theme::Dark, Icon::Moon, "Tối"),
                    (Theme::System, Icon::Monitor, "Hệ thống"),
                ] {
                    let selected = self.config.theme == theme;
                    if button(ui, icon, label, ButtonStyle::Choice { selected }).clicked()
                        && !selected
                    {
                        self.config.theme = theme;
                        self.dirty = true;
                        apply_theme(ui.ctx(), theme);
                        self.save();
                    }
                }
            });
        });
        ui.add_space(5.0);
        card(ui, |ui| {
            heading(ui, Icon::Play, "Khởi động và nguồn điện", 17.0);
            #[cfg(windows)]
            {
                let mut autostart = self.windows_autostart;
                if ui
                    .checkbox(&mut autostart, "Khởi động cùng Windows")
                    .pointer()
                    .changed()
                {
                    self.set_windows_autostart(autostart);
                }
                ui.label(
                    RichText::new("Mở Tranferit trong khay hệ thống khi đăng nhập Windows.")
                        .color(palette.muted),
                );
                ui.separator();
            }
            #[cfg(windows)]
            let legacy_autostart = self.windows_autostart;
            #[cfg(not(windows))]
            let legacy_autostart = false;
            let mut start = self
                .config
                .start_server_on_launch
                .unwrap_or(legacy_autostart);
            if ui
                .checkbox(&mut start, "Tự khởi động máy chủ khi mở Tranferit")
                .pointer()
                .changed()
            {
                self.config.start_server_on_launch = Some(start);
                self.dirty = true;
                self.save();
            }
            ui.label(
                RichText::new("Dùng cấu hình WebDAV đã lưu để khởi động máy chủ.")
                    .color(palette.muted),
            );
            #[cfg(windows)]
            {
                ui.separator();
                let mut sleep = self.config.prevent_sleep;
                if ui
                    .checkbox(&mut sleep, "Chống máy tính ngủ khi máy chủ chạy")
                    .pointer()
                    .changed()
                {
                    self.set_prevent_sleep(sleep);
                }
            }
            #[cfg(not(windows))]
            ui.label(
                RichText::new("Khởi động cùng Windows và chống ngủ có trên bản Windows.")
                    .color(palette.muted),
            );
        });
    }

    fn transfer_page(&mut self, ui: &mut Ui) {
        let palette = Palette::get(ui);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                for (mode, icon, label) in [
                    (TransferMode::Receive, Icon::Download, "Nhận tệp"),
                    (TransferMode::Send, Icon::Upload, "Gửi tệp"),
                ] {
                    let selected = self.transfer_mode == mode;
                    if button(ui, icon, label, ButtonStyle::Choice { selected }).clicked() {
                        self.transfer_mode = mode;
                    }
                }
            });
            ui.separator();
            if !self.config.lan {
                ui.label("Bật truy cập từ mạng LAN trong Kết nối và khởi động lại máy chủ để dùng điện thoại.");
                return;
            }
            if self.transfer_mode == TransferMode::Send {
                if button(ui, Icon::Upload, "Chọn tệp gửi", ButtonStyle::Secondary).clicked()
                {
                    if let Some(files) = rfd::FileDialog::new().pick_files() {
                        if let Some(server) = &self.server {
                            server.transfers.revoke_outgoing();
                        }
                        self.send_qr = None;
                        self.send_files = files;
                        self.create_transfer_qr(ui.ctx());
                    }
                }
                if self.send_files.is_empty() {
                    ui.label("Chọn một hoặc nhiều tệp để tạo mã QR tải về.");
                    return;
                }
                for file in &self.send_files {
                    ui.label(file.file_name().unwrap_or_default().to_string_lossy());
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    heading(ui, Icon::Folder, "Thư mục lưu tệp", 17.0);
                    if ui.button("Chọn thư mục").pointer().clicked() {
                        let mut picker = rfd::FileDialog::new();
                        if self.config.transfer_dir.is_dir() {
                            picker = picker.set_directory(&self.config.transfer_dir);
                        }
                        if let Some(directory) = picker.pick_folder() {
                            if let Some(server) = &self.server {
                                server.transfers.revoke_incoming();
                            }
                            self.transfer_qr = None;
                            self.config.transfer_dir = directory;
                            self.dirty = true;
                            self.save();
                            self.create_transfer_qr(ui.ctx());
                        }
                    }
                });
                if self.config.transfer_dir.as_os_str().is_empty() {
                    ui.label(RichText::new("Chọn nơi lưu để tạo mã QR.").color(palette.muted));
                    return;
                }
                ui.label(
                    RichText::new(self.config.transfer_dir.display().to_string())
                        .color(palette.muted),
                );
            }
            ui.separator();
            if button(ui, Icon::Qr, "Tạo mã QR mới", ButtonStyle::Secondary).clicked() {
                self.create_transfer_qr(ui.ctx());
            }
            let (qr, instruction) = match self.transfer_mode {
                TransferMode::Receive => (
                    &self.transfer_qr,
                    "Quét bằng điện thoại cùng mạng Wi-Fi để gửi tệp vào máy tính.",
                ),
                TransferMode::Send => (
                    &self.send_qr,
                    "Quét bằng điện thoại cùng mạng Wi-Fi để mở danh sách và tải tệp về.",
                ),
            };
            if let Some(qr) = qr {
                if qr.ticket.expires <= std::time::Instant::now() {
                    ui.label("Mã đã hết hạn. Bấm tạo mã QR mới để tiếp tục.");
                    return;
                }
                ui.label(instruction);
                let side = (242.0 / qr.texture.size()[0] as f32).floor().max(1.0)
                    * qr.texture.size()[0] as f32;
                ui.image((qr.texture.id(), Vec2::splat(side)));
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Mã có hiệu lực trong 10 phút.").color(palette.muted));
                    if button(ui, Icon::Copy, "Sao chép liên kết", ButtonStyle::Secondary).clicked()
                    {
                        ui.ctx().copy_text(qr.url.clone());
                    }
                });
            }
        });
    }

    fn shares_page(&mut self, ui: &mut Ui) {
        let palette = Palette::get(ui);
        card(ui, |ui| {
            ui.add_enabled_ui(self.server.is_none(), |ui| {
                ui.horizontal(|ui| {
                    heading(ui, Icon::Folder, "Danh sách thư mục", 17.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, Icon::Plus, "Thêm thư mục", ButtonStyle::Secondary).clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                let stem = path.file_name().unwrap_or_default().to_string_lossy()
                                    .chars().map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '-' })
                                    .collect::<String>();
                                let stem = stem.trim_matches('-');
                                let stem = if stem.is_empty() { "share" } else { stem };
                                let mut name = stem.to_owned();
                                let mut suffix = 2;
                                while self.config.folders.iter().any(|share| share.name.eq_ignore_ascii_case(&name)) {
                                    name = format!("{stem}-{suffix}");
                                    suffix += 1;
                                }
                                self.config.folders.push(Share { name, path, ..Share::default() });
                                self.dirty = true;
                            }
                        }
                    });
                });
                ui.label(RichText::new("Media · WebDAV thông thường     Document · Thư viện lưới và bảng trong trình duyệt").color(palette.muted));
                if self.config.folders.is_empty() {
                    ui.label(RichText::new("Chưa có thư mục chia sẻ.").color(palette.muted));
                }
                let mut remove = None;
                for (index,share) in self.config.folders.iter_mut().enumerate() {
                    ui.separator();
                    ui.push_id(index, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Tên URL");
                            self.dirty |= ui.add(TextEdit::singleline(&mut share.name).desired_width(118.0)).changed();
                            ui.label("Kiểu");
                            egui::ComboBox::from_id_salt("kind")
                                .width(100.0).selected_text(match share.kind { ShareKind::Media => "Media", ShareKind::Document => "Document" })
                                .show_ui(ui, |ui| {
                                    self.dirty |= ui.selectable_value(&mut share.kind, ShareKind::Media,"Media").pointer().changed();
                                    self.dirty |= ui.selectable_value(&mut share.kind, ShareKind::Document,"Document").pointer().changed();
                                }).response.pointer();
                            self.dirty |= ui.checkbox(&mut share.readonly,"Chỉ đọc").pointer().changed();
                            if ui.button("Đổi thư mục").pointer().clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_directory(&share.path).pick_folder() {
                                    share.path = path;
                                    self.dirty = true;
                                }
                            }
                            if ui.button(RichText::new("Bỏ chia sẻ").color(palette.error)).pointer().clicked() { remove = Some(index); }
                        });
                        ui.label(RichText::new(share.path.display().to_string()).color(palette.muted));
                    });
                }
                if let Some(index) = remove { self.config.folders.remove(index); self.dirty = true; }
            });
        });
    }

    fn logs_page(&self, ui: &mut Ui) {
        let palette = Palette::get(ui);
        card(ui, |ui| {
            let logs = self.log.entries();
            ui.horizontal(|ui| {
                heading(ui, Icon::Logs, "Yêu cầu trong phiên này", 17.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Xóa nhật ký").pointer().clicked() {
                        self.log.clear();
                    }
                    if button(ui, Icon::Copy, "Sao chép", ButtonStyle::Secondary).clicked() {
                        ui.ctx().copy_text(logs.join("\n"));
                    }
                });
            });
            if logs.is_empty() {
                ui.label(RichText::new("Chưa có hoạt động.").color(palette.muted));
            } else {
                let text = logs
                    .iter()
                    .rev()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut readonly = text.as_str();
                ui.add(
                    TextEdit::multiline(&mut readonly)
                        .id_salt("session-log")
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace)
                        .frame(false),
                )
                .on_hover_cursor(CursorIcon::Text);
            }
        });
    }
}

#[cfg(windows)]
struct DesktopApp(Rc<RefCell<App>>);

#[cfg(windows)]
impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.0.borrow_mut().update(ctx, frame);
    }
}

impl App {
    fn sidebar(&mut self, ctx: &Context, palette: Palette) {
        egui::SidePanel::left("navigation")
            .exact_width(196.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.sidebar)
                    .inner_margin(Margin::symmetric(14, 22)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Icon::Transfer.badge(ui, 38.0, palette.primary, palette.primary_text);
                    ui.label(title(crate::APP_NAME, 23.0).color(palette.text));
                });
                ui.add_space(25.0);
                for page in [
                    Page::Server,
                    Page::Transfer,
                    Page::Shares,
                    Page::Logs,
                    Page::Settings,
                ] {
                    let selected = self.page == page;
                    let enabled = page != Page::Transfer
                        || (self.server.is_some() && self.after_stop.is_none());
                    let response = ui
                        .add_enabled_ui(enabled, |ui| {
                            button(
                                ui,
                                page.icon(),
                                page.title(),
                                ButtonStyle::Navigation { selected },
                            )
                        })
                        .inner;
                    let response =
                        response.on_disabled_hover_text("Khởi động máy chủ để truyền tệp.");
                    if response.clicked() && !selected {
                        self.page = page;
                        self.notice = None;
                        if page == Page::Transfer
                            && self.transfer_mode == TransferMode::Receive
                            && self.config.lan
                            && self.transfer_qr.is_none()
                            && !self.config.transfer_dir.as_os_str().is_empty()
                        {
                            self.create_transfer_qr(ctx);
                        }
                    }
                }
            });
    }

    fn server_controls(&mut self, ui: &mut Ui, palette: Palette) {
        let running = self.server.is_some();
        let idle = self.after_stop.is_none();
        let (status, fill, color) = match self.after_stop {
            Some(AfterStop::Restart) => ("Đang khởi động lại", palette.tint, palette.accent),
            Some(AfterStop::StayStopped) => ("Đang dừng", palette.tint, palette.accent),
            None if running => ("Đang chạy", palette.success_tint, palette.success),
            None => ("Đã dừng", palette.field, palette.muted),
        };
        let (toggle_icon, toggle_label) = if running {
            (Icon::Stop, "Dừng máy chủ")
        } else {
            (Icon::Play, "Khởi động")
        };

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.horizontal(|ui| {
                    Icon::Server.badge(ui, 40.0, fill, color);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(title("Máy chủ WebDAV", 15.0));
                        ui.label(RichText::new(status).size(13.0).color(color));
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled_ui(idle, |ui| {
                            button(ui, toggle_icon, toggle_label, ButtonStyle::Primary)
                        })
                        .inner
                        .clicked()
                    {
                        self.toggle_server();
                    }
                    let refresh = ui
                        .add_enabled_ui(running && idle, |ui| {
                            button(ui, Icon::Refresh, "Refresh", ButtonStyle::Secondary)
                        })
                        .inner;
                    if refresh
                        .on_hover_text("Khởi động lại máy chủ và hủy các mã QR hiện tại.")
                        .on_disabled_hover_text("Refresh dùng khi máy chủ đang chạy.")
                        .clicked()
                    {
                        self.stop_server(AfterStop::Restart);
                    }
                    if self.dirty
                        && button(ui, Icon::Save, "Lưu cấu hình", ButtonStyle::Secondary).clicked()
                    {
                        self.save();
                    }
                });
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll_server();
        #[cfg(windows)]
        self.sync_tray();
        if self.server.is_some() {
            ctx.request_repaint_after(if self.after_stop.is_some() {
                Duration::from_millis(50)
            } else {
                Duration::from_millis(350)
            });
        }
        let palette = Palette::for_context(ctx);
        self.sidebar(ctx, palette);
        if let Some((ok, message)) = &self.notice {
            egui::TopBottomPanel::bottom("notice")
                .frame(
                    Frame::new()
                        .fill(palette.canvas)
                        .inner_margin(Margin::symmetric(24, 10)),
                )
                .show(ctx, |ui| {
                    ui.label(RichText::new(message).color(if *ok {
                        palette.success
                    } else {
                        palette.error
                    }));
                });
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(Margin::symmetric(24, 21)),
            )
            .show(ctx, |ui| {
                heading(ui, self.page.icon(), self.page.title(), 27.0);
                ui.label(RichText::new(self.page.description()).color(palette.muted));
                ui.add_space(6.0);
                self.server_controls(ui, palette);
                ui.add_space(5.0);
                egui::ScrollArea::vertical()
                    .id_salt(self.page.title())
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Server => self.server_page(ui),
                        Page::Transfer => self.transfer_page(ui),
                        Page::Shares => self.shares_page(ui),
                        Page::Logs => self.logs_page(ui),
                        Page::Settings => self.settings_page(ui),
                    });
            });
    }
}

fn choose_file(ui: &mut Ui, label: &str, path: &mut PathBuf) -> bool {
    let palette = Palette::get(ui);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        if ui.button(label).pointer().clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                *path = file;
                changed = true;
            }
        }
        if !path.as_os_str().is_empty() {
            ui.label(RichText::new(path.display().to_string()).color(palette.muted));
        }
    });
    changed
}

trait PointerCursor {
    fn pointer(self) -> Self;
}

impl PointerCursor for egui::Response {
    fn pointer(self) -> Self {
        self.on_hover_cursor(CursorIcon::PointingHand)
    }
}
