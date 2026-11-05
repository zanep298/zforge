# Bằng chứng và giới hạn đánh giá

## Phạm vi

Đọc ngày 05/11/2026, chỉ đọc file và Git; không chạy lại test hoặc model,
không sửa repo nghiệp vụ. Repo nguồn: `~/working/vsf/core-be/core-user-service`.
Mọi đường dẫn `.zforge/...` dưới đây thuộc repo nguồn đó, không thuộc repo zforge.

Mốc refresh gần nhất quan sát được là **29/10/2026 17:20:56 +07:00**:
mtime của `.zforge/.shipped.json` và `CLAUDE.md` khớp archive
`.zforge/archive/20261029-102056/`; shipped version là `1.5.2`.
Đây là mốc suy từ artifact, không phải một init event có timestamp do runtime ghi.
mtime config ngày 03/11 không đủ để kết luận đã re-init lần nữa.

Tập khảo sát gồm run có `created_at` sau `2026-10-29T10:20:56Z`:
`RUN-151` đến `RUN-174`. Run mới nhất trong tập được tạo ngày 03/11.

## Số liệu quan sát

| Intake | Task khác nhau | Run | Kết quả ghi trong hồ sơ |
|---|---:|---:|---|
| PHC-16826 | 1 | 2 | Task và integration verified |
| REFILL-ENDED-GUARD | 1 | 9 | Task cuối verified; integration cuối failed |
| REFILL-SEGMENT-STATUS | 2 | 6 | Hai task cuối và integration verified |
| PHC-15703-A3 | 1 | 2 | Task và integration verified |
| REFILL-RULE-DETAIL | 2 | 3 | Hai task và integration verified |
| REF-LB-HIDE | 1 | 2 | Task và integration verified |

- 6 intake, 8 task khác nhau; không đếm retry hoặc handover mới thành task mới.
- 24 run: 16 task run, 8 integration run; 18 verified, 4 failed, 2 blocked.
- 29 invocation có trace: 21 code và 8 review; model quan sát được là
  `claude-sonnet-5-5` và `claude-opus-5-5`.
- Tổng trường `cost_usd` của các event code/review khoảng **$17.06**.
  Đây là chi phí do log báo, không phải hóa đơn hay tổng chi phí intake/chat.
- PHC-16826, PHC-15703-A3, hai task REFILL-RULE-DETAIL và REF-LB-HIDE đều
  verified sau một lượt code; thời gian task run khoảng 4,3–8,9 phút.
  Không bao gồm thời gian chuẩn bị, chờ duyệt, merge hoặc sửa ngoài run.

`verified` trong bảng là nhãn lịch sử, không phải đánh giá độc lập rằng mọi
requirement đã đúng. Không suy năng suất hoặc tỷ lệ lỗi sản phẩm từ tỷ lệ run pass.

## E-001 — Output rỗng vẫn verified

- `.zforge/runs/RUN-160/run.yaml`: TASK-001, REFILL-SEGMENT-STATUS/HANDOVER-002,
  baseline `ad866594076544a62bfb33b7583e26e624097901`.
- `RUN-160/result.md` và `events.jsonl`: verified, output đúng commit baseline.
- `RUN-161/run.yaml`: TASK-002 nhận commit đó từ TASK-001.
- `RUN-161/events.jsonl`: reviewer báo thiếu adapter gRPC, Noop và fx provider;
  port được inject optional nên nil, kiểm tra nghiệp vụ không hoạt động.
- Sau sửa task và handover mới, RUN-165 có output
  `6d1778d2c6924f664a67f73074130861c6d54629`, thêm 7 file/thay đổi với 267 dòng thêm.
  Task hiện tại đã có AC-07 yêu cầu diff không rỗng; không áp ngược AC này cho revision cũ.

Kết luận: fingerprint và test pass/tolerance chưa đủ chứng minh đã tạo output
của task. Reviewer ở task sau đã bắt thiếu sót. Không kết luận dependency scheduler
truyền sai commit; nó đã truyền đúng commit được task trước xác nhận.

## E-002 — Setup failure được tolerated như lỗi test cũ

