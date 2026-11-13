# Backlog cải tiến

Tất cả mục dưới đây là **đề xuất, chưa làm**. E-001…E-005 trỏ tới
[bằng chứng](./evidence.md). Vị trí code là nơi bắt đầu điều tra, không bắt buộc
chỉnh mọi file được liệt kê. Đối chiếu implementation hiện hành trước khi sửa.

Giới hạn vòng lặp hiện có là `execution.max_iterations`, `execution.agent_timeout_secs`
và dừng sớm `stuck:` (`orchestrator::verifier_loop`). zforge **không giới hạn
cost** (`budget_usd` cũ được load rồi bỏ qua); mục nào nhắc "giới hạn" là các
cơ chế này, không phải budget.

Thứ tự đợt A: **V153-002 → V153-001 (lát 1) → V153-003**, mỗi mục một commit.

## Đã làm (đợt A, 05/11/2026)

Đã implement và qua `cargo test --locked --all-targets`, clippy, fmt; chỉ kiểm
bằng stub, chưa chạy với model thật hay trên repo nghiệp vụ.

- **V153-002:** `scope::observe` (chữ ký lỗi Go), `scope::is_package_failure`,
  `scope::judge` dùng chung cho task run và test command của integration;
  integration không gán `infra:` khi output có `--- FAIL:`.
- **V153-001 lát 1:** `output::changed`; diff rỗng luôn qua reviewer với khối
  `## Nothing changed` (`templates/review_contract.tmpl`); không approve →
  `verify_failed` `no change: …`. Prompt của coder nói rõ không sửa vặt để
  có diff.
- **V153-003:** `record::Evidence` trên event `verified` (task và integration);
  `run status` hiện từng dòng evidence, record cũ hiện `evidence: unknown`;
  JSON có `state.evidence`.
- **Reuse:** run verified trước khi có evidence chỉ được reuse khi output
  khác tree lúc start và không tolerated package `[… failed]` (`reuse::trusted`).
  Record cũ không bị sửa.

Giới hạn còn lại: chữ ký lỗi chỉ cho Go; ngôn ngữ khác vẫn so theo tên. Run
verified cũ vẫn là output dependency hợp lệ trong handover của chính nó; chỉ
reuse sang handover mới là bị lọc. MCP `status` và commitments chưa hiển thị
evidence (đọc được qua `run_status`).

## Đã làm (sau khi dùng thật, 12/11/2026)

Từ 57 run bằng 1.5.3 ở core-user-service (RUN-175…187) và promotion-engine
(RUN-193…236). Kiểm bằng stub và unit test; chưa chạy lại với model thật.

- **Reviewer không đòi xoá test được bảo vệ** (core-user-service RUN-179:
  reviewer yêu cầu xoá `TestRolloutWhitelistedPhones`, guard từ chối, run hết
  vòng lặp). Prompt review, `review-agent` và `review-patch` nói rõ guard từ
  chối pass mất test; code còn test dùng không phải dead code.
- **V153-006, phần feedback:** reviewer viết điểm đã đạt bằng câu thường, lỗi
  cần sửa dưới dòng `MUST CHANGE:`. `review::parse` chỉ lấy các dòng `- ` dưới
  dòng đó cho `VERDICT: CHANGES`; không có dòng đó thì như cũ. Phần review theo
  rủi ro chưa làm.
- **Check riêng của integration dùng known list đã pin** (RUN-177, RUN-183):
  một dòng chỉ gọi chương trình của `test_command` với tham số khác
  (`integrate::runs_the_test_program`) được phán theo known list, không so
  baseline. Dòng có `&&`, `;`, `|` hoặc lệnh khác vẫn fail như trước.

Giới hạn: hai mục đầu phụ thuộc reviewer làm theo prompt; chỉ parser là chắc.

## V153-002 — Tách lỗi test với phép kiểm không chạy được

**P1 · E-002, E-005.** Đây là **đảo ngược một quyết định có chủ đích**:
`run::scope::failures` coi package fail mà không có test fail (`<pkg> [build failed]`,
`<pkg> [setup failed]`) là một failure riêng, và unit test trong `src/run/scope.rs`
khẳng định `"example.com/d [build failed]"` được tolerated khi baseline cũng fail
(78e98d0, 7ef724b). Sửa phải thay test đó, không thêm ngoại lệ bên cạnh.

