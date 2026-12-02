use crate::{
    config::{Config, Share, ShareKind},
    server::{self, Log, Server},
};
use anyhow::{Context as _, Result};
use eframe::egui::{
    self, Align, Color32, Context, CursorIcon, FontData, FontFamily, FontId, Frame, Layout, Margin,
    RichText, Stroke, TextEdit, Ui, Vec2,
};
#[cfg(windows)]
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::runtime::Runtime;

const INK: Color32 = Color32::from_rgb(22, 38, 59);
const MUTED: Color32 = Color32::from_rgb(85, 105, 130);
const BLUE: Color32 = Color32::from_rgb(26, 92, 196);
const BG: Color32 = Color32::from_rgb(243, 247, 252);
const LINE: Color32 = Color32::from_rgb(218, 227, 239);
const PALE: Color32 = Color32::from_rgb(230, 240, 255);
const GREEN: Color32 = Color32::from_rgb(10, 111, 78);
const ERROR: Color32 = Color32::from_rgb(156, 40, 40);

pub fn launch(runtime: Runtime, start_in_tray: bool) -> Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1060.0, 730.0])
        .with_min_inner_size([820.0, 580.0]);
    #[cfg(windows)]
    let viewport = viewport
        .with_icon(crate::tray::icon_data()?)
        .with_visible(!start_in_tray);
    eframe::run_native(
        "MiniTranfer",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| {
            theme(&cc.egui_ctx);
            let mut app = App::new(runtime);
            if app.config.start_server_on_launch.unwrap_or(start_in_tray) && app.notice.is_none() {
                app.toggle_server();
            }
            #[cfg(windows)]
            let app = {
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

fn theme(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        (
            "Noto",
            include_bytes!("../assets/NotoSans-Regular.ttf").as_slice(),
        ),
        (
            "Noto Bold",
            include_bytes!("../assets/NotoSans-Bold.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Noto".into());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("Noto".into());
    fonts.families.insert(
        FontFamily::Name("Title".into()),
        vec!["Noto Bold".into(), "Noto".into()],
    );
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Light);
    let mut visuals = egui::Visuals::light();
    visuals.override_text_color = Some(INK);
    visuals.panel_fill = BG;
    visuals.window_fill = Color32::WHITE;
    visuals.extreme_bg_color = Color32::WHITE;
    visuals.selection.bg_fill = PALE;
    visuals.selection.stroke = Stroke::new(1.0_f32, BLUE);
    visuals.widgets.inactive.bg_fill = Color32::WHITE;
    visuals.widgets.inactive.weak_bg_fill = Color32::WHITE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);
    visuals.widgets.hovered.weak_bg_fill = PALE;
    visuals.widgets.hovered.bg_fill = PALE;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BLUE);
    ctx.set_visuals_of(egui::Theme::Light, visuals);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(13.0, 7.0);
        for (kind, size) in [
            (egui::TextStyle::Body, 14.0),
            (egui::TextStyle::Button, 14.0),
            (egui::TextStyle::Small, 12.0),
        ] {
            style.text_styles.insert(kind, FontId::proportional(size));
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Server,
    Transfer,
    Shares,
    Logs,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Server => "Kết nối",
            Self::Transfer => "Truyền tệp",
            Self::Shares => "Thư mục chia sẻ",
            Self::Logs => "Nhật ký hoạt động",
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
    stopping: bool,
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
            stopping: false,
            dirty: false,
            page: Page::Server,
            show_password: false,
            #[cfg(windows)]
            tray: None,
            #[cfg(windows)]
            tray_status: None,
            #[cfg(windows)]
            windows_autostart: crate::tray::autostart_enabled(),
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
        if self.stopping {
            return;
        }
        if let Some(server) = &self.server {
            server.stop();
            self.stopping = true;
            self.transfer_qr = None;
            self.send_qr = None;
            if self.page == Page::Transfer {
                self.page = Page::Server;
            }
        } else {
            match Server::start(&self.config, &self.runtime, self.log.clone()) {
                Ok(server) => {
                    self.server = Some(server);
                    self.save();
                }
                Err(error) => self.report(error),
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
            self.stopping = false;
            self.transfer_qr = None;
            self.send_qr = None;
            if self.page == Page::Transfer {
                self.page = Page::Server;
            }
            match outcome {
                Ok(()) => self.log.add("Máy chủ đã dừng"),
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
                tray.set_sleep(self.config.prevent_sleep);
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
            Action::Hide => {
                if self.dirty {
                    self.save();
                }
                return true;
            }
            Action::Toggle => self.toggle_server(),
            Action::Poll => self.poll_server(),
            Action::Autostart(enabled) => {
                if let Err(error) = tray::set_autostart(enabled) {
                    self.report(error);
                    return false;
                }
                self.windows_autostart = enabled;
            }
            Action::Sleep(enabled) => {
                if let Err(error) =
                    tray::prevent_sleep(enabled && self.server.is_some() && !self.stopping)
                {
                    self.report(error);
                    return false;
                }
                self.config.prevent_sleep = enabled;
                if let Some(tray) = &self.tray {
                    tray.set_sleep(enabled);
                }
                self.dirty = true;
                if !self.save() {
                    return false;
                }
            }
            Action::Quit => {
                if self.dirty && !self.save() {
                    return false;
                }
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
        let status = (self.server.is_some(), self.stopping);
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
                ui.label(title("Điểm kết nối", 17.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Sao chép URL").pointer().clicked() {
                        ui.ctx().copy_text(endpoint.clone());
                    }
                });
            });
            ui.label(RichText::new(endpoint).monospace().size(17.0).color(BLUE));
            if let (Some(_), Some(ip)) = (&host, ip) {
                let fallback = self.url(&ip.to_string());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("Địa chỉ IP phụ: {fallback}")).color(MUTED));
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
            ui.label(RichText::new(access).color(MUTED));
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.label(title("Tùy chỉnh", 17.0));
            let mut start = self.config.start_server_on_launch.unwrap_or(false);
            if ui
                .checkbox(&mut start, "Khởi chạy server khi mở chương trình")
                .pointer()
                .changed()
            {
                self.config.start_server_on_launch = Some(start);
                self.dirty = true;
                self.save();
            }
            #[cfg(windows)]
            {
                let mut autostart = self.windows_autostart;
                if ui
                    .checkbox(&mut autostart, "Khởi động cùng Windows")
                    .pointer()
                    .changed()
                {
                    self.tray_action(crate::tray::Action::Autostart(autostart));
                }
                let mut sleep = self.config.prevent_sleep;
                if ui
                    .checkbox(&mut sleep, "Chống máy tính ngủ khi máy chủ đang chạy")
                    .pointer()
                    .changed()
                {
                    self.tray_action(crate::tray::Action::Sleep(sleep));
                }
            }
            #[cfg(not(windows))]
            ui.add_enabled_ui(false, |ui| {
                ui.checkbox(&mut false, "Khởi động cùng Windows");
                ui.checkbox(&mut false, "Chống máy tính ngủ khi máy chủ đang chạy");
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            if self.config.lan {
                ui.add_enabled_ui(!self.stopping, |ui| {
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
                ui.label(title("Kết nối và xác thực", 17.0));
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
                            .color(ERROR),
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

    fn transfer_page(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.transfer_mode, TransferMode::Receive, "Nhận tệp")
                    .pointer();
                ui.selectable_value(&mut self.transfer_mode, TransferMode::Send, "Gửi tệp")
                    .pointer();
            });
            ui.separator();
            if !self.config.lan {
                ui.label("Bật truy cập từ mạng LAN trong Kết nối và khởi động lại máy chủ để dùng điện thoại.");
                return;
            }
            if self.transfer_mode == TransferMode::Send {
                if ui.button("Chọn tệp gửi").pointer().clicked() {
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
                    ui.label(title("Thư mục lưu tệp", 17.0));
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
                    ui.label(RichText::new("Chọn nơi lưu để tạo mã QR.").color(MUTED));
                    return;
                }
                ui.label(
                    RichText::new(self.config.transfer_dir.display().to_string()).color(MUTED),
                );
            }
            ui.separator();
            if ui.button("Tạo mã QR mới").pointer().clicked() {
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
                    ui.label(RichText::new("Mã có hiệu lực trong 10 phút.").color(MUTED));
                    if ui.button("Sao chép liên kết").pointer().clicked() {
                        ui.ctx().copy_text(qr.url.clone());
                    }
                });
            }
        });
    }

    fn shares_page(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.add_enabled_ui(self.server.is_none(), |ui| {
                ui.horizontal(|ui| {
                    ui.label(title("Danh sách thư mục",17.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("+ Thêm thư mục").pointer().clicked() {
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
                ui.label(RichText::new("Media · WebDAV thông thường     Document · Thư viện lưới và bảng trong trình duyệt").color(MUTED));
                if self.config.folders.is_empty() {
                    ui.label(RichText::new("Chưa có thư mục chia sẻ.").color(MUTED));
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
                            if ui.button(RichText::new("Bỏ chia sẻ").color(ERROR)).pointer().clicked() { remove = Some(index); }
                        });
                        ui.label(RichText::new(share.path.display().to_string()).color(MUTED));
                    });
                }
                if let Some(index) = remove { self.config.folders.remove(index); self.dirty = true; }
            });
        });
    }

    fn logs_page(&self, ui: &mut Ui) {
        card(ui, |ui| {
            let logs = self.log.entries();
            ui.horizontal(|ui| {
                ui.label(title("Yêu cầu trong phiên này", 17.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Xóa nhật ký").pointer().clicked() {
                        self.log.clear();
                    }
                    if ui.button("Sao chép").pointer().clicked() {
                        ui.ctx().copy_text(logs.join("\n"));
                    }
                });
            });
            if logs.is_empty() {
                ui.label(RichText::new("Chưa có hoạt động.").color(MUTED));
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

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll_server();
        #[cfg(windows)]
        self.sync_tray();
        if self.server.is_some() {
            ctx.request_repaint_after(Duration::from_millis(350));
        }
        egui::TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(22, 15))
                    .stroke(Stroke::new(1.0_f32, LINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Frame::new()
                        .fill(BLUE)
                        .corner_radius(9)
                        .inner_margin(Margin::symmetric(9, 5))
                        .show(ui, |ui| {
                            ui.label(title("M", 19.0).color(Color32::WHITE));
                        });
                    ui.label(title("MiniTranfer", 21.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, fill, color) = if self.stopping {
                            ("Đang dừng", PALE, BLUE)
                        } else if self.server.is_some() {
                            ("Đang chạy", Color32::from_rgb(224, 246, 237), GREEN)
                        } else {
                            ("Đã dừng", BG, MUTED)
                        };
                        Frame::new()
                            .fill(fill)
                            .corner_radius(6)
                            .inner_margin(Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.label(title(text, 13.0).color(color));
                            });
                    });
                });
            });
        egui::SidePanel::left("navigation")
            .exact_width(190.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(13, 20)),
            )
            .show(ctx, |ui| {
                for page in [Page::Server, Page::Transfer, Page::Shares, Page::Logs] {
                    let selected = self.page == page;
                    let button = egui::Button::new(title(page.title(), 13.0).color(if selected {
                        BLUE
                    } else {
                        MUTED
                    }))
                    .fill(if selected { PALE } else { Color32::WHITE })
                    .stroke(Stroke::NONE)
                    .min_size(Vec2::new(ui.available_width(), 38.0));
                    let enabled =
                        page != Page::Transfer || (self.server.is_some() && !self.stopping);
                    if ui.add_enabled(enabled, button).pointer().clicked() {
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
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(Margin::same(24)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(title(self.page.title(), 25.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = if self.stopping {
                            "Đang dừng…"
                        } else if self.server.is_some() {
                            "Dừng máy chủ"
                        } else {
                            "Khởi động"
                        };
                        let button = egui::Button::new(title(label, 14.0).color(Color32::WHITE))
                            .fill(BLUE)
                            .stroke(Stroke::NONE)
                            .corner_radius(7);
                        if ui.add_enabled(!self.stopping, button).pointer().clicked() {
                            self.toggle_server();
                        }
                        if ui
                            .add_enabled(self.dirty, egui::Button::new("Lưu cấu hình"))
                            .pointer()
                            .clicked()
                        {
                            self.save();
                        }
                    });
                });
                ui.add_space(7.0);
                if let Some((ok, message)) = &self.notice {
                    ui.label(RichText::new(message).color(if *ok { GREEN } else { ERROR }));
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Server => self.server_page(ui),
                        Page::Transfer => self.transfer_page(ui),
                        Page::Shares => self.shares_page(ui),
                        Page::Logs => self.logs_page(ui),
                    });
            });
    }
}

fn title(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name("Title".into())))
}

fn card(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(11)
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            contents(ui);
        });
}

fn choose_file(ui: &mut Ui, label: &str, path: &mut PathBuf) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        if ui.button(label).pointer().clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                *path = file;
                changed = true;
            }
        }
        if !path.as_os_str().is_empty() {
            ui.label(RichText::new(path.display().to_string()).color(MUTED));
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
