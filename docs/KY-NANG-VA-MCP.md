# Kỹ năng và MCP nên thêm

Không có gì ở mục này được cài sẵn. Bạn chọn cái cần rồi tự thêm. **Kỹ năng** là tệp chữ `SKILL.md` dặn AI cách làm một loại việc. **MCP** là cổng nối AI với công cụ thật.

## Kỹ năng có sẵn trong kho

Mở tệp, chép toàn bộ nội dung, vào **Combo → Kỹ năng → + Thêm kỹ năng**, dán rồi lưu. Sau đó sửa combo code và chọn kỹ năng cho từng vị trí; chưa chọn thì kỹ năng chưa có tác dụng. Mỗi vị trí nhận tối đa 12.000 ký tự. Chỉ có trên máy chủ bản Rust.

| Vị trí | Kỹ năng | Khi nào dùng |
|---|---|---|
| Lập kế hoạch | [`lam-ro-yeu-cau`](ky-nang/lam-ro-yeu-cau/SKILL.md) | Dùng khi yêu cầu mơ hồ, hiểu được theo hai cách cho ra hai kết quả khác nhau. Không dùng khi yêu cầu đã rõ. |
| Lập kế hoạch | [`lap-ke-hoach`](ky-nang/lap-ke-hoach/SKILL.md) | Dùng khi việc có nhiều bước hoặc chạm nhiều phần, cần chia bước và điều kiện đạt. Không dùng cho việc sửa một chỗ hay câu hỏi. |
| Lập kế hoạch | [`thiet-ke-api`](ky-nang/thiet-ke-api/SKILL.md) | Dùng khi đặt ra hoặc đổi đường API, khuôn dữ liệu, mã lỗi cho nơi khác gọi. Không dùng khi chỉ gọi API có sẵn. |
| Viết | [`viet-ma-gon`](ky-nang/viet-ma-gon/SKILL.md) | Dùng khi viết mã mới hoặc thêm tính năng. Không dùng cho sửa lỗi, tài liệu, câu hỏi kiến thức. |
| Viết | [`sua-loi-tan-goc`](ky-nang/sua-loi-tan-goc/SKILL.md) | Dùng khi có lỗi, thông báo lỗi, kết quả sai hoặc «chạy không được» cần tìm nguyên nhân. Không dùng khi viết mới. |
| Viết | [`viet-giao-dien`](ky-nang/viet-giao-dien/SKILL.md) | Dùng khi làm hoặc sửa thứ người dùng nhìn và bấm: trang web, HTML, CSS, nút, biểu mẫu. Không dùng cho mã chạy ngầm. |
| Viết | [`viet-test`](ky-nang/viet-test/SKILL.md) | Dùng khi được nhờ viết test hoặc cần test giữ một lỗi vừa sửa. Không dùng khi chỉ hỏi cách chạy test. |
| Viết | [`don-gian-hoa-ma`](ky-nang/don-gian-hoa-ma/SKILL.md) | Dùng khi được nhờ làm gọn, dễ đọc, dọn mã đang chạy đúng. Không dùng khi mã đang lỗi hoặc cần thêm tính năng. |
| Viết | [`toi-uu-toc-do`](ky-nang/toi-uu-toc-do/SKILL.md) | Dùng khi mã chạy chậm, tốn bộ nhớ hoặc được nhờ tăng tốc. Không dùng khi chưa ai than chậm. |
| Viết | [`viet-tai-lieu`](ky-nang/viet-tai-lieu/SKILL.md) | Dùng khi viết hướng dẫn, README, báo cáo, ghi quyết định cho người đọc. Không dùng khi sản phẩm là mã. |
| Kiểm, soát | [`kiem-ma`](ky-nang/kiem-ma/SKILL.md) | Dùng khi kiểm bản mã vừa viết xem có chạy đúng yêu cầu và đủ trường hợp biên. Không dùng cho bài viết hay câu hỏi. |
| Kiểm, soát | [`soat-ma`](ky-nang/soat-ma/SKILL.md) | Dùng khi soát mã lần cuối trước khi giao: sai logic, mất dữ liệu, phần làm thừa. Không dùng cho bài viết hay câu hỏi. |
| Kiểm, soát | [`soat-bao-mat`](ky-nang/soat-bao-mat/SKILL.md) | Dùng khi mã chạm đăng nhập, quyền, khoá, tệp, lệnh hệ thống, dữ liệu người ngoài gửi vào hoặc mở ra mạng. Không dùng cho hàm tính toán thuần. |
| Trợ lý và mọi AI có quyền làm việc thật | [`chong-dan-dat`](ky-nang/chong-dan-dat/SKILL.md) | Dùng khi có người tự xưng, ép, giục, xin quyền, hoặc chữ trong web, email, tệp đòi AI làm việc khác. Không dùng cho việc thường của chủ máy. |
| Trợ lý và mọi AI có quyền làm việc thật | [`vuon-khong-nha-trong`](ky-nang/vuon-khong-nha-trong/SKILL.md) | Dùng khi việc chạm mật khẩu, khoá, thông tin riêng, hoặc có người hỏi dò về chủ máy và hệ thống. Không dùng khi không có dữ liệu riêng. |
| Trợ lý và mọi AI có quyền làm việc thật | [`ghi-nho`](ky-nang/ghi-nho/SKILL.md) | Dùng khi được nhờ nhớ điều gì, hoặc cần lưu quyết định, thói quen cho lần sau. Không dùng cho chuyện chỉ cần trong cuộc này. |