Gọi failure cấp package (dòng `FAIL\t<pkg> [... failed]` không có `--- FAIL:` đi
trước) là **package không kiểm được**. Quy tắc:

- Baseline compare **không bao giờ** tha package không kiểm được: fail ở baseline
  không chứng minh package đã được build hay test.
- Package thuộc tập `go_affected` của task run (khi tính được): chặn, kể cả khi
  nằm trong known-failure list.
- Các trường hợp còn lại — package ngoài tập affected, hoặc không tính được tập
  affected (scope rơi về chạy toàn bộ: đổi `go.mod`, `go list` lỗi, không có `./...`,
  `project.test_scope: full`, và mọi integration run):
  - package nằm trong known-failure list do người dùng ghi
    (`zforge onboard baseline --known`, chỉ từ terminal theo D1) → không chặn,
    ghi `not checked: <pkg>`, không ghi `tolerated`;
  - không nằm trong list → chặn, lý do nêu tên package và lệnh ghi nhận.
- Lý do: repo nguồn có 41 package `[setup failed]`; chặn tất cả sẽ khóa mọi
  integration và mọi task sửa `go.mod` (như bump central-proto ở CHANGE-RUN-158).
  Còn tha tự động thì một package mới hỏng do môi trường sẽ không ai biết. Người
  dùng ghi nhận mỗi package một lần.
- Lỗi test định danh (`--- FAIL: TestX` trong package `P`) giữ quy tắc hiện tại:
  tolerated chỉ khi cặp `(P, TestX)` fail ở baseline. Với Go, so thêm **chữ ký
  lỗi**: dòng đầu tiên sau `--- FAIL: TestX` có dạng `<file>_test.go:<n>: <msg>`,
  bỏ số dòng `<n>`. Chữ ký khác nhau thì không tolerated. Không có dòng như vậy ở
  một trong hai bên thì giữ quy tắc chỉ so cặp. Ngôn ngữ khác giữ như cũ.
- Integration (`integrate.rs`): output có ít nhất một dòng `--- FAIL:` thì không gán
  prefix `infra:` và không retry như lỗi hạ tầng, dù có match `INFRA_PATTERNS`.
  Timeout giữ nguyên là verdict của check.
- Không tự sửa môi trường, bỏ test hoặc cập nhật known failures để làm xanh run.

**Nghiệm thu:** `[setup failed]` của package trong tập affected, có cả ở baseline
và candidate → không verified, kể cả khi có trong known list; ở integration, package
có trong known list → verified kèm `not checked`, không có → không verified và nêu
tên package; task đổi `go.mod` áp dụng như integration;
build fail + test cũ fail → chặn; lỗi test cũ cùng chữ ký → tolerated; cùng test
khác chữ ký → chặn; assertion fail kèm `connection refused` ở integration → failed
không có `infra:`; lệnh custom không đếm được test giữ exit code, không bịa test count.

**Bắt đầu:** `src/run/scope.rs` (`failures`, `tolerated`, `go_affected`),
`src/run/known_failures.rs` (`evaluate`), `src/runner/mod.rs`, `execute.rs`,
`integrate.rs` (`infra_match`).

## V153-001 — Xác nhận output của task, không chỉ xác nhận phép kiểm

**P1 · E-001.** Mặc định runs quản task file (`lint::agent_owns_tasks`), nên mọi
khai báo output trong task file là do agent viết và **không dùng làm căn cứ** được.
Căn cứ đáng tin chỉ là 02/03 người dùng đã accept, và các phép kiểm zforge tự chạy.

**Lát 1 (đợt A):** trước `output::seal`, so tree của candidate với `start.commit`
của run (đã gồm output dependency/previous), bỏ qua `.zforge/`. Không có khác biệt
→ `verify_failed` với lý do `no change: …`, feedback lại cho agent trong
`max_iterations`. Empty commit không tạo khác biệt nên tự động bị chặn. Không đổi
reuse: run `reused` vẫn trỏ tới output đã verified trước.

