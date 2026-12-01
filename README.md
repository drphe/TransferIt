# MiniWebDAV (Rust)

MiniWebDAV là ứng dụng desktop tiếng Việt tích hợp máy chủ WebDAV. Bản Rust Windows x64 build từ mã trong `src/` và dùng trực tiếp qua `MiniWebDAV-Rust-x64.exe`.

## Dùng chương trình

1. Trong **Thư mục chia sẻ**, thêm thư mục và chọn **Tên URL**, **Kiểu** và quyền **Chỉ đọc**.
2. Trong **Máy chủ WebDAV**, nhập tên đăng nhập, mật khẩu và cổng rồi bấm **Khởi động**. Cổng mặc định là `5005`.
3. Dùng **Sao chép URL** để lấy địa chỉ máy chủ. Ví dụ với cổng `8080`, các thư mục tên `music`, `video` và `ebooks` xuất hiện tại `http://IP:8080/music/`, `http://IP:8080/video/` và `http://IP:8080/ebooks/`.

### Kiểu chia sẻ

- **Media** giữ cách truy cập WebDAV thông thường, ví dụ để ứng dụng nhạc hoặc video mở dữ liệu. Thư mục đã lưu từ phiên bản trước mặc định thuộc kiểu này.
- **Document** mở thư viện trong trình duyệt, với chế độ **Lưới** kiểu kệ sách hoặc **Bảng**, đường dẫn điều hướng và thư mục con. Thư viện ẩn các mục có tên bắt đầu bằng dấu chấm hoặc được Windows đánh dấu Hidden. PDF có thể mở trong trình xem của trình duyệt. Các định dạng như DOCX tải về để mở bằng ứng dụng phù hợp. Ứng dụng khách WebDAV vẫn có thể dùng cùng đường dẫn và tuân theo quyền **Chỉ đọc** của thư mục.

Trong thư viện **Document**, dùng **Tìm trong thư viện** để tìm theo tên trên toàn bộ thư mục chia sẻ, gồm cả thư mục con. Kết quả cập nhật khi gõ và hỗ trợ nhập tiếng Việt có dấu hoặc không dấu. Xóa từ khóa để quay về danh sách thư mục hiện tại.

### Truy cập LAN và khay hệ thống

Bật **Cho phép truy cập từ mạng LAN** để thiết bị khác kết nối. Tên mặc định là `bs-phe.local`. Bạn có thể đổi trong **Tên WebDAV trong LAN** bằng nút **Áp dụng tên**. URL IPv4 phụ hiển thị bên dưới URL .local để dùng trên thiết bị hoặc mạng không hỗ trợ mDNS. Windows Firewall có thể cần cho phép TCP trên cổng WebDAV và UDP 5353 trên mạng riêng. Nếu bật HTTPS, hãy dùng chứng chỉ PEM hợp lệ cho tên bạn chọn và cung cấp khóa riêng PEM.

Trên Windows, bấm **X** để ẩn cửa sổ và tiếp tục phục vụ. Nhấp đúp biểu tượng khay hoặc chọn **Cài đặt…** để mở lại. Khay có tùy chọn **Tự khởi động cùng Windows**, **Chống Sleep khi đang chạy** và **Thoát**. Trong tab **Nhật ký hoạt động**, bạn có thể kéo chọn một đoạn nhật ký hoặc sao chép cả phiên.

Cấu hình Rust, gồm mật khẩu WebDAV, nằm tại `%LOCALAPPDATA%\MiniWebDAV\settings-rust.json`. Nếu tệp chưa có, ứng dụng có thể đọc cấu hình Python `config_v3.json` trong cùng thư mục. Nhật ký lưu tối đa 250 mục trong bộ nhớ của phiên hiện tại.

## Build từ mã nguồn

Trên Windows x64 với Rust stable và Visual Studio Build Tools (Desktop development with C++):

```powershell
cargo build --release --locked
```

Tệp build nằm tại `target\release\miniwebdav.exe`. Trên Linux có MinGW-w64 x64:

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Trên Linux có X11 và OpenGL, dùng `cargo run --locked` để mở giao diện. Có thể chạy trực tiếp máy chủ từ cấu hình JSON bằng `cargo run --locked -- --serve /path/to/config.json`.