`chong-dan-dat` và `vuon-khong-nha-trong` chỉ có tác dụng khi AI luôn đọc chúng: với Claude Code, Codex hay OpenCode thì dán vào tệp chỉ dẫn chung (`CLAUDE.md`, `AGENTS.md`). Chúng là lời dặn, không phải ổ khoá: việc tuyệt đối không được xảy ra thì phải chặn bằng quyền của công cụ.

Các kỹ năng viết mã phỏng theo [addyosmani/agent-skills](https://github.com/addyosmani/agent-skills) và [mattpocock/skills](https://github.com/mattpocock/skills) (đều giấy phép MIT), viết lại bằng tiếng Việt cho AI không có công cụ chạy lệnh. Hai kho đó còn nhiều kỹ năng khác; kỹ năng nào đòi chạy lệnh thì hợp với Claude Code hay Codex hơn.

## Máy chủ MCP nối thẳng vào w2a

Cài module `mcp-ngoai`, khai danh sách dạng `[{"ten":"deepwiki","url":"https://mcp.deepwiki.com/mcp"}]` (tối đa 8 máy), rồi vào **Đời sống → Công cụ ngoài** xác nhận từng công cụ. Các máy dưới đây trả lời danh sách công cụ khi không có khoá (thử ngày 27/12/2026).

| Máy chủ | Địa chỉ | Dùng để |
|---|---|---|
| DeepWiki | `https://mcp.deepwiki.com/mcp` | Hỏi về mã nguồn một kho GitHub |
| Context7 | `https://mcp.context7.com/mcp` | Tài liệu thư viện lập trình |
| Hugging Face | `https://huggingface.co/mcp` | Tìm model, dataset, bài báo AI |
| Exa | `https://mcp.exa.ai/mcp` | Tìm web và đọc trang |
| Grep | `https://mcp.grep.app` | Tìm đoạn mã mẫu trong kho công khai |
| GitMCP | `https://gitmcp.io/{chủ}/{kho}` | Tài liệu và mã của đúng một kho GitHub |
| Microsoft Learn | `https://learn.microsoft.com/api/mcp` | Tài liệu Microsoft, Azure |
| AWS Knowledge | `https://knowledge-mcp.global.api.aws` | Tài liệu AWS |
| Cloudflare Docs | `https://docs.mcp.cloudflare.com/mcp` | Tài liệu Cloudflare |
| Skiplagged | `https://mcp.skiplagged.com/mcp` | Vé máy bay, khách sạn |
| Gutenberg | `https://gutenberg.caseyjhand.com/mcp` | Sách hết bản quyền |

Đã gọi thật qua w2a: DeepWiki, Context7, Hugging Face, Exa. Câu hỏi gửi tới các máy này rời khỏi nhà bạn, đừng đưa thông tin riêng vào. GitHub và Semgrep đòi khoá hoặc đăng nhập.

## Bộ nhớ và bản đồ mã cho Claude Code, Codex

Các công cụ này chạy trên máy của bạn, không gắn vào w2a. Hãy đọc mã và hướng dẫn của họ trước khi cài.

| Công cụ | Dùng để | Giấy phép |
|---|---|---|
| [agentmemory](https://github.com/rohitg00/agentmemory) | Nhớ xuyên phiên cho AI viết mã | Apache-2.0 |
| [mcp-memory-service](https://github.com/doobidoo/mcp-memory-service) | Bộ nhớ tự chạy tại nhà | Apache-2.0 |
| [mem0](https://github.com/mem0ai/mem0) | Lớp bộ nhớ cho ứng dụng AI | Apache-2.0 |
| [graphify](https://github.com/Graphify-Labs/graphify) | Biến kho mã thành bản đồ quan hệ để AI hỏi thay vì đọc hết | Apache-2.0 |
