# Skill: intake

## Purpose

Prepare a v1.5 intake with the user, top-down, so that every leaf task is a
contract an agent can implement without further product or design
decisions — and so the user understands and owns every important decision.
You prepare, explain and send files for review. **The user decides.**

## When to Use

- The user asks for a feature, change or fix that should go through intake
  (`.zforge/intakes/<ID>/`), or asks you to "clarify", "break down" or
  "prepare a handover"
- `zforge intake status <ID>` shows files in draft or needing revision

## Choose the profile first

Before writing anything, pick the profile — it decides which files you
write (the stages are described under "Stages and files"):

| Profile | When | Start with |
|---------|------|------------|
| tiny | one task, one module, no new interface | `zforge intake new <ID> --tiny` (MCP `tiny: true`) |
| small | up to two tasks, one module, no new interface | `zforge intake new <ID> --small` (MCP `small: true`) |
| full | everything else | `zforge intake new <ID>` |
| fixup | a few fixes to an integrated intake | `zforge intake amend <NEW> --from <ID> --fixup` |

Tiny: write 01-outcome and `tasks/TASK-001.md` only. 02/03/04 are standard
text pointing at the task — its acceptance criteria are the behavior, its
Constraints the binding decisions — so put both there; leave the standard
text alone and the pack shows it as one line. A second task does not fit:
change `profile:` to `small` and write 02/03/04 of their own.
Small: 02-behavior is one table and 03-solution only its binding decisions,
with no summary. In every profile all five kinds of file still exist; 01–03
are reviewed and accepted, and every file is pinned by the handover.

## Required Inputs

- The user's request, in their words
- The project's accepted knowledge, read through its index — never whole
  files (`domain.md` alone can run to hundreds of KB). Read
  `docs/knowledge/INDEX.md` (one line per accepted item, by file and
  module) before drafting any stage, then fetch only the items for the
  modules or IDs the change touches: `zforge knowledge get DOM-004
  RULE-001`, `--module <section|path>`, `--grep <text>` (MCP
  `knowledge_get`). Rules are few and apply everywhere — fetch those that
  apply. The index opens with the project's **directions** (`DIR-nnn`):
  where the user wants the code to go. They bind every intake, and win
  over the conventions, the rules and the existing code. A project that has not onboarded has no index; proceed without it.
- Reference docs (`knowledge.extra`, listed under "Reference docs" in
  `INDEX.md`), when the change crosses services: start from their README,
  search with `zforge knowledge get --grep <text> --extra`, read only the
  sections that apply. They are background, not accepted knowledge — don't
  cite them as `DOM-`/`RULE-` items.
- `docs/knowledge/commitments.md` — accepted requirements and decisions still in force
- The code and tests the change touches (read them; CodeGraph when available)

## Stages and files

Each stage builds on the one before it. Section titles are English; intakes written with the earlier Vietnamese titles
(Câu hỏi còn mở, Kiểm chứng tích hợp, …) are still read — keep one language
per intake.

1. `01-outcome.md` — problem, users, desired result, scope, what must not
   change, out of scope, signs of success. Each mandatory requirement is a
   list item starting with a stable ID, one sentence of at most 25 words;
   its conditions go in sub-items: `- REQ-001: …`. A requirement that
   replaces one another intake accepted ends with `(supersedes
   <INTAKE>/REQ-nnn[, …])` — lint checks the target exists, and the
   commitments then mark it superseded; never say it only in prose.
2. `02-behavior.md` — normal, edge, error and recovery situations as a
   table, one row each: `# | Kind | When | Then | REQ`. An example below
   the table only where a row alone would be ambiguous.
3. `03-solution.md` — the flow as a diagram, **Reuse** (`New | Similar
   existing | Decision`: for each thing the change adds, the existing code
   of the same kind and whether the new thing calls it, extends it, joins
   it into one shared piece, or stays separate and why), **Skeleton**
   (each production file added or changed with its one responsibility, the
   public signatures, and the core flow as numbered comment steps — no
   bodies; it binds like a decision, and is what the user reads to decide
   where logic lives before any code exists), then **Binding
   decisions** as a table (`D-1 | Decision | Why | Rejected alternative`),
   kept apart from **Implementation suggestions**. Components, interfaces,
   assumptions and evidence go under `## Detail`.