**No-op hợp lệ** (việc đã có sẵn trước start), đã chốt: diff rỗng thì **luôn**
gọi review agent một lần, kể cả khi `execution.review` tắt hoặc task có
`review: false`. Reviewer nhận contract và trạng thái code tại start, trả
`VERDICT: APPROVE` thì run verified và ghi là no-op; mọi kết quả khác (changes,
không có verdict, call lỗi) là `verify_failed: no change: …` và feedback lại cho
coder. Agent coder không tự quyết được no-op. Cost của lượt review được tính như
review hiện có. Không dựng cơ chế khai báo output/AC riêng trong đợt A.

Giới hạn còn lại: gate diff rỗng không chặn được thay đổi vặt (thêm comment) để
lách gate; đó là việc của lát 2 / V153-006.

**Lát 2 (sau đợt A, cần bằng chứng):** diff không rỗng nhưng thiếu output 03-solution
yêu cầu (RUN-161: thiếu adapter/provider). Ứng viên là review theo rủi ro (V153-006),
không phải machine check mới.

**Nghiệm thu lát 1:** fixture kiểu RUN-160 (suite xanh, tree không đổi) không
verified và task phụ thuộc không dispatch; empty commit không vượt gate; task có
thay đổi được seal như cũ; diff rỗng với review tắt vẫn gọi reviewer, approve thì
verified và ghi rõ là no-op, không approve thì không verified; task chỉ mang output dependency, không thay đổi riêng → không verified.
Không sửa event lịch sử.

**Bắt đầu:** `src/run/execute.rs`, `output.rs`, `start.rs`, `review.rs`;
`templates/contract.tmpl`, `templates/review_contract.tmpl`.

## V153-003 — Báo cáo verification và giới hạn evidence

**P1 · E-002, E-005; làm sau V153-002 và V153-001 lát 1.** Thêm vào event
`verified`/`verify_failed` những gì cần để giải thích verdict, rồi cho `result.md`
và `run status` hiển thị. Không thêm state lưu riêng.

- Ghi command, scope (`affected`/`full`), lỗi tolerated, `not checked`, review
  performed/skipped và lý do.
- Integration ghi tolerance và `not checked` vào event, không chỉ `checks.log`.
- Record cũ thiếu trường mới hiển thị `unknown`, không mặc định clean. Không sửa
  event cũ, không âm thầm nâng run cũ lên chuẩn mới.
- Phạm vi đợt A: `view.rs` và `run status` (CLI + JSON). MCP, `status`, commitments
  chỉ sửa nếu chúng đang suy ra "clean" từ dữ liệu thiếu.

**Ví dụ giao diện, không phải schema bắt buộc:**

```text
Change: 7 files vs start
Tests: passed with 2 known failures, affected scope; not checked: 1 package
Review: skipped (execution.review off)
```

**Nghiệm thu:** phân biệt clean pass, pass có lỗi cũ, có `not checked`, review
skipped, no-op và record cũ. Replay event ra cùng kết quả; renderer không quyết
định pass/fail thay runtime.

**Bắt đầu:** `src/run/record.rs`, `view.rs`, `feature.rs`, `src/cli/run.rs`.

## V153-004 — Preflight đầu vào trong môi trường thực thi

**P2 · E-003.** Phát hiện input thiếu trước khi tốn lượt code.

- Kiểm tra trong worktree của run, không phải shell của developer: module resolve
  được (`go list -m all` hoặc tương đương theo ngôn ngữ), file tham chiếu đọc được.
- Reference ngoài repo bắt buộc phải được pin (snapshot + hash) vào handover thay
  vì trông chờ đường dẫn repo bên cạnh đọc được.
- Không tự mở sandbox hay network. Không chạy shell lấy từ prose trong readiness.

**Nghiệm thu:** proto ngoài sandbox và module không resolve được bị báo trước lần
gọi agent đầu tiên; reference đã pin đọc được khi repo nguồn đổi; check có timeout.

**Bắt đầu:** `src/intake/readiness.rs`, `handover.rs`, `src/run/contract.rs`,
`worktree.rs`, `agent_env.rs`.

## V153-005 — Trình bày lý do duyệt lại amendment

**P2 · E-003.** Duyệt lại file có cùng hash là **cơ chế có chủ đích** (D6): file
accepted trước khi một item nó dựa vào đổi thì stale và phải được xác nhận lại.
D6 đã so theo từng item từ 12/10/2026, và `readiness::stale_reasons` đã nêu item
nào đổi. Không bỏ việc xác nhận lại.

