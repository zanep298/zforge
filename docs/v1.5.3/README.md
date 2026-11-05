# zForge v1.5.3 — Độ tin cậy của verification và giảm công can thiệp

**Trạng thái (05/11/2026): đợt A đã implement trên nhánh `feat/agent-owned-tasks`,
chưa phát hành; các mục khác vẫn là đề xuất.** Chi tiết ở mục "Đã làm" của
[improvements.md](./improvements.md). Tổng hợp
ngày 05/11/2026 từ code zforge 1.5.2 và hồ sơ sử dụng thật ở core-user-service.
Tên thư mục là phạm vi kế hoạch; không tự thay package version hay cam kết phát hành.

Mục tiêu đầu tiên là ngăn một task thiếu output hoặc chưa chạy được phép kiểm
vẫn trở thành nguồn đầu vào đáng tin cho task tiếp theo. Sau đó giảm các lần
developer phải sửa môi trường, duyệt lại nội dung cũ và điều khiển agent.

## Đọc và triển khai

1. [Bằng chứng sử dụng thật](./evidence.md): dữ liệu, ca lỗi và giới hạn kết luận.
2. [Backlog cải tiến](./improvements.md): ID, phạm vi, vị trí code và tiêu chí nghiệm thu.
3. [Hướng dẫn giao Claude phát triển](./implementation-plan.md): thứ tự, regression và điều kiện dừng.

## Danh mục

| ID | Ưu tiên | Kết quả |
|---|---|---|
| V153-002 | P1 | Setup/build failure trong scope không được baseline tolerance bỏ qua |
| V153-001 | P1 | Không xác nhận task không thay đổi gì so với start (lát 1) |
| V153-003 | P1 | Báo phạm vi và giới hạn của verification |
| V153-004 | P2 | Preflight module và reference trong worktree trước lần gọi agent đầu |
| V153-005 | P2 | Khi duyệt lại file stale cùng hash, hiện item nào đã đổi |
| V153-006 | P2 | Review theo rủi ro, feedback chỉ chứa finding chặn |
| V153-007 | P2 | Chặn đổi cấu hình khiến test bị bỏ qua |
| V153-008 | P2 | Pack tiny/fixup gọn thành một trang |
| V153-009 | P2 | Đồng bộ tài liệu với flow đang chạy |

P1 chặn kết luận thành công sai. P2 giảm công vận hành. Bảng xếp theo thứ tự làm.
Evaluation trên việc thật và traceability sau squash (trước là V153-010/011) đã
chuyển sang mục "Theo dõi" trong improvements.md vì chưa có bằng chứng là blocker.

## Các hành vi phải giữ

- Quyết định của người dùng vẫn đi qua channel hiện có; agent không tự accept.
- Mặc định agent quản lý breakdown/task; `tasks: user` vẫn được hỗ trợ.
- Giữ auto handover/run sau accept theo `execution.after_accept`.
- Giữ worktree riêng, hợp đồng đã pin, dependency output và evidence theo candidate.
- Giữ `max_iterations`, `agent_timeout_secs`, dừng sớm `stuck:`, cancel, retry,
  reuse và chạy song song hiện có. zforge không giới hạn cost; không thêm lại.
- Không tự merge, push, deploy hay truy cập production.
- Không sửa nhật ký lịch sử để làm các run cũ trông như đã qua gate mới.
- Reader vẫn đọc được record cũ; thiếu evidence mới phải hiển thị là chưa có dữ liệu.

## Ngoài phạm vi

Không rewrite runtime theo v2; không thêm database, UI riêng, routing model
thích nghi hoặc tăng concurrency. Không triển khai mọi đề xuất chỉ vì có trong
danh mục. Không dùng repo nghiệp vụ làm nơi thử thay đổi nếu chưa được giao quyền.

## Điều kiện hoàn thành đợt đầu

Đợt đầu gồm V153-002, V153-001 lát 1, V153-003 theo thứ tự đó, mỗi mục một
commit, kèm phần tài liệu tương ứng của V153-009. Có regression cho setup/build
failure trong và ngoài scope, lỗi cũ hợp lệ, diff rỗng, no-op qua review,
integration, record cũ và dependency propagation.
Không gọi kết quả là đã kiểm chứng đầy đủ nếu còn phép kiểm bắt buộc chưa chạy.

Các mục còn lại được triển khai theo lát cắt sau khi đợt đầu có bằng chứng đạt.