4. `04-breakdown.md` — a table of tasks (`Task | Serves | Depends on |
   Output`, one line of output each), split by slice of behavior rather
   than by layer (a repository task, a service task and a handler task
   force each to guess the others' shape); what several tasks share is one
   earlier task they `depends_on`. Then **Integration verification**: how
   the whole is verified. Put the exact commands in the section's first
   fenced code block, one per line (`#` lines are comments) — zforge runs
   them, in order, on a tree holding every task's output. Without a block
   it runs `project.integration_command` from `.zforge/config.yaml`, else
   the project's test command, which may not check what the tasks do
   together. Leave the block out when the project's integration command
   already covers the feature; do not copy it into every breakdown. Do not draw the dependency graph: `zforge intake graph
   <ID>` generates it from the tasks.
5. `tasks/TASK-xxx.md` (`zforge intake task <ID> TASK-xxx`) — the contract:
   frontmatter `requirements` / `depends_on`, and the sections Goal, Input,
   Output, Constraints, Autonomy, Acceptance and verification (`- AC-01: …`),
   Delivery, Amend the contract when.
   - `depends_on`: a task starts from its dependencies' verified code, so
     list what it builds on, not only what must come first.
   - Input names the existing code the task calls or extends, by path, and
     Output includes the existing files it has to change to reuse them — a
     task that may only add files can only copy.
   - Existing tests: a run may update a protected test whose expectation
     its change makes obsolete (none removed; one left with fewer
     assertions is reviewed), so a task never needs to list them.
     `tests_may_change` (frontmatter) is no longer needed, and "Amend the
     contract when" never lists a test that has to change.
   - The runs own 04-breakdown and the task files: the user accepts
     01-outcome, 02-behavior and 03-solution only, `review --all` skips
     the breakdown and tasks, and the handover pins each as it is. A run
     follows the stages where its task does not fit them and may add
     tasks the outcome needs: once its run is verified, zforge numbers,
     pins and runs them in the same handover (at most
     `execution.max_added_tasks`, default 10). Keep the
     breakdown and tasks lint-clean and in line with the stages, and edit
     them freely between handovers. `tasks: user` in 01-outcome's
     frontmatter keeps them with the user: reviewed and accepted like the
     stages.
   - `review: true|false` (optional frontmatter): overrides the project's
     `execution.review` for this task. Set `review: true` on risky tasks
     (security, money, data migration, a subtle invariant) so a second
     agent checks the passing work against the contract.
   - When the task builds on or departs from the accepted knowledge, name
     the items under Constraints: `Knowledge: DOM-004, RULE-001`. `zforge
     intake review` warns, naming the ID, on a citation that is not in the
     accepted knowledge — fix the ID or note the departure, don't ignore it.

## Workflow

By default the user reviews the whole intake once.

1. Read `INDEX.md`, the items it points you to, and the code before asking
   anything you could find out yourself. Every stage you draft cites the
   knowledge item IDs it relies on (`Keeps RULE-001: …`); where it departs
   from an accepted item, say so with the ID and why — never silently.
2. Ask every question that would change the files **before** drafting. What
   the user must still settle goes under **Open questions** as
   `- [ ] question — stage where it will be settled`; tick it `[x]` only
   when the answer is written into the file. Questions for people outside
   the team (product owner, design) that several intakes share go in one
   questions file instead — `zforge questions new <NAME>`, lines `- [ ]
   Q-1: …` — cited from each intake as `Q:<NAME>/Q-1`. People record the
   answers there (`- [x] Q-1: … => answer`); never write one yourself.
   Readiness refuses while a cited question is open; `zforge questions
   status` (MCP `questions_status`) shows what is still open.
3. Draft 01 → 04 and every task in one pass, each stage building on the one
   before it, following `zforge-intake-writing` (`intake-writing.md`
   beside this file in the skills store). Keep conclusions in the files,
   not only in chat.
   Before 03-solution, look at the whole before the part
   (`zforge-design-for-reuse`, `design-for-reuse.md` beside this file):
   for each table, endpoint, flow or component the change adds, find what
   the project already has of the same kind — the sibling cases (other
   types, channels, providers), the shared packages — and decide whether to
   call it, extend it or join it into one shared piece. Design what is new
   so the next case needs a value (a config field, a column, a flag), not
   new code. Record it under **Reuse**; where the accepted knowledge keeps
   the cases apart, say so with the item's ID and ask the user rather than
   choosing silently. A direction (`DIR-nnn`) settles it: design to the
   direction even where the existing code or a `CONV-`/`RULE-` item does it
   another way, cite the direction in the decision, and name the item it
   overrides. Never design against a direction — if the work cannot follow
   one, that is an open question for the user.
4. `zforge intake review <ID> --all` (MCP `intake_review`, `all: true`)
   sends every file that needs the user, in dependency order — nothing
   while any file has a structural error: fix them all and send again.
   Fix every readability warning too.
5. Present `zforge intake pack <ID>` (MCP `intake_pack`) in chat, in the
   user's language: the summaries, the diagrams rendered (for tasks, the
   graph from `zforge intake graph <ID>`), the changes, the points to
   decide. Do not paste whole files. Then stop and wait.
