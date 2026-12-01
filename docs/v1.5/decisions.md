# v1.5 — Đề xuất cho các quyết định triển khai còn mở

**Trạng thái: đã chốt ngày 22/09/2026 — người dùng chấp nhận toàn bộ đề xuất.**

| # | Đã chọn |
|---|---|
| D1 | Chốt qua CLI có TTY, hoặc (sửa đổi 30/09/2026) qua tin nhắn người dùng gõ cho Claude Code, do hook `UserPromptSubmit` ghi — không bao giờ do model ghi |
| D2 | Leaf task là Markdown + frontmatter nhỏ |
| D3 | Bắt buộc git + một worktree cho mỗi run ngay từ bản đầu |
| D4 | CLI trước, MCP sau |
| D5 | Leaf task chạy qua `Flow::Contract` trên pipeline v1 |
| D6 | Baseline cố định trong config (`knowledge.baseline`, mặc định `main`); mỗi manifest ghi lại baseline và commit tại lúc bàn giao |

D6 không có phương án được đánh dấu là đề xuất; lựa chọn trên giữ một nguồn cấu
hình duy nhất và vẫn truy vết được baseline của từng lần bàn giao.

Tài liệu trả lời sáu điểm ở [§14 của workflow](./workflow.md#14-các-quyết-định-triển-khai-còn-mở).
Mỗi mục gồm bối cảnh, phương án, đề xuất, hệ quả và **điểm cần người dùng chọn**.
Đề xuất dựa trên runtime đã có sau Mốc 0: ghi atomic (`state::write_atomic`), task
lock, evidence gắn candidate (`src/evidence/`), trace từng lần chạy agent
(`src/trace/`), job nền với cancel/reconcile (`src/job/`), process có giới hạn
(`src/process.rs`). Mục tiêu đã thống nhất: team nhỏ, chất lượng tối đa, phụ thuộc
người tối thiểu; Claude Code là client chính.

Tóm tắt:

| # | Quyết định | Đề xuất |
|---|---|---|
| D1 | Metadata, revision, quyết định có thẩm quyền | Markdown là nội dung; runtime giữ snapshot + hash + nhật ký quyết định append-only; chỉ con người qua TTY mới chốt được |
| D2 | Nhập thay đổi Markdown, khớp bản review với contract | Chốt theo hash của bản đã review; thực thi đọc snapshot đã chốt, không đọc file đang sửa |
| D3 | Khôi phục run, evidence, cách ly | Một git worktree cho mỗi run; nhật ký sự kiện là nguồn sự thật; run bị ngắt → `failed(interrupted)`, chạy lại là run mới |
| D4 | CLI/MCP tối thiểu, review qua editor/chat | Cả hai: sửa trong editor, trao đổi qua chat; MCP không có lệnh chốt |
| D5 | Tái sử dụng v1, tương thích | Dùng lại toàn bộ hạ tầng; module `intake/` và `run/` mới; lệnh v1 giữ nguyên |
| D6 | Semantic drift, hiệu lực knowledge | Drift cơ học qua reference pin + git ancestry (sửa đổi 12/10/2026: theo từng mục mà file dựa vào); drift ngữ nghĩa là đề xuất của agent, người dùng review |

---

## D1 — Metadata/schema, lưu revision và ghi quyết định có thẩm quyền

**Bối cảnh.** §2 yêu cầu: agent không được tự tạo xác nhận của người dùng; một dòng
`approved: true` do agent viết không có giá trị. §6.1 cần trạng thái tài liệu
(`draft → in_review → accepted → superseded`) tách khỏi trạng thái công việc.
Hiện tại v1 có MCP tool `approve` mà chính agent gọi được — đúng với v1, sai với v1.5.

**Phương án lưu trữ.**

| Phương án | Ưu | Nhược |
|---|---|---|
| A. Trạng thái trong frontmatter của file | Đơn giản | Agent sửa được → vi phạm §2; lẫn nội dung với trạng thái |
| B. File Markdown + record của runtime (snapshot, hash, nhật ký JSONL) | Nội dung dễ đọc; trạng thái chỉ runtime ghi; cùng kiểu với `verify-history.jsonl`, `trace.jsonl` đã có | Hai nơi cần đồng bộ; cần lệnh để xem |
| C. SQLite | Truy vấn mạnh, transaction | Thêm dependency, khó review bằng mắt/git, lệch khỏi phong cách file hiện tại |
| D. Git commit làm revision | Có sẵn diff/lịch sử | Buộc commit mỗi lần review; trộn lịch sử sản phẩm với lịch sử intake |

**Đề xuất: B.**

```text
.zforge/intakes/FEATURE-001/
├── 01-outcome.md …                 # nội dung, ai cũng sửa được (bản nháp)
└── .records/                        # chỉ runtime ghi
    ├── revisions/01-outcome/3.md    # snapshot đúng byte đã review
    └── decisions.jsonl              # append-only
```

Một dòng quyết định:

```json
{"at":"2026-10-01T09:12:00Z","file":"01-outcome.md","revision":3,
 "sha256":"…","decision":"accepted","by":"user","channel":"cli-tty","note":""}
```

- Hash: SHA-256 trên nội dung đã chuẩn hóa xuống dòng LF.
- Trạng thái tài liệu được **suy ra** từ nhật ký + hash của file hiện tại, không lưu
  riêng: nhật ký nói "rev 3 accepted", file hiện tại có hash khác → có bản nháp mới.
- Frontmatter chỉ chứa định danh cần cho máy (ID, parent, requirement IDs,
  depends_on), là một phần nội dung được hash và review. **Không có trường trạng
  thái hay phê duyệt nào trong file.**
- ID (`REQ-001`, `AC-01`, `TASK-002`) do agent đề xuất trong file; runtime kiểm tra
  duy nhất và không tái dùng ID của revision cũ.

**Thẩm quyền.** Chỉ `zforge intake accept` chạy với **stdin là TTY** và người dùng
gõ xác nhận (hiện hash rút gọn) mới ghi được `accepted`. Agent chạy trong
`claude -p` hay qua Bash tool không có TTY nên không làm được. Thêm vào
`.claude/settings.json` một luật `deny` cho `Bash(zforge intake accept*)` làm lớp
thứ hai. MCP không có tool chốt (xem D4).

> **Đã chọn: CLI có TTY.** Câu hỏi ban đầu (D1): chốt chỉ qua CLI có TTY (đề xuất) — hay chấp nhận thêm kênh
> chat nếu người dùng gõ lại mã xác nhận hiện trên màn hình? Kênh thứ hai tiện hơn
> nhưng agent có thể đọc và gõ lại mã, nên không chứng minh được con người đã chốt.

### Sửa đổi 30/09/2026 — kênh thứ hai: tin nhắn người dùng gõ, hook ghi

**Vì sao.** Chốt từng file bằng lệnh ở terminal quá nặng khi cả intake được làm
trong chat: 9 task là 9 lệnh accept, cộng readiness, cộng handover, và mỗi lần
một stage đổi thì các file stale lại phải chốt từng cái.

**Kênh mới.** Claude Code chạy hook `UserPromptSubmit` (`zforge hook prompt`,
`zforge init` đăng ký trong `.claude/settings.json`) trên **nguyên văn** mỗi tin
nhắn người dùng gửi, trước khi model thấy nó. Model không tạo được sự kiện này.
Khi tin nhắn là `/accept [INTAKE|knowledge] [all|file…]`, `/revise [INTAKE] <file>: <ghi chú>`
hoặc `/handover [INTAKE]`, zforge tự ghi quyết định với `channel: claude-prompt`,
`by` (login) và `session` (phiên Claude Code), rồi báo lại cho người dùng
(`systemMessage`: file, revision, hash rút gọn) và cho model (`additionalContext`).
Tin nhắn khác đi qua nguyên vẹn.

**Giữ nguyên.** Chỉ revision đang review, đúng hash, mới được chốt (file sửa sau
review bị từ chối và báo ra); handover kiểm tra lại readiness dưới lock. Model vẫn
bị `deny` `Bash(zforge intake accept*)`, `Bash(zforge handover*)`… và thêm
`Bash(zforge hook*)`. MCP vẫn không có tool chốt. TTY vẫn là kênh cho người dùng CLI.

**Giới hạn — như TTY.** Đây là rào chắn để agent không chốt do nhầm hay "nhiệt
tình", không phải chống code chạy dưới quyền của chính người dùng: một tiến trình
cùng user vẫn có thể giả input của hook, cũng như có thể tự cấp pty cho CLI.

### Sửa đổi 24/10/2026 — handover chốt luôn file đang review; task do run sở hữu

**Vì sao.** Ở `promotion-engine`, 13/14 change request chỉ xin thêm
`tests_may_change` (test `go-sqlmock` ghim SQL, `NewService` đổi tham số). Mỗi cái
là ba lần chốt — CR, task, handover mới — nên intake `PHC-15700` có 9 handover,
TASK-001 và TASK-003 được chốt 4–6 lần. Người dùng chỉ muốn chốt outcome,
behavior, solution và breakdown.

**Handover chốt luôn.** `/handover` và `zforge handover <ID>` khi còn file đang
review: hiện từng file (revision, hash), một lần xác nhận, rồi dưới một lock chốt
đúng các revision đã hiện (theo thứ tự phụ thuộc), kiểm readiness và ghi
manifest. Hàng review đổi sau khi hiện → không ghi gì. Một file bị từ chối hoặc
readiness hỏng → không handover; các file đã chốt vẫn giữ, như `/accept all`.
Vẫn chỉ hai kênh của D1.

**Run sở hữu 04 và task (mặc định từ 29/10/2026).** Người dùng chỉ chốt 01, 02,
03; `tasks: user` trong frontmatter của 01-outcome giữ 04 và task cho người
dùng như cũ (người dùng chốt 01 nên chính họ chọn chế độ). Mặc định:
- 04-breakdown và task không review, không chốt (`intake accept` từ chối), không
  stale; readiness lint nội dung hiện tại, handover ghim nguyên văn (snapshot +
  quyết định `pinned`, không phải `accepted`);
- run được sửa test được bảo vệ khi thay đổi làm kỳ vọng cũ lỗi thời, nhưng mất
  file, đổi tên file, hay mất tên test/case (`guard::Guard::weakened`) vẫn là
  thất bại; mỗi thay đổi như vậy bắt buộc qua reviewer (dù `review` tắt), đối
  chiếu với các stage đã chốt; `verified.tests_changed` ghi lại;
- agent theo stage khi task viết khác, ghi vào phần `Task changes` của summary;
  change request chỉ khi thứ stage ghim (REQ, dòng behavior, `D-n`, "Must not
  change", scope) hoặc thứ ngoài repo phải đổi.

**Chốt là chạy (`execution.after_accept`, mặc định `run`).** Lần chốt làm
intake sẵn sàng — readiness đạt, chưa handover đúng như thế — thì zforge
handover luôn qua cùng kênh của người dùng rồi chạy run ở nền; `/handover` thủ
công cũng tự chạy run. Model không phải gọi `run_start`, chỉ theo dõi.
`handover` chỉ handover, `none` như cũ. Còn file chưa chốt thì không nói gì;
chốt hết mà readiness hỏng thì báo từng mục.

**Cái giá.** Model được tự điều chỉnh contract cấp task mà không ai duyệt trước;
kiểm "mất test" là heuristic theo tên (Go, Rust, Python, JS/TS/Dart), còn lại dựa
vào reviewer. `tasks: user` thì như cũ.

---

## D2 — Nhập thay đổi Markdown và bảo đảm bản review khớp contract thực thi

**Bối cảnh.** §10: file được sửa trực tiếp khi intake; trước khi chốt, runtime phải
nhận đúng nội dung được review. §8: run dùng hợp đồng cũ không được đọc file mới như
thể nó là hợp đồng từ đầu.

**Đề xuất.**

1. **Sửa tự do** — agent và người dùng sửa file trong editor. Không có lệnh "import".
2. **Gửi review** — `zforge intake review <F> <file>`: chụp snapshot, tính hash, in
   diff so với revision đã chốt gần nhất, ghi `in_review` kèm hash vào nhật ký.
3. **Chốt** — `accept` chỉ thành công khi hash hiện tại **bằng** hash lúc gửi review.
   File bị sửa sau khi review → từ chối: "đã thay đổi từ lúc review, review lại".
   Chặn trường hợp agent sửa lén giữa lúc người dùng đọc và lúc chốt.
4. **Thực thi đọc snapshot** — manifest bàn giao (§6.3) ghi `(file, revision,
   sha256)`; prompt của run lấy nội dung từ `.records/revisions/…`, không từ file
   đang sửa. Bản nháp mới không ảnh hưởng run đang chạy.
5. **Kiểm tra cấu trúc** — một linter cho quy ước Markdown: section bắt buộc của
   leaf task (§5.6), cú pháp ID, reference tới ID tồn tại trong revision đã chốt.
   Linter chạy trong `review` và `readiness`; không thay thế review nội dung.

**Định dạng leaf task.** Markdown với các section cố định (như ví dụ §11) + frontmatter
nhỏ cho `id`, `parent`, `requirements`, `depends_on`. Không dùng YAML contract riêng
vì người dùng phải review đúng thứ agent thực thi, và thứ đó nên là văn bản đọc được.

**Diff.** Dùng `git diff --no-index` khi có git (đã là điều kiện của D3), không thêm
crate diff.

> **Đã chọn: Markdown + frontmatter.** Câu hỏi ban đầu (D2): leaf task là Markdown + frontmatter nhỏ (đề xuất), hay YAML
> contract có Markdown sinh ra để đọc? YAML dễ kiểm bằng máy hơn nhưng tạo hai bản
> mà người dùng phải tin là khớp nhau.

---

## D3 — Khôi phục run, ghi evidence và ranh giới cách ly cho phiên bản đầu

**Bối cảnh.** §6.1 định nghĩa trạng thái công việc; `failed`/`cancelled` kết thúc run,
chạy lại là run mới có lịch sử. IMP-002 còn thiếu recovery khi nhiều artifact cập nhật
dở dang. Runtime hiện có sẵn: evidence gắn candidate, trace, job + cancel, lock.

**Cách ly — phương án.**

| Phương án | Ưu | Nhược |
|---|---|---|
| A. Chạy trên working tree hiện tại (như v1) | Không cần gì thêm | Agent sửa cùng chỗ người dùng làm việc; không bỏ được một run hỏng; task song song không thể |
| B. Một git worktree cho mỗi run, branch `zforge/<task>/<run>` | Bỏ run hỏng dễ; candidate là tree của worktree; tích hợp là merge có kiểm soát | Bắt buộc git; cần dọn worktree |
| C. Container | Cách ly mạnh nhất | Nặng, phụ thuộc Docker, MCP/hook phải chạy trong container |

**Đề xuất: B**, git là điều kiện readiness (thiếu git → không bàn giao được). C để sau.

**Record của run.**

```text
.zforge/runs/RUN-007/
├── run.yaml        # task, manifest sha256, worktree, budget — ghi một lần lúc tạo
├── events.jsonl    # append-only: attempt, verify(candidate), trace ref, trạng thái
├── progress.md     # view sinh từ events, không có thẩm quyền
└── result.md       # view sinh từ events, không có thẩm quyền
```

- **Nguồn sự thật là `events.jsonl`.** Trạng thái run = phát lại sự kiện. Mỗi bước
  nhiều file (verify.md, lịch sử, state) kết thúc bằng một dòng sự kiện; dòng đó là
  điểm commit. Crash trước dòng đó → bước coi như chưa xảy ra và làm lại; view được
  sinh lại. Đây là cách đóng khoảng trống "transaction nhiều file" của IMP-002 mà
  không cần database.
- **Evidence** dùng lại `evidence::fingerprint` trên worktree của run; sự kiện
  `verified` chỉ hợp lệ khi candidate trùng tree tại thời điểm bàn giao.
- **Ngắt giữa chừng.** Khi đọc trạng thái, run `running` mà worker đã chết → ghi
  `failed` với lý do `interrupted` (cùng cơ chế `reconcile_dead_worker` đã có).
  Worktree được giữ. `zforge run retry <RUN>` tạo run mới pin cùng manifest; có thể
  lấy worktree cũ làm điểm xuất phát nhưng phải ghi rõ điều đó vào `run.yaml`.
- **Budget.** Mỗi spawn có `--max-budget-usd`; runtime cộng `cost_usd` từ trace và
  dừng run (`blocked: budget`) khi chạm giới hạn của manifest. Không tự nâng budget.

> **Đã chọn: git + worktree từ bản đầu.** Câu hỏi ban đầu (D3): bắt buộc git + worktree từ bản đầu (đề xuất), hay cho phép
> chạy trên working tree hiện tại ở MVP và thêm worktree sau? Bản không có worktree
> nhanh hơn để có Mốc B nhưng không bỏ được run hỏng và không chạy song song được ở
> Mốc C.

---

## D4 — CLI/MCP tối thiểu; review/chốt qua editor hay chat

**Bối cảnh.** Người dùng làm việc trong Claude Code (chat) và editor. Agent intake cần
tool để đọc/ghi; người dùng cần cách chốt mà agent không giả mạo được (D1).

**Đề xuất: cả hai, chia vai.** Nội dung được sửa trong editor. Trao đổi, giải thích và
điều chỉnh diễn ra trong chat với agent intake. **Chốt luôn ở terminal** (D1).

CLI tối thiểu cho Mốc A–B:

| Lệnh | Việc |
|---|---|
| `zforge intake new <F> [--from <task\|jira>]` | Tạo thư mục intake, file stage rỗng theo template |
| `zforge intake status <F> [--json]` | Stage, trạng thái tài liệu, câu hỏi còn mở, readiness tóm tắt |
| `zforge intake review <F> <file>` | Snapshot + diff, ghi `in_review` |
| `zforge intake accept <F> <file>` | Chỉ TTY: ghi `accepted` cho đúng hash đã review |
| `zforge intake revise <F> <file> --note …` | Ghi `needs_revision` kèm lý do |
| `zforge readiness <F> [--scope <phase>]` | Kiểm tra §6.2, ghi `readiness.md` |
| `zforge handover <F> [--scope …]` | Chỉ TTY: tạo manifest từ các revision đã chốt |
| `zforge run <TASK>` · `run status` · `run cancel` · `run retry` | Thực thi theo manifest (dùng lại job) |
| `zforge change new <F>` · `change accept <CHANGE>` | Change request §8; `accept` chỉ TTY |

MCP cho agent: `intake_status`, `intake_diff`, `readiness`, `run_status`,
`request_review` (đưa file vào hàng chờ review và báo người dùng), `change_new`.
**Không có** `accept`, `handover`, `change_accept` trên MCP. Tool `approve` của v1 giữ
nguyên cho flow v1, không dùng được cho intake.

> **Đã chọn: CLI trước.** Câu hỏi ban đầu (D4): thứ tự làm — CLI trước, MCP sau (đề xuất, vì chốt vốn ở CLI),
> hay làm song song để agent intake dùng được ngay trong chat?

---

## D5 — Mức tái sử dụng code v1 và quy tắc tương thích

**Bối cảnh.** Mốc 0 đã gia cố hạ tầng v1 và có regression test. FSM của v1
(`Imported → … → Reviewed`) mô tả một pipeline khác với intake của v1.5.

**Đề xuất.**

- **Dùng lại nguyên vẹn:** `process`, `state::write_atomic`, cơ chế task lock,
  `evidence`, `trace`, `orchestrator` (spawn, fallback, model routing, named agent,
  headless), `job` (worker, cancel, reconcile), `registry`, `cost`, `doctor`,
  `init` + native skills.
- **Viết mới:** `src/intake/` (record, hash, linter, readiness, manifest) và
  `src/run/` (worktree, events, budget), cùng lệnh CLI/MCP ở D4.
- **Không dùng lại FSM v1 cho tài liệu intake.** Với leaf task, thêm một `Flow`
  mới `Contract` (code → verify) để tận dụng `ship` và vòng verifier: hợp đồng đã
  chốt thay cho spec/testspec/plan làm context của prompt code.
- **Tương thích:** mọi lệnh v1 và `.zforge/tasks/` giữ nguyên hành vi; artifact v1.5
  nằm trong `.zforge/intakes/`, `.zforge/runs/`, `.zforge/knowledge/`. Không migrate
  task v1. Khi intake được phát hành, tăng package lên `0.2.0`.
- ADR của v2 không tự áp dụng (theo README v1.5); chỉ lấy lại ý tưởng khi có lý do
  ghi trong tài liệu này.

> **Đã chọn: `Flow::Contract`.** Câu hỏi ban đầu (D5): leaf task chạy qua `Flow::Contract` trên pipeline v1 (đề xuất,
> tái dùng nhiều nhất), hay một vòng thực thi riêng trong `run/` gọi thẳng
> orchestrator? Vòng riêng gọn hơn về khái niệm nhưng phải làm lại phần đã có test.

---

## D6 — Phát hiện semantic drift, hiệu lực knowledge và cập nhật reference

**Bối cảnh.** §9: knowledge tách *quyết định* khỏi *triển khai*; không suy ra việc tích
hợp từ lời agent; tổng hợp làm đổi ý nghĩa phải qua review.

**Đề xuất: phân hai loại drift.**

1. **Drift cơ học — runtime phát hiện, không cần model.**
   - Mọi reference pin `(file, revision, sha256)`. Revision được tham chiếu đã bị
     `superseded` → reference cũ; `readiness` báo và chặn bàn giao phần phụ thuộc.
   - Trạng thái triển khai trong `knowledge/index.md` chỉ lấy từ record: `verified`
     từ sự kiện run có candidate; `integrated` khi
     `git merge-base --is-ancestor <commit> <baseline>` trả đúng. Không bao giờ từ
     câu trả lời của agent.
   - Code ở baseline đổi trên các file mà task đã verify → đánh dấu evidence của
     knowledge đó là "cần kiểm lại" (cùng cơ chế evidence hiện tại).
2. **Drift ngữ nghĩa — agent đề xuất, người dùng quyết.** Khi mở intake mới, agent
   đọc knowledge còn hiệu lực và liệt kê trong `01-outcome.md` các điểm yêu cầu mới
   mâu thuẫn hoặc mở rộng quyết định cũ. Danh sách này được review và chốt như mọi
   nội dung khác; không tự sửa knowledge.

**Index.** `knowledge/index.md` sinh ra từ record, mỗi mục là liên kết tới nội dung đã
chốt kèm hai cột trạng thái (quyết định / triển khai). Không sao chép hay diễn giải
lại nội dung (§9.2). Embedding hay tìm kiếm ngữ nghĩa để sau, khi có nhu cầu thật.

> **Đã chọn: baseline trong config, ghi vào manifest.** Câu hỏi ban đầu (D6): "integrated" so với nhánh nào — một baseline cố định trong
> config (ví dụ `main`), hay baseline ghi riêng trong từng manifest?

### Sửa đổi 12/10/2026 — drift cơ học theo từng mục, không theo cả file

**Vì sao.** Đổi một yêu cầu sau khi task đã xong buộc làm lại từ đầu: mọi
stage và task bên dưới thành stale (một intake: 42 lần review, 32 lần chốt),
khoá tái sử dụng băm cả 4 stage nên bàn giao lại chạy lại mọi task (một lần
~$4), và người dùng phải tạo intake "-A1" chép lại cả 4 stage.

**Quy tắc.** Một file chỉ stale khi một *mục* nó dựa vào đổi giữa revision
cấp trên còn hiệu lực lúc nó được chốt (lần chốt cuối trước nó trong
`decisions.jsonl`) và revision cấp trên được chốt mới nhất (`intake/items.rs`):

- Mục: `REQ-nnn` (kèm sub-item) ở 01; mỗi dòng bảng Situations ở 02 (khoá
  theo `#`, gắn REQ theo cột REQ) và "Business rules" là một mục; mỗi `D-n`
  ở "Binding decisions" của 03; mỗi dòng `TASK-nnn` ở 04.
- Stage sau dựa vào: mục có ID hoặc REQ mà nó nhắc tới, mục không gắn REQ
  nào, và danh sách REQ (thêm/bớt REQ → stage sau stale, task thì không).
- Task dựa vào: REQ trong `requirements` (và REQ nó nhắc), các dòng 02 của
  những REQ đó (hoặc không gắn REQ), các `D-n` nó trích, dòng 04 của chính
  nó, và nguyên văn file của các task trong `depends_on`.
- "Must not change", "Out of scope" (01) và "Existing behavior to preserve"
  (02) ràng buộc mọi thứ bên dưới: đổi là tất cả stale. Văn xuôi khác
  (Summary, Problem, Flow, Detail…) tự nó không làm gì stale.
- Stage không đọc được thành mục (không có bảng Situations, không có mục
  "Binding decisions", 01 không có REQ, 04 không có dòng task) → so cả file,
  như quy tắc cũ.

Readiness, `zforge status` và `intake review` nêu mục đã đổi ("tasks/TASK-003.md
rests on REQ-005 of 01-outcome.md, changed in revision 7").

**Tái sử dụng.** `contract_key` (phiên bản `v2: items`) = baseline + file task
+ file task phụ thuộc (bắc cầu) + nguyên văn các mục stage task đó dựa vào
(cùng định nghĩa, từ snapshot đã pin) + các mục ràng buộc phạm vi. Task không
tái sử dụng được nhưng đã có run verified ở một handover khác của cùng intake,
với output phụ thuộc không đổi, chạy tiếp từ output đó (merge baseline nếu đã
đổi; conflict → bắt đầu như thường), prompt có mục "Previous attempt" nêu
những gì đổi (`execution.continue_from_previous`, mặc định bật; `run.yaml`
`start.previous`).

**Sửa intake đã tích hợp.** Chưa merge → sửa tại chỗ rồi bàn giao lại; đã
tích hợp/merge vào baseline → `zforge intake amend <NEW> --from <ID>` (MCP
`intake_amend`): bản nháp chép từ các revision đã chốt, ghi `amends`. D1 không
đổi: chỉ người dùng chốt, kể cả bản chép không sửa.

---

## Thứ tự nếu các đề xuất được chấp nhận

1. `intake/` record + hash + `intake new|status|review|accept|revise` (D1, D2, D4).
2. Linter + `readiness` + `handover` → manifest (D2, D4).
3. `run/` với worktree + events + `Flow::Contract`; nghiệm thu bằng benchmark
   IMP-006 trên một leaf task (D3, D5) — đây là Mốc B.
4. `knowledge/index.md` + drift cơ học (D6); drift ngữ nghĩa trong prompt intake.

Tiến độ 23/09/2026: bước 1, 2, 3 xong (bước 3 là Mốc B, cộng Mốc C); bước 4 có
index, drift cơ học cho file (file chốt trước revision cấp trên **chặn** readiness
đến khi được xác nhận lại) và `integrated` theo git ancestry. Chưa có: đánh dấu
"cần kiểm lại" khi code ở baseline đổi trên file mà task đã verify. Benchmark
IMP-006 của bước 3 người dùng chọn bỏ, đánh giá sau từ log.

Mốc A có thể bắt đầu ngay sau khi D1, D2, D4 được chốt; D3, D5 cần trước Mốc B; D6
trước khi dùng knowledge cho intake thứ hai.
