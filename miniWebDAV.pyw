# miniWebDAV.py
import sys
import os
import socket
import threading
import winreg
import json
import subprocess
import ctypes
import time
import traceback
import logging
from logging.handlers import RotatingFileHandler
from datetime import datetime
from PyQt6.QtWidgets import (
    QApplication, QWidget, QVBoxLayout, QHBoxLayout, QFormLayout,
    QLabel, QLineEdit, QPushButton, QFileDialog, QMessageBox,
    QSystemTrayIcon, QMenu, QStyle, QCheckBox, QComboBox, QGroupBox, QScrollArea, QTabWidget
)
from PyQt6.QtGui import QIcon, QAction, QFont
from PyQt6.QtCore import Qt, QTimer, QMetaObject, Q_ARG, pyqtSlot

from wsgidav.wsgidav_app import WsgiDAVApp
from wsgidav.fs_dav_provider import FilesystemProvider
from cheroot import wsgi
from cheroot.ssl.builtin import BuiltinSSLAdapter
import webbrowser

# ===== DEBUG HELPER =====
def setup_debug_log():
    """Tạo file debug log khi chạy exe/pyw, và bảo vệ stdout/stderr khỏi None"""
    is_frozen = getattr(sys, 'frozen', False)
    is_pyw = sys.argv[0].endswith('.pyw') if sys.argv else False
    
    if is_frozen or is_pyw or sys.stdout is None or sys.stderr is None:
        try:
            if is_frozen:
                debug_dir = os.path.dirname(sys.executable)
            else:
                debug_dir = os.path.dirname(os.path.abspath(__file__))
                
            debug_file = os.path.join(debug_dir, 'debug.log')
            log_file = open(debug_file, 'a', encoding='utf-8')
            sys.stderr = log_file
            sys.stdout = log_file
            
            print(f"\n{'='*60}")
            print(f"App started at {datetime.now()}")
            print(f"sys.argv: {sys.argv}")
            print(f"frozen: {is_frozen}, pyw: {is_pyw}")
            print(f"{'='*60}\n")
        except Exception:
            devnull = open(os.devnull, 'w')
            sys.stdout = devnull
            sys.stderr = devnull

setup_debug_log()

# ===== HÀM LẤY ĐƯỜNG DẪN =====
def get_app_path():
    if getattr(sys, 'frozen', False):
        return os.path.dirname(sys.executable)
    else:
        return os.path.dirname(os.path.abspath(__file__))

def get_config_dir():
    if getattr(sys, 'frozen', False):
        config_dir = os.path.join(os.path.dirname(sys.executable), "config")
    else:
        app_data = os.getenv('LOCALAPPDATA') or os.getenv('APPDATA') or "C:\\"
        config_dir = os.path.join(app_data, "MiniWebDAV")
    
    os.makedirs(config_dir, exist_ok=True)
    return config_dir

# ===== HÀM LOGGING =====
def setup_logging(log_dir, enabled=True, debug=False):
    os.makedirs(log_dir, exist_ok=True)

    logger = logging.getLogger("MiniWebDAV")
    logger.handlers.clear()
    logger.propagate = False
    logger.setLevel(logging.DEBUG if debug else logging.INFO)

    formatter = logging.Formatter(
        "%(asctime)s | %(levelname)-8s | %(name)s | %(message)s",
        datefmt="%Y-%m-%d %H:%M:%S",
    )

    log_path = os.path.join(log_dir, "miniwebdav.log")
    file_handler = RotatingFileHandler(
        log_path,
        maxBytes=5 * 1024 * 1024,
        backupCount=5,
        encoding="utf-8",
    )
    file_handler.setLevel(logging.DEBUG if debug else logging.INFO)
    file_handler.setFormatter(formatter)
    logger.addHandler(file_handler)

    is_console = not sys.argv[0].endswith('.pyw') and not getattr(sys, 'frozen', False)
    if is_console:
        console = logging.StreamHandler(sys.stdout)
        console.setLevel(logging.DEBUG if debug else logging.INFO)
        console.setFormatter(formatter)
        logger.addHandler(console)

    dav_logger = logging.getLogger("wsgidav")
    dav_logger.handlers.clear()
    dav_logger.propagate = False
    dav_logger.setLevel(logging.DEBUG if debug else logging.INFO)
    dav_logger.addHandler(file_handler)

    return logger

# ===== HÀM LẤY IP LAN =====
def get_local_ip():
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.connect(("8.8.8.8", 80))
        ip = s.getsockname()[0]
        s.close()
        return ip
    except Exception:
        return "127.0.0.1"

# ===== HÀM CHỐNG SLEEP =====
def prevent_sleep(enable=True):
    try:
        ES_CONTINUOUS = 0x80000000
        ES_SYSTEM_REQUIRED = 0x00000001
        if enable:
            ctypes.windll.kernel32.SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)
            return True
        else:
            ctypes.windll.kernel32.SetThreadExecutionState(ES_CONTINUOUS)
            return True
    except Exception:
        return False

def is_sleep_prevented():
    try:
        key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\SynPC\AntiSleep", 0, winreg.KEY_READ)
        value, _ = winreg.QueryValueEx(key, "Enabled")
        winreg.CloseKey(key)
        return bool(value)
    except:
        return False