Hành vi này đúng như code thiết kế: `run::scope::failures` coi package fail
không có test fail là một failure riêng, và unit test trong `src/run/scope.rs`
khẳng định `[build failed]` được tolerated khi baseline cũng fail. Binary dùng
cho tập khảo sát đã gồm commit 7ef724b (29/10 13:56), trước mốc refresh 17:20.

- RUN-154, RUN-156 và RUN-160: event verified chứa 41 mục `[setup failed]`
  trong `tolerated`.
- RUN-155/checks.log và RUN-157/checks.log: `go test ./...` exit 1, được chấp
  nhận vì lỗi cũng xuất hiện trên baseline. Integration vẫn ghi verified.
- RUN-155/result.md hiển thị verification passed; chi tiết tolerance nằm ở log.

Lỗi resolve module và setup xuất hiện trong hồ sơ. Việc lỗi tồn tại trước thay
đổi không chứng minh package bị lỗi đã được build hoặc test. Cần phân loại phép
kiểm không chạy được trước khi áp dụng baseline tolerance.

## E-003 — Amendment vì đầu vào thực thi không sẵn sàng

- `intakes/REFILL-ENDED-GUARD/changes/CHANGE-RUN-153.md`: sandbox từ chối đọc
  proto ở repo promotion-engine; agent dừng thay vì đoán field/message.
- Decision log: solution được bổ sung proto, sau đó đổi RPC và nguồn client
  sang central-proto v1.0.56. Intake có 5 handover.
- `intakes/REFILL-SEGMENT-STATUS/changes/CHANGE-RUN-158.md`: v1.0.55 không
  resolve được trong môi trường run; proposal cập nhật v1.0.56 đã có local cache.
- CHANGE-RUN-153 có ba revision cùng content hash
  `996024eae36bc24ed1c54be5187f1faf80c10523d235181d1e57d9a2fa2435c4`.
  Các note nêu xác nhận lại sau thay đổi solution/breakdown.

Không phải mọi amendment đều thừa: đổi RPC và dependency là thay đổi hợp đồng
thật. Phần cần giảm là phát hiện input thiếu sau dispatch và duyệt lại nội dung
không đổi mà không chỉ ra quyết định mới cần người dùng chốt.

## E-004 — Review hữu ích nhưng feedback chưa gọn

- RUN-154/events.jsonl: reviewer từ chối vì annotation/Swagger chưa đồng bộ;
  lần code tiếp theo được review lại và accepted.
- RUN-161/events.jsonl: ba lượt review từ chối; findings có cả điểm đã đạt và
  lỗi cần sửa. Feedback cuối liệt kê nhiều câu mô tả hành vi đúng như lỗi test.
- RUN-166: reviewer xác nhận wiring và Swagger ở handover đã sửa.

Đây là bằng chứng review tìm được thiếu sót ngoài test. Việc feedback có cả
nhận xét tích cực là quan sát từ log; cần regression trước khi kết luận nguyên
nhân nằm ở prompt, parser hay cả hai.

## E-005 — Trạng thái và mức đảm bảo chưa được tách rõ

- RUN-159 và RUN-162 dừng vì cùng 5 test fail qua hai attempt.
- HANDOVER-005 cập nhật known failures; RUN-163 sau đó verified với 5 lỗi tolerated.
- RUN-164 integration failed với lý do `infra:` do match `connection refused`;
  log cũng chứa test assertion thất bại. Chưa đủ căn cứ gán toàn bộ failure cho hạ tầng.
- Git có các commit/merge nghiệp vụ tương ứng các intake, nhưng nhiều output
  commit gốc không là ancestor của develop hiện tại. History có các bản commit
  lại nội dung tương tự; không dùng ancestry đơn lẻ để kết luận chưa triển khai.

## Giới hạn

Không có bộ đo thời gian developer chủ động, đầy đủ hội thoại hay kiểm tra lỗi
sau triển khai. Không biết mọi sửa tay diễn ra ngoài run. Dữ liệu chứng minh
flow được dùng thật và có các ca lỗi cụ thể; chưa chứng minh giảm chi phí/thời
gian bao nhiêu so với dùng agent trực tiếp. Tài liệu v1.5 ghi chưa dùng model
thật đã lỗi thời so với tập hồ sơ này; lịch sử nghiệm thu chính thức là việc riêng.