6. The user decides — `/accept all` once (recorded in dependency order, so
   nothing in it goes stale), `/accept <file>…` or `/revise <file>: <what
   to change>`; zforge's prompt hook records it and tells you. At a
   terminal: `zforge intake accept <ID> --all` or `zforge intake
   accept|revise <ID> <file>`. On a revision note: revise, `review --all
   --note "<what changed and why>"` again, show the new pack.
7. When all files are accepted, `zforge readiness <ID>`; fix what it lists
   by revising files (each goes through review again).
8. By default (`execution.after_accept: run`) the acceptance that leaves
   the intake ready hands it over and starts its run: the hook says so
   (`HANDOVER-nnn recorded`, `running in the background`). Start
   `zforge run wait <HANDOVER> --timeout 86400` as a background shell
   command so you are told when it ends, and report the result then
   without being asked; never start the run again. When it says `not handed over yet`,
   fix what readiness lists. With `after_accept: handover|none`, ask the
   user to type `/handover` (or `zforge handover <ID>`) and start the run
   with `run_start` when no `running` line came back.

The user may skip step 6: `/handover` while files are under review
accepts exactly those revisions (in dependency order) and hands over in
the same decision. So when the pack shows nothing left to settle, run
`readiness` on what is accepted and tell the user they can type
`/handover` directly; if it refuses after accepting, the acceptances stay
recorded and its message says what readiness lists.

**Always note why a file changed.** Every time you send a file again
(revision 2 and later), pass `--note "<what changed and why>"` (MCP
`note`) — above all when the user asked for the change in chat instead of
with `/revise`, since nothing else records it. One note covers a whole
`review --all`. The pack lists these notes, newest first, and zforge warns
when a revision goes out without one.

**Staged** instead — stop after a stage and wait for its acceptance — when
the user asks, or when 01-outcome has open questions whose answers would
change everything below it: stop after 01 and ask.

Revising a file after the ones below it were accepted leaves those that
rest on what changed out of date, and readiness refuses them; `review
--all` sends them again with it, so one `/accept all` settles the lot.
Changing an intake after a handover, or answering a change request: follow
`zforge-intake-change` (`intake-change.md` beside this file).

## Checklist

- [ ] Every mandatory requirement has an ID and at least one task
- [ ] Every task links to the requirements it serves and to nothing it invents
- [ ] Binding decisions and suggestions are marked apart in 03-solution
- [ ] 03-solution's Skeleton names every production file, its responsibility,
      the public signatures and the step order — or says there is none
- [ ] 03-solution's Reuse names, for each new thing, the existing code of the
      same kind and what was decided; no task copies what another already has
- [ ] Tasks are slices of behavior, not layers; shared work is one earlier task
- [ ] Every direction (`DIR-nnn`) that bears on the change is followed and cited
- [ ] Every acceptance criterion says how it is verified
- [ ] Integration verification is a section of its own, with its commands in a
      fenced code block (or none, when `project.integration_command` applies)
- [ ] Each stage opens with a Summary; no readability warning left unexplained
- [ ] Diagrams are mermaid, one question each; no hand-drawn dependency graph
- [ ] `brief.md` describes the files as they are now, in the user's language
- [ ] No open question left unchecked in a file offered for acceptance
- [ ] Sent with `review --all` and shown as one pack, unless the user asked for stages
- [ ] Conflicts with accepted knowledge are listed for the user, not resolved silently

## Never

- Run `zforge intake accept`, `zforge intake revise`, `zforge handover` or
  `zforge hook` — they are the user's decisions, recorded only from a
  terminal or from the user's own `/accept`, `/revise`, `/handover` message
- Take "ok", "looks good" or any other reply as a decision: only the
  hook's report that it recorded one counts
- Let the brief say something the files do not: fix the file, then the brief
- Write "approved", "accepted" or a status into a file: status is derived
  from the runtime's records
- Edit a file while the user is reviewing it — it can then no longer be accepted
- Treat silence, or the user opening a file, as agreement
- Change a contract to make a run pass, or mark a change request accepted