def save_sleep_state(enabled):
    try:
        key = winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\SynPC\AntiSleep")
        winreg.SetValueEx(key, "Enabled", 0, winreg.REG_DWORD, 1 if enabled else 0)
        winreg.CloseKey(key)
        return True
    except Exception:
        return False

# ===== CÁC HÀM FIREWALL =====
def get_rule_name():
    if getattr(sys, 'frozen', False):
        base_name = os.path.splitext(os.path.basename(sys.executable))[0]
        return f"{base_name}_WebDAV"
    else:
        return "Mini_WebDAV_PythonDev"

def get_exe_path():
    if getattr(sys, 'frozen', False):
        return sys.executable
    else:
        return sys.argv[0] if sys.argv[0].endswith('.py') else sys.executable

def check_and_add_firewall_rule():
    try:
        rule_name = get_rule_name()
        exe_path = get_exe_path()
        check_cmd = f'netsh advfirewall firewall show rule name="{rule_name}"'
        result = subprocess.run(check_cmd, shell=True, capture_output=True, text=True, encoding='utf-8', errors='ignore')
        
        if "Không tìm thấy" in result.stdout or "No rule" in result.stdout or "not found" in result.stdout.lower() or result.returncode != 0:
            config_dir = get_config_dir()
            config_file = os.path.join(config_dir, "config_v3.json")
            port = 8080
            try:
                if os.path.exists(config_file):
                    with open(config_file, 'r', encoding='utf-8') as f:
                        config = json.load(f)
                        port = config.get("port", "8080")
            except:
                pass
            
            add_cmd_webdav = f'netsh advfirewall firewall add rule name="{rule_name}" dir=in action=allow protocol=TCP localport={port} program="{exe_path}" profile=private,public'
            add_cmd_https = f'netsh advfirewall firewall add rule name="{rule_name}_HTTPS" dir=in action=allow protocol=TCP localport=443 program="{exe_path}" profile=private,public'
            
            bat_content = f'''@echo off
echo Adding firewall rules for MiniWebDAV...
{add_cmd_webdav}
{add_cmd_https}
echo Done!
timeout /t 2 >nul
'''
            bat_path = os.path.join(os.environ['TEMP'], f'add_firewall_rule_{os.getpid()}.bat')
            with open(bat_path, 'w', encoding='utf-8') as f:
                f.write(bat_content)
            ret = ctypes.windll.shell32.ShellExecuteW(None, "runas", "cmd.exe", f'/c "{bat_path}"', None, 1)
            if ret > 32:
                time.sleep(2)
                try: os.remove(bat_path)
                except: pass
    except Exception as e:
        pass

# ===== ACCESS LOG MIDDLEWARE =====
class AccessLogMiddleware:
    def __init__(self, app, logger):
        self.app = app
        self.logger = logger

    def __call__(self, environ, start_response):
        status_holder = {"status": 500, "size": 0}
        start_time = time.perf_counter()

        def capture_start_response(status, response_headers, exc_info=None):
            try:
                status_holder["status"] = int(str(status).split(" ", 1)[0])
            except Exception:
                status_holder["status"] = 500
            for key, value in response_headers:
                if key.lower() == "content-length":
                    try:
                        status_holder["size"] = int(value)
                    except Exception:
                        pass
                    break
            return start_response(status, response_headers, exc_info)

        remote = environ.get("REMOTE_ADDR", "-")
        user = environ.get("REMOTE_USER") or environ.get("HTTP_REMOTE_USER") or "-"
        method = environ.get("REQUEST_METHOD", "-")
        path = environ.get("RAW_URI") or environ.get("PATH_INFO", "-")
        query = environ.get("QUERY_STRING", "")
        if query and "?" not in path:
            path = f"{path}?{query}"

        try:
            result = self.app(environ, capture_start_response)
            body_chunks = []
            total = 0
            for chunk in result:
                if chunk:
                    total += len(chunk)
                body_chunks.append(chunk)
            if status_holder["size"] <= 0:
                status_holder["size"] = total
            return body_chunks
        except Exception:
            status_holder["status"] = 500
            raise
        finally:
            elapsed_ms = (time.perf_counter() - start_time) * 1000
            self.logger.info(
                "ACCESS ip=%s user=%s method=%s path=%s status=%s size=%s duration_ms=%.1f",
                remote, user, method, path, status_holder["status"],
                status_holder["size"], elapsed_ms
            )

# ===== COMPONENT: DÒNG QUẢN LÝ TỪNG THƯ MỤC =====
class FolderRow(QWidget):
    def __init__(self, parent=None, name="", path="", readonly=True):
        super().__init__(parent)
        layout = QHBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        
        self.name_input = QLineEdit(name)
        self.name_input.setPlaceholderText("Tên link (vd: Box)")
        
        self.path_input = QLineEdit(path)
        self.path_input.setPlaceholderText("Đường dẫn thực tế...")
        self.path_input.setReadOnly(True)
        
        self.btn_browse = QPushButton("...")
        self.btn_browse.setFixedWidth(30)
        self.btn_browse.clicked.connect(self.browse_folder)
        
        self.chk_readonly = QCheckBox("Read-only")
        self.chk_readonly.setChecked(readonly)
        
        self.btn_remove = QPushButton("X")
        self.btn_remove.setFixedWidth(30)
        
        layout.addWidget(self.name_input, 2)
        layout.addWidget(self.path_input, 4)
        layout.addWidget(self.btn_browse)
        layout.addWidget(self.chk_readonly)
        layout.addWidget(self.btn_remove)
        
    def browse_folder(self):
        folder = QFileDialog.getExistingDirectory(self, "Chọn thư mục chia sẻ")
        if folder:
            self.path_input.setText(folder)
            if not self.name_input.text():
                self.name_input.setText(os.path.basename(folder).lower())