Phần cần sửa là trình bày: pack và hook của `/accept` khi gặp file stale cùng hash
phải hiện item nào đổi (từ `stale_reasons`), để người dùng biết mình đang xác
nhận điều gì thay vì thấy diff rỗng.

**Nghiệm thu:** CHANGE-RUN-153 cùng hash sau khi 03-solution đổi → pack nêu đúng
item đổi; item không liên quan đổi → file không stale (hành vi hiện tại, cần test giữ).

**Bắt đầu:** `src/intake/readiness.rs` (`stale_reasons`), `pack.rs`,
`src/hook/decide.rs`.

## V153-006 — Review theo rủi ro và feedback có cấu trúc

**P2 · E-004.** Tái dùng review agent hiện có. Đề xuất review khi diff chạm auth,
permission, migration, public API, dependency, test/CI. Policy cấu hình được,
lý do ghi vào event; không âm thầm review mọi task. Giữ `review: true/false`.

Feedback retry chỉ chứa các dòng `- ` finding chặn, không chứa điểm đã đạt. Cần
regression trước để biết lỗi ở prompt hay parser.

**Nghiệm thu:** fixture RUN-161 không đưa câu mô tả hành vi đúng vào feedback;
không có verdict không thành approval; override vẫn thắng policy.

**Bắt đầu:** `src/run/review.rs`, `execute.rs`, `src/config/mod.rs`,
`templates/review_contract.tmpl`, `templates/agents/review-agent.md`.

## V153-007 — Bảo vệ chất lượng phép kiểm

**P2 · E-002; chưa đo lợi ích.** Phát hiện đổi runner/CI khiến test bị bỏ qua.
`guard.rs` đã chặn sửa file mà test command nhắc tới; mở rộng sang các file cấu
hình chọn test (ví dụ Makefile target, CI workflow) chỉ khi có ca thật.

Không coi đếm assertion/test là chứng minh đầy đủ. Mutation testing ngoài phạm vi.

**Nghiệm thu:** đổi config để bỏ suite không vượt verification; thêm test hợp lệ
vẫn được.

**Bắt đầu:** `src/run/guard.rs`, `scope.rs`.

## V153-008 — Review pack ngắn cho tiny/fixup

**P2 · Đề xuất UX, chưa có số đo overhead.** **Đã có một phần:**
`templates::is_standard` nhận ra 02/03/04 của tiny/fixup còn ở text sinh sẵn, và
`intake pack` hiện mỗi file như vậy thành một dòng.

Còn thiếu: 01-outcome và TASK-001 vẫn hiện đầy đủ, nên pack của tiny chưa gọn
thành một trang. Đề xuất gộp Summary của 01, AC và Constraints của TASK-001 thành
một khối đầu pack. Không đổi file, snapshot hay quyền accept/handover.

**Nghiệm thu:** pack của tiny chuẩn vừa một màn hình, vẫn tra được snapshot; không
lược tradeoff như cache delay của REF-LB-HIDE.

**Bắt đầu:** `src/intake/pack.rs`, `templates.rs`.

## V153-009 — Tài liệu khớp implementation

**P2; phần liên quan P1 đi cùng đợt đầu.** Sửa nhận định v1.5 chưa dùng thật,
mô tả ownership task, auto-run, protected tests, baseline tolerance, review và
concurrency theo code thực tế. Ghi ngày/phạm vi cho thông tin lịch sử.

**Nghiệm thu:** README, docs và template không mâu thuẫn về gate đã sửa; không gọi
v2 là tính năng hiện có; tách rõ đã implement với đề xuất.

**Bắt đầu:** `README.md`, `docs/v1.5/`, `templates/`, `src/config/mod.rs`.

## Theo dõi, ngoài backlog v1.5.3

Chưa có bằng chứng là blocker; chỉ đưa lại vào backlog khi có ca cụ thể.

- **Evaluation trên việc thật** (trước là V153-010): thống kê run/retry/intervention
  không gọi số run verified là số task hoàn thành. `run compare` đã có phần lớn dữ liệu.
- **Traceability sau squash/cherry-pick/rebase** (trước là V153-011): commitments
  hiện để squash ở `integration_verified`, không báo sai `integrated`. Chỉ cần làm
  nếu người dùng cần trạng thái `integrated` cho flow squash.
