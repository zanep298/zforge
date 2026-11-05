# Hướng dẫn giao Claude phát triển

## Prompt khởi đầu

```text
Đọc CLAUDE.md và docs/v1.5.3/README.md, evidence.md, improvements.md,
implementation-plan.md. Đây là backlog đề xuất, không phải mọi mục đều đã chốt.

Làm đợt A theo thứ tự, mỗi bước một commit: V153-002, rồi V153-001 lát 1,
rồi V153-003. Cập nhật tài liệu liên quan (V153-009) trong cùng commit.
Đối chiếu code hiện hành; sửa ở lớp hẹp nhất chịu trách nhiệm cho từng gate.
Semantics no-op và package không kiểm được đã chốt trong improvements.md.

Viết regression tái hiện E-001 và E-002 trước khi sửa. Stub phải mô phỏng
output `go test`, event và Git thực tế; không chỉ test helper phản chiếu code.
Không dùng repo nghiệp vụ và không gọi model thật.

Không mở rộng sang P2. Báo thay đổi, bằng chứng đạt, giới hạn và các mục chưa
làm. Không đánh dấu hoàn thành chỉ vì cargo test xanh.
```

## Đợt A — Sửa trust boundary của verification

1. **V153-002.** Thay unit test đang khẳng định `[build failed]` được tolerated.
   Phân loại package không kiểm được trong `scope::failures`, áp dụng ở cả
   `scope::tolerated`, `known_failures::evaluate` và `integrate.rs`. Thêm chữ ký
   lỗi Go và quy tắc `--- FAIL:` thắng `infra:`.
2. **V153-001 lát 1.** Gate diff rỗng so với `start.commit` trước `output::seal`.
   Diff rỗng luôn gọi reviewer một lần, kể cả khi review tắt; approve thì no-op.
3. **V153-003.** Ghi các trường evidence mới vào event; `view.rs` và `run status`
   hiển thị; record cũ hiện `unknown`.

Ba bước dùng chung một phân loại failure; không viết ba policy pass/fail khác nhau.

## Đợt B — Giảm lỗi vận hành và feedback thừa

V153-004 và V153-005 theo ca proto/module thiếu. Sau đó V153-006 và phần hẹp
V153-007. Mỗi rule phải có ca kiểm từ evidence.

## Đợt C — Trải nghiệm

V153-008 và phần tài liệu V153-009 còn lại. Các mục "Theo dõi" trong
improvements.md chỉ vào backlog khi có ca cụ thể.

## Ma trận regression tối thiểu của đợt A

| Kịch bản | Kết quả bắt buộc |
|---|---|
| `[setup failed]` package trong tập affected, có ở baseline và candidate | Không verified |
| Package `[build failed]` trong tập affected nằm trong known list | Không verified |
| Integration: `[setup failed]` package có trong known list | Verified, ghi `not checked: <pkg>`, không ghi tolerated |
| Integration: `[setup failed]` package không có trong known list, có cả ở baseline | Không verified, nêu tên package và lệnh ghi nhận |
| Task đổi `go.mod` (scope toàn bộ), package hỏng có trong known list | Verified, ghi `not checked: <pkg>` |
| Task đổi `go.mod`, package hỏng không có trong known list | Không verified |
| Test cũ fail cùng `(pkg, test)` và cùng chữ ký lỗi | Tolerated, không báo clean pass |
| Cùng `(pkg, test)`, chữ ký lỗi khác | Không tolerated |
| Một lỗi cũ và một lỗi mới | Chặn lỗi mới |
| Timeout | Không pass nhờ baseline hay known list |
| Custom check không đếm test, exit 0 | Pass command; không bịa test count |
| Integration: `--- FAIL:` kèm `connection refused` | Failed, không prefix `infra:`, không retry infra |
| Task cần thay đổi nhưng tree không đổi; suite xanh | Không verified, task phụ thuộc không dispatch |
| Agent tạo empty commit | Không verified |
| Task chỉ mang output dependency, không thay đổi riêng | Không verified |
| Diff rỗng, review tắt, reviewer approve | Reviewer vẫn được gọi; verified, ghi là no-op |
| Diff rỗng, reviewer trả CHANGES hoặc không có verdict | Không verified, feedback `no change` cho coder |
| Reuse một run verified trước gate mới | Vẫn reuse; không chạy lại output hợp lệ |
| Record cũ thiếu trường evidence mới | Đọc được, hiện `unknown`, không sửa event cũ |

## Verification khi phát triển

Mở rộng test hiện có: unit test trong `src/run/scope.rs`, `known_failures.rs`,
`integrate.rs`, `output.rs`; `tests/run_test.rs`, `tests/feature_run_test.rs`,
`tests/known_failures_test.rs`. Bổ sung test JSON của `run status` khi đổi output.

```bash
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --all --check
```

Chạy test hẹp trong lúc sửa, rồi gate đầy đủ trước bàn giao. Stub chứng minh
runtime/gate, không chứng minh model thật sẽ hoàn thành feature.

## Tương thích và rollback

- Trường evidence mới có `#[serde(default)]`; không đổi ý nghĩa field cũ.
- Không thêm state lưu riêng; `events.jsonl` vẫn là nguồn sự thật.
- Run verified cũ là lịch sử; không sửa terminal event, không tự chạy lại task cũ.
- Nếu binary cũ không đọc được record mới, nêu giới hạn downgrade trước khi phát hành.
- Không thêm flag tắt gate chỉ để fixture cũ pass.

## Bàn giao mỗi lát cắt

Ghi ID đã làm, hành vi trước/sau, regression đã chạy, thay đổi record/API và
giới hạn còn lại. Đợt A hoàn thành khi không tái hiện được false verification
E-001/E-002 và `run status` phân biệt được các mức evidence trong ma trận.