# ===== LỚP CHÍNH =====
class PyQtWebDAVApp(QWidget):
    def __init__(self):
        super().__init__()
        self.webdav_server = None
        self.server_thread = None
        self.is_running = False
        self.is_starting = False
        self.app_name = "MiniWebDAV"
        self.folder_rows = []
        
        self.anti_sleep_enabled = is_sleep_prevented()
        if self.anti_sleep_enabled:
            prevent_sleep(True)
        
        self.app_dir = get_app_path()
        self.config_dir = get_config_dir()
        self.config_file = os.path.join(self.config_dir, "config_v3.json")
        
        self.config = {
            "protocol": "WebDAV (HTTP)",
            "server": "",
            "port": "8080",
            "user": "admin",
            "password": "123",
            "cert_file": "",
            "key_file": "",
            "logging_enabled": True,
            "debug_mode": False,
            "log_dir": "",
            "folders": []
        }
        
        self.log_dir = os.path.join(self.config_dir, "logs")
        self.logger = setup_logging(
            self.log_dir,
            enabled=True,
            debug=False,
        )
        
        self.load_config()
        
        self.log_dir = self.config.get("log_dir") or os.path.join(self.config_dir, "logs")
        self.logger = setup_logging(
            self.log_dir,
            enabled=self.config.get("logging_enabled", True),
            debug=self.config.get("debug_mode", False),
        )
        
        self.logger.info("="*60)
        self.logger.info("MiniWebDAV starting...")
        self.logger.info(f"App path: {self.app_dir}")
        self.logger.info(f"Config dir: {self.config_dir}")
        self.logger.info(f"Frozen: {getattr(sys, 'frozen', False)}")
        self.logger.info("="*60)
        
        self.init_ui()
        self.init_tray()
        
        if self.config["folders"]:
            QTimer.singleShot(1000, self.toggle_server)
        else:
            self.show_window()

    def load_config(self):
        if os.path.exists(self.config_file):
            try:
                with open(self.config_file, 'r', encoding='utf-8') as f:
                    saved_config = json.load(f)
                    self.config.update(saved_config)
                    if hasattr(self, 'logger'):
                        self.logger.info("Config loaded from: %s", self.config_file)
            except Exception as e:
                if hasattr(self, 'logger'):
                    self.logger.warning("Cannot load config: %s", e)
                else:
                    print(f"Cannot load config: {e}")

    def save_config(self):
        try:
            os.makedirs(self.config_dir, exist_ok=True)
            self.config["protocol"] = self.combo_protocol.currentText()
            self.config["server"] = self.server_input.currentText().strip()
            self.config["port"] = self.port_input.text().strip()
            self.config["user"] = self.user_input.text()
            self.config["password"] = self.pass_input.text()
            self.config["cert_file"] = self.cert_input.text().strip()
            self.config["key_file"] = self.key_input.text().strip()
            self.config["logging_enabled"] = self.chk_logging.isChecked()
            self.config["debug_mode"] = self.chk_debug.isChecked()
            self.config["log_dir"] = self.log_dir_input.text().strip() or os.path.join(self.config_dir, "logs")
            
            folders = []
            for row in self.folder_rows:
                folders.append({
                    "name": row.name_input.text().strip(),
                    "path": row.path_input.text().strip(),
                    "readonly": row.chk_readonly.isChecked()
                })
            self.config["folders"] = folders
            
            with open(self.config_file, 'w', encoding='utf-8') as f:
                json.dump(self.config, f, indent=4, ensure_ascii=False)
            self.logger.debug("Config saved to: %s", self.config_file)
        except Exception as e:
            self.logger.error("Cannot save config: %s", e)

    def init_ui(self):
        self.setWindowTitle("Mini WebDAV Server")
        # Giảm chiều cao mặc định xuống 400
        self.setMinimumSize(400, 300)
        self.resize(450, 350)
        
        main_layout = QVBoxLayout()
        main_layout.setContentsMargins(10, 10, 10, 10)
        main_layout.setSpacing(10)
        
        # === TABS ===
        self.top_tabs = QTabWidget()
        self.top_tabs.setDocumentMode(True)
        # Đã bỏ giới hạn chiều cao tối đa của tab widget để giao diện co giãn tốt hơn
        
        # --- TAB 1: Connection ---
        connection_tab = QWidget()
        connection_layout = QVBoxLayout(connection_tab)
        connection_layout.setContentsMargins(10, 10, 10, 10)
        connection_layout.setSpacing(8)
        
        form_layout = QFormLayout()
        form_layout.setSpacing(6)
        
        # Protocol
        self.combo_protocol = QComboBox()
        self.combo_protocol.addItems(["WebDAV (HTTP)", "WebDAV (HTTPS)"])
        self.combo_protocol.setCurrentText(self.config.get("protocol", "WebDAV (HTTP)"))
        self.combo_protocol.currentTextChanged.connect(self.on_protocol_changed)
        form_layout.addRow("Protocol:", self.combo_protocol)
        
        # Server và Port
        server_port_layout = QHBoxLayout()
        server_port_layout.setSpacing(8)
        self.server_input = QComboBox()
        self.server_input.setEditable(True)
        
        local_ip = get_local_ip()
        hostname = socket.gethostname().lower()
        local_domain = f"{hostname}.local"
        
        options = []
        if local_ip != "127.0.0.1": 
            options.append(local_ip)
        options.append(local_domain)
        options.append("127.0.0.1")
        
        saved_server = self.config.get("server", "")
        if saved_server and saved_server not in options:
            options.insert(0, saved_server)
        self.server_input.addItems(options)
        if saved_server in options: 
            self.server_input.setCurrentText(saved_server)
        else: 
            self.server_input.setCurrentText(options[0] if options else "")
        
        self.port_input = QLineEdit(self.config.get("port", "8080"))
        self.port_input.setFixedWidth(70)
        
        server_port_layout.addWidget(self.server_input)
        server_port_layout.addWidget(QLabel("Port:"))
        server_port_layout.addWidget(self.port_input)
        form_layout.addRow("Server:", server_port_layout)
        
        # URL Preview
        self.url_preview = QLabel()
        self.url_preview.setStyleSheet("color: blue; text-decoration: underline;")
        self.url_preview.setCursor(Qt.CursorShape.PointingHandCursor)
        self.url_preview.mousePressEvent = self.open_url_in_browser
        
        self.combo_protocol.currentIndexChanged.connect(self.update_url_preview)
        self.server_input.currentTextChanged.connect(self.update_url_preview)
        self.port_input.textChanged.connect(self.update_url_preview)
        self.update_url_preview()
        
        form_layout.addRow("URL:", self.url_preview)
        
        # Username
        self.user_input = QLineEdit(self.config.get("user", ""))
        form_layout.addRow("Username:", self.user_input)
        
        # Password
        pass_layout = QHBoxLayout()
        pass_layout.setContentsMargins(0, 0, 0, 0)
        pass_layout.setSpacing(4)
        self.pass_input = QLineEdit(self.config.get("password", ""))
        self.pass_input.setEchoMode(QLineEdit.EchoMode.Password)
        self.btn_eye = QPushButton("👁")
        self.btn_eye.setFixedWidth(30)
        self.btn_eye.clicked.connect(self.toggle_password_visibility)
        pass_layout.addWidget(self.pass_input)
        pass_layout.addWidget(self.btn_eye)
        form_layout.addRow("Password:", pass_layout)
        
        # SSL Configuration
        self.ssl_widget = QWidget()
        ssl_layout = QFormLayout(self.ssl_widget)
        ssl_layout.setContentsMargins(0, 5, 0, 0)
        ssl_layout.setSpacing(4)
        
        cert_layout = QHBoxLayout()
        cert_layout.setSpacing(4)
        self.cert_input = QLineEdit(self.config.get("cert_file", ""))
        btn_cert = QPushButton("...")
        btn_cert.setFixedWidth(30)
        btn_cert.clicked.connect(self.browse_cert)
        cert_layout.addWidget(self.cert_input)
        cert_layout.addWidget(btn_cert)
        ssl_layout.addRow("Cert File:", cert_layout)
        
        key_layout = QHBoxLayout()
        key_layout.setSpacing(4)
        self.key_input = QLineEdit(self.config.get("key_file", ""))
        btn_key = QPushButton("...")
        btn_key.setFixedWidth(30)
        btn_key.clicked.connect(self.browse_key)
        key_layout.addWidget(self.key_input)
        key_layout.addWidget(btn_key)
        ssl_layout.addRow("Key File:", key_layout)
        
        self.ssl_widget.setVisible("HTTPS" in self.combo_protocol.currentText())
        form_layout.addRow(self.ssl_widget)
        
        connection_layout.addLayout(form_layout)
        connection_layout.addStretch()
        self.top_tabs.addTab(connection_tab, "Connection")

        # --- TAB 2: Folder --- (Đã chuyển GroupBox Folder vào đây)
        folder_tab = QWidget()
        folder_layout = QVBoxLayout(folder_tab)
        folder_layout.setContentsMargins(10, 10, 10, 10)
        folder_layout.setSpacing(8)
        
        self.scroll_area = QScrollArea()
        self.scroll_area.setWidgetResizable(True)
        # Đã bỏ giới hạn maximum height của scroll area
        
        self.scroll_widget = QWidget()
        self.scroll_layout = QVBoxLayout(self.scroll_widget)
        self.scroll_layout.setContentsMargins(4, 4, 4, 4)
        self.scroll_layout.setSpacing(4)
        self.scroll_layout.setAlignment(Qt.AlignmentFlag.AlignTop)
        
        self.scroll_area.setWidget(self.scroll_widget)
        folder_layout.addWidget(self.scroll_area)
        
        btn_add_folder = QPushButton("+ Add Folder")
        btn_add_folder.clicked.connect(self.add_empty_folder_row)
        folder_layout.addWidget(btn_add_folder)
        
        self.top_tabs.addTab(folder_tab, "Folder")
        
        # --- TAB 3: Log ---
        log_tab = QWidget()
        log_layout = QVBoxLayout(log_tab)
        log_layout.setContentsMargins(10, 10, 10, 10)
        log_layout.setSpacing(8)
        
        logging_group = QGroupBox("Logging Configuration")
        logging_layout = QFormLayout(logging_group)
        logging_layout.setSpacing(6)
        
        self.chk_logging = QCheckBox("Enable log file")
        self.chk_logging.setChecked(self.config.get("logging_enabled", True))
        
        self.chk_debug = QCheckBox("Debug mode")
        self.chk_debug.setChecked(self.config.get("debug_mode", False))
        
        log_dir_layout = QHBoxLayout()
        log_dir_layout.setSpacing(4)
        self.log_dir_input = QLineEdit(self.config.get("log_dir", self.log_dir))
        btn_log_dir = QPushButton("...")
        btn_log_dir.setFixedWidth(30)
        btn_log_dir.clicked.connect(self.browse_log_dir)
        log_dir_layout.addWidget(self.log_dir_input)
        log_dir_layout.addWidget(btn_log_dir)
        
        logging_layout.addRow(self.chk_logging)
        logging_layout.addRow(self.chk_debug)
        logging_layout.addRow("Log directory:", log_dir_layout)
        log_layout.addWidget(logging_group)
        
        log_info = QLabel(
            "Access log: IP • User • Method • Path • Status • Size • Duration\n"
            "Levels: INFO • WARNING • ERROR • DEBUG\n"
            "Log rotation: 5 MB/file × 5 files"
        )
        log_info.setWordWrap(True)
        log_layout.addWidget(log_info)
        log_layout.addStretch()
        
        self.top_tabs.addTab(log_tab, "Log")
        
        # Gắn Top Tabs vào Main Layout
        main_layout.addWidget(self.top_tabs)
        
        # === Bottom controls ===
        bottom_layout = QHBoxLayout()
        bottom_layout.setSpacing(10)
        
        self.status_label = QLabel("Trạng thái: Đang tắt")
        font = QFont()
        font.setBold(True)
        self.status_label.setFont(font)
        
        self.btn_toggle = QPushButton("Connect / Start")
        self.btn_toggle.setMinimumHeight(35)
        self.btn_toggle.clicked.connect(self.toggle_server)
        
        self.btn_refresh = QPushButton("Refresh")
        self.btn_refresh.setMinimumHeight(35)
        self.btn_refresh.setEnabled(False)
        self.btn_refresh.clicked.connect(self.refresh_server)
        
        bottom_layout.addWidget(self.status_label)
        bottom_layout.addStretch()
        bottom_layout.addWidget(self.btn_refresh)
        bottom_layout.addWidget(self.btn_toggle)
        main_layout.addLayout(bottom_layout)
        
        # Load saved folders
        for f in self.config.get("folders", []):
            self.add_folder_row(f.get("name", ""), f.get("path", ""), f.get("readonly", True))
        if not self.folder_rows: 
            self.add_empty_folder_row()
        
        self.setLayout(main_layout)

    def open_url_in_browser(self, event):
        url = self.url_preview.text()
        if url:
            webbrowser.open(url)

    def toggle_password_visibility(self):
        if self.pass_input.echoMode() == QLineEdit.EchoMode.Password:
            self.pass_input.setEchoMode(QLineEdit.EchoMode.Normal)
        else:
            self.pass_input.setEchoMode(QLineEdit.EchoMode.Password)

    def browse_log_dir(self):
        folder = QFileDialog.getExistingDirectory(self, "Chọn thư mục lưu log", self.log_dir_input.text() or self.log_dir)
        if folder:
            self.log_dir_input.setText(folder)

    def browse_cert(self):
        file, _ = QFileDialog.getOpenFileName(self, "Chọn File Certificate", "", "Certificate Files (*.crt *.pem *.cer);;All Files (*.*)")
        if file: self.cert_input.setText(file)

    def browse_key(self):
        file, _ = QFileDialog.getOpenFileName(self, "Chọn File Private Key", "", "Key Files (*.key *.pem);;All Files (*.*)")
        if file: self.key_input.setText(file)

    def on_protocol_changed(self, text):
        if "HTTPS" in text: 
            self.port_input.setText("443")
            self.ssl_widget.setVisible(True)
        else: 
            self.port_input.setText("8080")
            self.ssl_widget.setVisible(False)
        self.update_url_preview()

    def update_url_preview(self):
        protocol = "http" if "HTTP" in self.combo_protocol.currentText() else "https"
        server = self.server_input.currentText().strip() or "localhost"
        port = self.port_input.text().strip()
        self.url_preview.setText(f"{protocol}://{server}:{port}/")

    def add_empty_folder_row(self):
        self.add_folder_row("", "", True)
        
    def add_folder_row(self, name, path, readonly):
        row = FolderRow(name=name, path=path, readonly=readonly)
        row.btn_remove.clicked.connect(lambda: self.remove_folder_row(row))
        self.folder_rows.append(row)
        self.scroll_layout.addWidget(row)
        
    def remove_folder_row(self, row):
        if row in self.folder_rows:
            self.folder_rows.remove(row)
            self.scroll_layout.removeWidget(row)
            row.deleteLater()

    def init_tray(self):
        self.tray_icon = QSystemTrayIcon(self)
        icon = self.style().standardIcon(QStyle.StandardPixmap.SP_DriveNetIcon)
        self.tray_icon.setIcon(icon)
        tray_menu = QMenu()
        
        self.action_autostart = QAction("Tự khởi động", self, checkable=True)
        self.action_autostart.setChecked(self.check_autostart())
        self.action_autostart.triggered.connect(self.toggle_autostart)
        tray_menu.addAction(self.action_autostart)
        
        self.action_antisleep = QAction("Chống Sleep", self, checkable=True)
        self.action_antisleep.setChecked(self.anti_sleep_enabled)
        self.action_antisleep.triggered.connect(self.toggle_antisleep)
        tray_menu.addAction(self.action_antisleep)
        
        tray_menu.addSeparator()
        self.action_toggle = QAction("Tắt Server", self)
        self.action_toggle.triggered.connect(self.toggle_server)
        tray_menu.addAction(self.action_toggle)
        
        action_settings = QAction("Cài đặt...", self)
        action_settings.triggered.connect(self.show_window)
        tray_menu.addAction(action_settings)
        
        tray_menu.addSeparator()
        action_exit = QAction("Thoát", self)
        action_exit.triggered.connect(self.exit_app)
        tray_menu.addAction(action_exit)
        
        self.tray_icon.setContextMenu(tray_menu)
        self.tray_icon.show()
        self.tray_icon.activated.connect(self.tray_icon_activated)

    def toggle_antisleep(self, checked):
        try:
            if checked:
                if prevent_sleep(True):
                    self.anti_sleep_enabled = True
                    save_sleep_state(True)
            else:
                if prevent_sleep(False):
                    self.anti_sleep_enabled = False
                    save_sleep_state(False)
        except Exception as e:
            self.logger.error("Anti-sleep error: %s", e)

    def check_autostart(self):
        try:
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run", 0, winreg.KEY_READ)
            winreg.QueryValueEx(key, self.app_name)
            winreg.CloseKey(key)
            return True
        except WindowsError: 
            return False

    def toggle_autostart(self, checked):
        key_path = r"Software\Microsoft\Windows\CurrentVersion\Run"
        try:
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_path, 0, winreg.KEY_SET_VALUE)
            if checked:
                script_path = os.path.abspath(sys.argv[0])
                if getattr(sys, 'frozen', False):
                    cmd = f'"{script_path}"'
                else:
                    cmd = f'"{sys.executable}" "{script_path}"'
                winreg.SetValueEx(key, self.app_name, 0, winreg.REG_SZ, cmd)
                self.logger.info("Auto-start enabled")
            else:
                winreg.DeleteValue(key, self.app_name)
                self.logger.info("Auto-start disabled")
            winreg.CloseKey(key)
        except Exception as e:
            self.logger.error("Auto-start error: %s", e)

    def check_server_status(self, port):
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.settimeout(2)
            result = sock.connect_ex(('127.0.0.1', port))
            sock.close()
            return result == 0
        except:
            return False

    def run_server(self):
        try:
            protocol = self.combo_protocol.currentText()
            host = "0.0.0.0"
            port = int(self.port_input.text().strip() or 8080)
            
            valid_rows = [r for r in self.folder_rows if r.path_input.text() and os.path.exists(r.path_input.text())]
            if not valid_rows:
                error_msg = "No valid folders to share"
                self.logger.error(error_msg)
                QMetaObject.invokeMethod(self, "show_server_error", 
                                       Qt.ConnectionType.QueuedConnection,
                                       Q_ARG(str, error_msg))
                return

            virtual_root_dav = os.path.join(self.config_dir, "VirtualRoot_WebDAV")
            os.makedirs(virtual_root_dav, exist_ok=True)
            
            for item in os.listdir(virtual_root_dav):
                item_path = os.path.join(virtual_root_dav, item)
                if os.path.isdir(item_path):
                    try: 
                        import shutil
                        shutil.rmtree(item_path)
                    except: 
                        pass

            provider_mapping = {}
            provider_mapping["/"] = FilesystemProvider(virtual_root_dav, readonly=True)
            
            user = self.user_input.text().strip()
            password = self.pass_input.text().strip()
            
            for idx, row in enumerate(valid_rows):
                name = row.name_input.text().strip()
                path = row.path_input.text().strip()
                is_readonly = row.chk_readonly.isChecked()
                
                if not name:
                    name = os.path.basename(path)
                    if not name: 
                        name = f"Folder_{idx+1}"
                
                display_name = name.strip('/\\ ').lower()
                if not display_name:
                    display_name = f"Folder_{idx+1}"
                    
                dummy_path = os.path.join(virtual_root_dav, display_name)
                os.makedirs(dummy_path, exist_ok=True)
                
                provider = FilesystemProvider(path, readonly=is_readonly)
                provider_mapping["/" + display_name] = provider

            self.log_dir = self.config.get("log_dir") or os.path.join(self.config_dir, "logs")
            self.logger = setup_logging(
                self.log_dir,
                enabled=self.config.get("logging_enabled", True),
                debug=self.config.get("debug_mode", False),
            )

            config = {
                "host": host,
                "port": port,
                "provider_mapping": provider_mapping,
                "verbose": 4 if self.config.get("debug_mode", False) else 3,
                "logging": {
                    "enable": True,
                    "logger_date_format": "%Y-%m-%d %H:%M:%S",
                    "logger_format": "%(asctime)s | %(levelname)-8s | %(name)s | %(message)s",
                },
                "dir_browser": {
                    "enable": True,
                    "directory_slash": True,
                },
            }
            
            if user and password:
                config["simple_dc"] = {
                    "user_mapping": {
                        "*": {user: {"password": password}}
                    }
                }

            self.logger.info("="*60)
            self.logger.info("SERVER STARTING")
            self.logger.info(f"Host: {host}")
            self.logger.info(f"Port: {port}")
            self.logger.info(f"Protocol: {protocol}")
            self.logger.info(f"Shares: {list(provider_mapping.keys())}")
            self.logger.info(f"Debug mode: {self.config.get('debug_mode', False)}")
            self.logger.info("="*60)

            dav_app = WsgiDAVApp(config)
            app = AccessLogMiddleware(dav_app, self.logger)
            self.webdav_server = wsgi.Server((config["host"], config["port"]), app)
            
            if "HTTPS" in protocol:
                cert = self.cert_input.text().strip()
                key = self.key_input.text().strip()
                if cert and os.path.exists(cert) and key and os.path.exists(key):
                    self.webdav_server.ssl_adapter = BuiltinSSLAdapter(cert, key)
                    self.logger.info(f"SSL enabled with cert: {cert}")
                else:
                    raise Exception("SSL certificate or key file not found")
            
            self.logger.info("SERVER STARTED SUCCESSFULLY on %s:%d", host, port)
            
            QMetaObject.invokeMethod(self, "on_server_started", 
                                   Qt.ConnectionType.QueuedConnection)
            
            self.webdav_server.start()
            
        except Exception as e:
            error_msg = f"{str(e)}\n{traceback.format_exc()}"
            self.logger.error("SERVER ERROR: %s", error_msg)
            
            QMetaObject.invokeMethod(self, "show_server_error", 
                                   Qt.ConnectionType.QueuedConnection,
                                   Q_ARG(str, str(e)))
    @pyqtSlot()
    def on_server_started(self):
        self.is_running = True
        self.is_starting = False
        
        protocol = self.combo_protocol.currentText()
        self.btn_toggle.setEnabled(True)
        self.btn_toggle.setText("Disconnect / Stop")
        self.btn_refresh.setEnabled(True)
        self.toggle_ui_inputs(False)
        
        self.status_label.setText(f"Trạng thái: Đang chạy ({'HTTPS' if 'HTTPS' in protocol else 'HTTP'})")
        self.status_label.setStyleSheet("color: green;")
        
        self.action_toggle.setText("Tắt Server")
        self.tray_icon.setToolTip("Mini WebDAV (Đang chạy)")
        
        self.logger.info("UI updated: Server is running")

    @pyqtSlot(str)
    def show_server_error(self, error_msg):
        self.is_starting = False
        self.stop_server()
        
        QMessageBox.critical(
            self, 
            "Lỗi Server", 
            f"Không thể khởi động server:\n\n{error_msg}\n\nVui lòng kiểm tra file log để biết chi tiết."
        )
        self.logger.error("Server error displayed to user: %s", error_msg)

    def toggle_server(self):
        if self.is_starting:
            return
            
        if not self.is_running:
            protocol = self.combo_protocol.currentText()
            
            if "HTTPS" in protocol:
                cert = self.cert_input.text().strip()
                key = self.key_input.text().strip()
                if not cert or not os.path.exists(cert) or not key or not os.path.exists(key):
                    QMessageBox.warning(
                        self, 
                        "Lỗi SSL", 
                        "Để bật HTTPS, bạn phải chọn Certificate và Private Key hợp lệ!"
                    )
                    self.show_window()
                    return
            
            # Kiểm tra folder (Nếu thiếu sẽ tự động chuyển sang tab Folder)
            valid_folders = [r for r in self.folder_rows if r.path_input.text() and os.path.exists(r.path_input.text())]
            if not valid_folders:
                self.show_window()
                # Chuyển focus sang tab "Folder" (index 1)
                self.top_tabs.setCurrentIndex(1)
                
                QMessageBox.warning(
                    self, 
                    "Cảnh báo", 
                    "Vui lòng thêm ít nhất một thư mục hợp lệ và có thực trên máy!"
                )
                return
            
            self.save_config()
            
            self.log_dir = self.config.get("log_dir") or os.path.join(self.config_dir, "logs")
            self.logger = setup_logging(
                self.log_dir,
                enabled=self.config.get("logging_enabled", True),
                debug=self.config.get("debug_mode", False),
            )
            
            self.logger.info("START SERVER REQUESTED")
            
            self.is_starting = True
            self.server_thread = threading.Thread(target=self.run_server, daemon=True)
            self.server_thread.start()
            
            self.btn_toggle.setEnabled(False)
            self.btn_toggle.setText("Đang khởi động...")
            self.status_label.setText("Trạng thái: Đang khởi động...")
            self.status_label.setStyleSheet("color: orange;")
            
            def check_startup():
                if not self.is_starting:
                    return
                    
                port = int(self.port_input.text().strip() or 8080)
                if self.check_server_status(port):
                    self.is_running = True
                    self.is_starting = False
                    self.btn_toggle.setEnabled(True)
                    self.btn_toggle.setText("Disconnect / Stop")
                    self.btn_refresh.setEnabled(True)
                    self.toggle_ui_inputs(False)
                    self.status_label.setText(f"Trạng thái: Đang chạy ({'HTTPS' if 'HTTPS' in protocol else 'HTTP'})")
                    self.status_label.setStyleSheet("color: green;")
                    self.action_toggle.setText("Tắt Server")
                    self.tray_icon.setToolTip("Mini WebDAV (Đang chạy)")
                    self.logger.info("Server startup confirmed")
                else:
                    QTimer.singleShot(1000, check_startup)
            
            QTimer.singleShot(2000, check_startup)
            
        else:
            self.stop_server()

    def toggle_ui_inputs(self, enabled):
        self.combo_protocol.setEnabled(enabled)
        self.server_input.setEnabled(enabled)
        self.port_input.setEnabled(enabled)
        self.user_input.setEnabled(enabled)
        self.pass_input.setEnabled(enabled)
        self.btn_eye.setEnabled(enabled)
        self.cert_input.setEnabled(enabled)
        self.key_input.setEnabled(enabled)
        self.chk_logging.setEnabled(enabled)
        self.chk_debug.setEnabled(enabled)
        self.log_dir_input.setEnabled(enabled)
        for row in self.folder_rows:
            row.name_input.setEnabled(enabled)
            row.path_input.setEnabled(enabled)
            row.btn_browse.setEnabled(enabled)
            row.chk_readonly.setEnabled(enabled)
            row.btn_remove.setEnabled(enabled)

    def stop_server(self):
        self.is_starting = False
        self.logger.info("STOP SERVER REQUESTED")
        
        if self.webdav_server:
            try:
                self.webdav_server.stop()
                self.logger.info("Server stopped successfully")
            except Exception as e:
                self.logger.error("Error stopping server: %s", e)
            self.webdav_server = None
        
        self.is_running = False
        self.btn_toggle.setEnabled(True)
        self.btn_toggle.setText("Connect / Start")
        self.btn_refresh.setEnabled(False)
        self.toggle_ui_inputs(True)
        
        self.status_label.setText("Trạng thái: Đang tắt")
        self.status_label.setStyleSheet("color: black;")
        
        self.action_toggle.setText("Bật Server")
        self.tray_icon.setToolTip("Mini WebDAV (Đang tắt)")

    def refresh_server(self):
        self.logger.info("REFRESH SERVER REQUESTED")
        self.stop_server()
        QTimer.singleShot(500, self.toggle_server)

    def show_window(self):
        self.showNormal()
        self.activateWindow()

    def tray_icon_activated(self, reason):
        if reason == QSystemTrayIcon.ActivationReason.DoubleClick:
            self.show_window()

    def closeEvent(self, event):
        self.save_config()
        self.hide()
        event.ignore()

    def exit_app(self):
        self.logger.info("EXITING APPLICATION")
        self.save_config()
        if self.anti_sleep_enabled:
            prevent_sleep(False)
            save_sleep_state(False)
        if self.is_running:
            self.stop_server()
        
        for handler in self.logger.handlers[:]:
            handler.close()
            self.logger.removeHandler(handler)
        
        QApplication.quit()

