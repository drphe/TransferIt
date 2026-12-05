# Tranferit

Tranferit là ứng dụng desktop chia sẻ thư mục và truyền tệp qua mã QR. Tải ứng dụng và mở trực tiếp. [Tranferit-x64.exe cho Windows x64](Tranferit-x64.exe)

Giao diện desktop lấy cảm hứng từ [DriveCraft](https://github.com/fballiano/drivecraft).

## Dùng chương trình

1. Trong **Thư mục chia sẻ**, thêm thư mục và chọn **Tên URL**, **Kiểu** và quyền **Chỉ đọc**.
2. Trong **Kết nối**, nhập tên đăng nhập, mật khẩu và cổng rồi bấm **Khởi động**. Cổng mặc định là `5005`.
3. Bấm **Mở** để mở địa chỉ máy chủ đang hiển thị bằng trình duyệt mặc định. **Sao chép URL** và **Sao chép IP** hiện phản hồi khi địa chỉ đã vào clipboard. Ví dụ với cổng `8080`, các thư mục tên `music`, `video` và `ebooks` xuất hiện tại `http://IP:8080/music/`, `http://IP:8080/video/` và `http://IP:8080/ebooks/`.

Cửa sổ mở với chiều cao 640 px ở tỷ lệ hiển thị 100% và có thể thu gọn thêm theo vùng làm việc của Windows. Bên trái nút **Refresh**, **↑** là tốc độ máy chủ gửi và **↓** là tốc độ máy chủ nhận. Đồng hồ cập nhật khoảng một giây một lần và chọn đơn vị B/s, KB/s, MB/s hoặc GB/s theo lưu lượng của Tranferit.

### Truyền tệp giữa máy tính và điện thoại

Trong **Kết nối**, bật **Cho phép truy cập từ mạng LAN** và khởi động máy chủ. Mở **Truyền tệp**, chọn **Gửi** hoặc **Nhận** trên máy tính, rồi quét mã bằng điện thoại cùng mạng Wi-Fi. Sau khi kết nối, bạn có thể chuyển loại ngay ở một trong hai thiết bị và cả hai giao diện sẽ cập nhật.

- **Tệp** cho phép gửi một hoặc nhiều tệp. Chọn thư mục lưu trên máy tính trước khi nhận. Mỗi tệp gửi từ điện thoại tối đa 2 GB. Nhấp vào thông báo Windows để mở thư mục lưu.
- **Thư mục** đóng gói thư mục gửi từ máy tính thành ZIP để tải trên điện thoại. Khi điện thoại hỗ trợ chọn thư mục, Tranferit lưu lại cây thư mục của các tệp đã gửi. Với trình duyệt thiếu trình chọn thư mục, có thể gửi ZIP qua mục **Tệp**.
- **Ghi chú** hiện ô nhập ở thiết bị gửi và hiện văn bản ở thiết bị nhận. Mỗi ghi chú tối đa 256 KB.
- **Bảng nhớ tạm** chuyển văn bản, tối đa 256 KB. Trên máy tính, nội dung mới được chép vào bảng nhớ tạm khi đang xem chế độ nhận. Trên điện thoại, dùng nút dán hoặc sao chép. Có thể thao tác trực tiếp trong ô văn bản nếu trình duyệt hạn chế quyền bảng nhớ tạm, chẳng hạn khi dùng HTTP.

Mã QR của mỗi hướng có hiệu lực 10 phút. Tạo mã mới chỉ thay mã của hướng đang dùng. Dừng hoặc khởi động lại máy chủ sẽ hủy cả hai mã.

Tab **Thông tin** hiển thị phiên bản, tên tác giả BS. Nguyễn Văn Phê và số điện thoại 058258099.

Trang gốc của máy chủ hiển thị các thư mục chia sẻ theo **Lưới** hoặc **Bảng**. Bấm tên thư mục để truy cập Media hoặc thư viện Document.

### Kiểu chia sẻ

- **Media** giữ cách truy cập WebDAV thông thường, ví dụ để ứng dụng nhạc hoặc video mở dữ liệu. Thư mục đã lưu từ phiên bản trước mặc định thuộc kiểu này.
- **Document** mở thư viện trong trình duyệt, với chế độ **Lưới** kiểu kệ sách hoặc **Bảng**, đường dẫn điều hướng và thư mục con. Thư viện ẩn các mục có tên bắt đầu bằng dấu chấm hoặc được Windows đánh dấu Hidden. PDF có thể mở trong trình xem của trình duyệt. Các định dạng như DOCX tải về để mở bằng ứng dụng phù hợp. Ứng dụng khách WebDAV vẫn có thể dùng cùng đường dẫn và tuân theo quyền **Chỉ đọc** của thư mục.

Trong thư viện **Document**, dùng **Tìm trong thư viện** để tìm theo tên trên toàn bộ thư mục chia sẻ, gồm cả thư mục con. Kết quả cập nhật khi gõ và hỗ trợ nhập tiếng Việt có dấu hoặc không dấu. Xóa từ khóa để quay về danh sách thư mục hiện tại.

### Khởi động lại máy chủ

Bấm **Refresh** khi máy chủ đang chạy. Tranferit dừng phiên hiện tại rồi mở lại máy chủ bằng cấu hình hiện tại. Sau khi khởi động lại, tạo mã QR mới nếu cần tiếp tục truyền tệp.

### Cài đặt

- **Ngôn ngữ** chuyển giao diện desktop và menu khay giữa **Tiếng Việt** và **English**. Tiếng Việt là mặc định.
- **Giao diện** chuyển giữa **Sáng**, **Tối** và **Hệ thống**. Lựa chọn được lưu cho lần mở sau.
- **Tự khởi động máy chủ khi mở Tranferit** tự bật máy chủ với cấu hình đã lưu.
- **Khởi động cùng Windows** mở ứng dụng trong khay khi đăng nhập. Bật thêm tùy chọn khởi chạy server nếu muốn máy chủ tự phục vụ ngay.
- **Chống máy tính ngủ** giữ máy thức trong thời gian máy chủ đang chạy. Tùy chọn này áp dụng trên Windows.

### Truy cập LAN và khay hệ thống

Bật **Cho phép truy cập từ mạng LAN** để thiết bị khác kết nối. Tên mặc định là `bs-phe.local`. Bạn có thể đổi trong **Tên máy chủ trong LAN** bằng nút **Áp dụng tên**. URL IPv4 phụ hiển thị bên dưới URL .local để dùng trên thiết bị hoặc mạng không hỗ trợ mDNS. Windows Firewall có thể cần cho phép TCP trên cổng máy chủ và UDP 5353 trên mạng riêng. Nếu bật HTTPS, hãy dùng chứng chỉ PEM hợp lệ cho tên bạn chọn và cung cấp khóa riêng PEM.

Trên Windows, bấm **X** để ẩn cửa sổ và tiếp tục phục vụ. Nhấp đúp biểu tượng khay hoặc chọn **Cài đặt…** để mở lại. Menu khay có các lệnh bật, dừng, khởi động lại máy chủ và thoát. Trong tab **Nhật ký**, bạn có thể kéo chọn một đoạn nhật ký hoặc sao chép cả phiên.

Tranferit đọc lại cấu hình của MiniTranfer, gồm mật khẩu WebDAV, tại `%LOCALAPPDATA%\MiniWebDAV\settings-rust.json`. Nếu tệp chưa có, ứng dụng có thể đọc cấu hình Python `config_v3.json` trong cùng thư mục. Nhật ký lưu tối đa 250 mục trong bộ nhớ của phiên hiện tại.

## Build từ mã nguồn

Trên Windows x64 với Rust stable và Visual Studio Build Tools (Desktop development with C++):

```powershell
cargo build --release --locked
```

Tệp build nằm tại `target\release\tranferit.exe`. Trên Linux có MinGW-w64 x64:

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Tệp Windows build chéo nằm tại `target/x86_64-pc-windows-gnu/release/tranferit.exe`.

Trên Linux có X11 và OpenGL, dùng `cargo run --locked` để mở giao diện. Có thể chạy trực tiếp máy chủ từ cấu hình JSON bằng `cargo run --locked -- --serve /path/to/config.json`.
