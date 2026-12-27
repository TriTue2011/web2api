# Dịch vụ phụ `zalo-ca-nhan` (Node) — cầu nối Zalo cá nhân

Dịch vụ Node chạy trong container phụ, kết nối Zalo bằng tài khoản CÁ NHÂN qua
thư viện `zca-js` (API **không chính thức** của Zalo, chép luồng từ c2a —
xem mục «Tận dụng từ c2a» trong báo cáo NV172 và lời dẫn đầu `zalo-client.js`),
phơi một HTTP nội bộ nhỏ cho module `modules/zalo-ca-nhan` của web2api.

> ⚠️ **CẢNH BÁO RỦI RO**: Zalo không cung cấp API này chính thức. Dùng dịch vụ
> này có thể bị Zalo **khoá tài khoản** bất cứ lúc nào; chủ máy tự chịu. Chỉ
> dùng tài khoản phụ, đừng dùng tài khoản chính/ngân hàng. Dịch vụ **mặc định
> không tự chạy gì** — phải đặt `ZALO_KHOA` và đăng nhập QR thì mới hoạt động.

## Hợp đồng HTTP (mọi route trừ trang QR đều cần `Authorization: Bearer <ZALO_KHOA>`)

| Route | Việc |
|---|---|
| `GET /suc-khoe` | `{ok, zca_san_sang, dang_nhap, so_tin_nhan, che_do}` — không chứa bí mật |
| `POST /tai-khoan/dang-nhap-qr` | Bắt đầu đăng nhập QR → `{ok, url_qr, het_han_giay: 120}` |
| `GET /qr/<token>` | Trang quét QR (HTML, CSP `default-src 'none'`); token trong URL chỉ dùng **một lần** |
| `GET /hop-thoai` | `[{thread_id, loai: 0\|1, ten}]` — bạn bè + nhóm của tài khoản |
| `POST /gui-tin` | `{thread_id, loai, van_ban, kieu_chu?: [{start, len, st}], tep?: {ten, kieu, du_lieu_base64}}` (`kieu_chu` tính theo UTF-16, `st` như `"c_db342e,b"`; Zalo từ chối kiểu thì gửi lại chữ thuần) — hạn tốc độ: ≥2 s/lần, ≤20/phút |
| `GET /tin-moi?tu=<seq>` | Đệm vòng 200 tin nhận mới nhất (chỉ tin của người khác); phản hồi kèm `tu_moi` và `phien` (nhãn phiên khởi động — module dùng để phát hiện dịch vụ khởi động lại, seq bị đặt lại) |
| `POST /dang-xuat` | Đăng xuất + xoá chứng chỉ lưu `cred_*.json` |

## Chạy

```bash
# Sinh khoá (tự đặt, ≥24 ký tự) — dùng CHUNG một giá trị cho container và module:
openssl rand -hex 32

docker build -t zalo-ca-nhan dich-vu/zalo-ca-nhan
docker run -d --name zalo-ca-nhan \
  -e ZALO_KHOA='<khoá vừa sinh>' \
  -v zalo-ca-nhan-data:/data \
  -p 127.0.0.1:8703:8703 \
  zalo-ca-nhan
```

Dịch vụ nghe `0.0.0.0:8703` **trong container** (nghe loopback trong
container thì cổng publish không với tới được tiến trình), nhưng cổng
**chỉ publish về `127.0.0.1` của máy chủ** (`-p 127.0.0.1:8703:8703` như
trên) — module web2api trên máy chủ gọi qua `127.0.0.1:8703` (đúng kiểm
loopback của module). **Tuyệt đối không** publish `8703:8703` trần hay mở
cổng ra LAN/Internet: ai với tới cổng này kèm khoá là gửi/đọc được tin của
tài khoản. Biến môi trường: `ZALO_KHOA` (bắt buộc, thiếu/ngắn thì dịch vụ
**từ chối khởi động**), `ZALO_PORT` (8703), `ZALO_HOST` (loopback, hoặc
`0.0.0.0` trong container như Dockerfile đã đặt), `ZALO_DATA` (`/data`),
`ZALO_GUI_CACH_GI_MS` (2000), `ZALO_GUI_TOI_DA_PHUT` (20).

## Đăng nhập

```bash
curl -s -X POST -H "Authorization: Bearer $ZALO_KHOA" http://127.0.0.1:8703/tai-khoan/dang-nhap-qr
# → {"ok":true,"url_qr":"/qr/<token>",...} — mở trang đó MỘT lần bằng trình duyệt
# trên máy nội bộ, quét bằng ứng dụng Zalo trong 120 giây.
```

Chứng chỉ phiên (`cred_<ownId>.json`: imei/cookie/userAgent) lưu trong `/data`
quyền 0600 — đây là **bí mật tương đương mật khẩu**: không sao chép ra ngoài,
không đưa vào log. Khởi động lại, dịch vụ tự khôi phục phiên từ chứng chỉ; hỏng
thì phải quét QR lại.

## Kiểm tra

```bash
npm test   # node --test test/*.test.js, adapter GIẢ — không chạm Zalo thật
```

Tài nguyên: chưa đo RAM/đĩa thật (ghi `null` ở manifest module). **Chưa kiểm
với Zalo thật** trong môi trường nộp bài.