# ===== MAIN =====
if __name__ == "__main__":
    app = QApplication(sys.argv)
    
    mutex_name = "MiniWebDAV_Mutex_SingleInstance"
    mutex = ctypes.windll.kernel32.CreateMutexW(None, False, mutex_name)
    if ctypes.windll.kernel32.GetLastError() == 183:
        QMessageBox.warning(
            None, 
            "Thông báo", 
            "Chương trình đang được chạy rồi!\nVui lòng kiểm tra dưới khay hệ thống (System Tray)."
        )
        sys.exit(0)
    
    threading.Thread(target=check_and_add_firewall_rule, daemon=True).start()
    
    QApplication.setQuitOnLastWindowClosed(False)
    window = PyQtWebDAVApp()
    
    def handle_exception(exc_type, exc_value, exc_traceback):
        if issubclass(exc_type, KeyboardInterrupt):
            sys.__excepthook__(exc_type, exc_value, exc_traceback)
            return
        error_msg = f"Unhandled exception: {exc_type.__name__}: {exc_value}\n{traceback.format_tb(exc_traceback)}"
        try:
            window.logger.error(error_msg)
        except:
            pass
        sys.__excepthook__(exc_type, exc_value, exc_traceback)
    
    sys.excepthook = handle_exception
    
    sys.exit(app.exec())