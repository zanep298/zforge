//! The contract a run works from (MOC-B TASK-003; REQ-001, REQ-004, REQ-009).
//!
//! A run never reads the working intake files. It loads the handover
//! manifest, reads every snapshot the manifest pins from the intake's
//! `.records/revisions/`, and checks each against the pinned SHA-256; one
//! mismatch and nothing is run. The prompt is built from those snapshots
//! only, so editing a contract file while a run is going — or ever after —
//! does not change what that run was given.
//!
//! [`load_handover`] gives the same verified view of a whole handover, for
//! what spans its tasks: their dependency graph and the integration check
//! (MOC-C TASK-003).

use super::record::{Checks, ChecksFrom};
use crate::intake::handover::Manifest;
use crate::intake::{hash, items, lint, record, Intake, STAGES};
use crate::knowledge::{self, select, Knowledge};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

const TEMPLATE: &str = include_str!("../../templates/contract.tmpl");
const REVIEW_TEMPLATE: &str = include_str!("../../templates/review_contract.tmpl");
/// `{{no_change}}` of the review prompt when the work changed nothing since
/// the task started (V153-001): only a reviewer may say the task was
/// already met, never the agent that did nothing.
const NO_CHANGE: &str = "\n## Nothing changed\n\n\
The agent changed no file since the task started: `git diff {{start}}` is \
empty. Approve only if the code at that commit already meets every \
acceptance criterion and the output the contract and the accepted stages \
ask for exists there — name, for each criterion, the code and the test \
that show it. Otherwise answer `VERDICT: CHANGES` with what is missing.\n";

/// One pinned file, as accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractFile {
    pub file: String,
    pub revision: u32,
    pub sha256: String,
    pub text: String,
}

/// One pinned knowledge file (ONBOARD TASK-007), as a run's contract loads
/// it: the accepted revision's text, verified, plus its snapshot's absolute
/// path so a selection over the byte limit can still point at the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeFile {
    pub file: String,
    pub revision: u32,
    pub sha256: String,
    pub text: String,
    pub snapshot_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Contract {
    pub intake: String,
    pub manifest: Manifest,
    /// SHA-256 of the manifest file, recorded in the run's `run.yaml`.
    pub manifest_sha256: String,
    pub task: String,
    /// The task's dependencies, from its pinned snapshot, all in the
    /// handover.
    pub depends_on: Vec<String>,
    /// Protected test files the contract lets it change (`run::guard`).
    pub tests_may_change: Vec<String>,
    /// The task's own `review:`, overriding `execution.review`.
    pub review: Option<bool>,
    /// The `## Tests you may update` section (`guard::Guard::brief`),
    /// set once the worktree exists; empty until then.
    pub protected_tests: String,
    /// The `## Work no task covers` section (`added::brief`), set with
    /// [`Self::protected_tests`]; empty when the run may add no task.
    pub new_tasks: String,
    /// Every file the manifest pins, verified.
    pub files: Vec<ContractFile>,
    /// The handover's pinned knowledge (ONBOARD TASK-007), verified; empty
    /// when the handover pinned none (AC-05).
    pub knowledge: Vec<KnowledgeFile>,
    /// What changed since the earlier output this run continues from
    /// ([`previous_attempt`]); `None` for a run that starts afresh.
    pub previous_attempt: Option<String>,
    /// For the reviewer of a continued run: where the whole task's change
    /// starts (`start::review_scope`); `None` for a run that starts afresh.
    pub review_scope: Option<String>,
    /// `knowledge.extra` directories that exist, absolute: reference docs
    /// the code prompt names (not pinned, not part of the contract).
    pub reference_docs: Vec<std::path::PathBuf>,
}

/// The intake that holds `handover_id`. Handover ids are numbered per
/// intake, so an id found in more than one intake must be qualified.
pub fn find_handover(project_root: &Path, handover_id: &str) -> Result<Intake> {
    if let Some((intake, id)) = handover_id.split_once('/') {
        let i = Intake::open(project_root, intake)?;
        if !manifest_path(&i, id).is_file() {
            bail!("{id} not found in intake {intake}");
        }
        return Ok(i);
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(crate::intake::intakes_dir(project_root))
        .into_iter()
        .flatten()
        .flatten()
    {
        let id = entry.file_name().to_string_lossy().into_owned();
        if let Ok(i) = Intake::open(project_root, &id) {
            if manifest_path(&i, handover_id).is_file() {
                found.push(i);
            }
        }
    }
    match found.len() {
        0 => bail!("handover {handover_id} not found in any intake"),
        1 => Ok(found.remove(0)),
        _ => {
            let names: Vec<&str> = found.iter().map(|i| i.id.as_str()).collect();
            bail!(
                "{handover_id} exists in intakes {}; name it as <INTAKE>/{handover_id}",
                names.join(", ")
            )
        }
    }
}

fn manifest_path(intake: &Intake, id: &str) -> std::path::PathBuf {
    intake
        .records_dir()
        .join("handovers")
        .join(format!("{id}.json"))
}

/// A handover as its manifest pins it: every snapshot read and verified.
#[derive(Debug, Clone)]
pub struct Handover {
    pub intake: String,
    pub manifest: Manifest,
    /// SHA-256 of the manifest file, recorded in each run's `run.yaml`.
    pub manifest_sha256: String,
    pub files: Vec<ContractFile>,
    /// The handover's pinned knowledge (ONBOARD TASK-007), verified; empty
    /// on a handover that pinned none, including every manifest written
    /// before this field existed.
    pub knowledge: Vec<KnowledgeFile>,
    /// See [`Contract::reference_docs`].
    pub reference_docs: Vec<std::path::PathBuf>,
}

/// Load and verify the contract of `task` in handover `handover_id`
/// (`HANDOVER-001` or `<INTAKE>/HANDOVER-001`).
pub fn load(project_root: &Path, handover_id: &str, task: &str) -> Result<Contract> {
    let h = load_handover(project_root, handover_id)?;
    let id = &h.manifest.id;
    if !h.manifest.tasks.iter().any(|t| t == task) {
        bail!(
            "{task} is not in {id} (handed over: {})",
            h.manifest.tasks.join(", ")
        );
    }
    let meta = h.task_meta(task)?;
    let depends_on = meta.depends_on;
    // Readiness keeps dependencies inside the scope; the pinned snapshot is
    // checked again rather than trusting the manifest was made that way.
    if let Some(outside) = depends_on.iter().find(|d| !h.manifest.tasks.contains(d)) {
        bail!("{task} depends on {outside}, which is not in {id}");
    }
    Ok(Contract {
        intake: h.intake,
        manifest: h.manifest,
        manifest_sha256: h.manifest_sha256,
        task: task.to_string(),
        depends_on,
        tests_may_change: meta.tests_may_change,
        review: meta.review,
        protected_tests: String::new(),
        new_tasks: String::new(),
        files: h.files,
        knowledge: h.knowledge,
        previous_attempt: None,
        review_scope: None,
        reference_docs: h.reference_docs,
    })
}

/// The prompt section for a run continuing from `previous`, the verified
/// output of the same task in an earlier handover: what changed in the
/// task's contract since — the task file as a diff, and each stage item it
/// rests on that differs (`reuse::rests_on`).
pub fn previous_attempt(
    project_root: &Path,
    c: &Contract,
    previous: &super::record::Previous,
) -> Result<String> {
    let old = load_handover(project_root, &format!("{}/{}", c.intake, previous.handover))?;
    let file = format!("tasks/{}.md", c.task);
    let mut out = format!(
        "## Previous attempt\n\nThis worktree does not start from the baseline: it holds the verified \
         output of {run} — {task} in {handover} — built on the contract as it was then. The \
         contract has changed since. Adapt the work that is here to the contract below: keep \
         what still holds, change what the changes require, and do not start over. The \
         acceptance criteria are those below, not the old ones.\n\n",
        run = previous.run,
        task = c.task,
        handover = previous.handover,
    );
    let old_task = old.files.iter().find(|f| f.file == file);
    let new_task = c.task_file();
    match old_task {
        Some(o) if o.sha256 == new_task.sha256 => {
            out.push_str("The task file itself did not change.\n\n");
        }
        Some(o) => {
            let intake = Intake::open(project_root, &c.intake)?;
            let diff =
                crate::intake::review::diff_against(&intake, &file, o.revision, new_task.revision);
            out.push_str(&format!(
                "### {file}, revision {} → {}\n\n```diff\n{}\n```\n\n",
                o.revision,
                new_task.revision,
                diff.trim_end()
            ));
        }
        None => out.push_str(&format!("{} did not pin {file}.\n\n", previous.handover)),
    }
    let before = super::reuse::rests_on_files(&old.files, &old.manifest.id, &c.task)?;
    let now = super::reuse::rests_on_files(&c.files, &c.manifest.id, &c.task)?;
    let mut items = String::new();
    for ((stage, b), (_, n)) in before.iter().zip(&now) {
        for key in crate::intake::items::changed(b, n) {
            let show = |v: &std::collections::BTreeMap<String, String>| {
                v.get(&key)
                    .map(|t| {
                        t.lines()
                            .map(|l| format!("    {l}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_else(|| "    (absent)".into())
            };
            if key == crate::intake::items::WHOLE {
                items.push_str(&format!(
                    "- {stage} changed; it is not readable as items, so compare it whole with the stage below\n"
                ));
                continue;
            }
            items.push_str(&format!(
                "- {key} of {stage}\n  before:\n{}\n  now:\n{}\n",
                show(b),
                show(n)
            ));
        }
    }
    if items.is_empty() {
        out.push_str("No stage item this task rests on changed.\n\n");
    } else {
        out.push_str(&format!(
            "### Stage items this task rests on that changed\n\n{items}\n"
        ));
    }
    Ok(out)
}

/// Load handover `handover_id` and verify every snapshot it pins.
pub fn load_handover(project_root: &Path, handover_id: &str) -> Result<Handover> {
    let intake = find_handover(project_root, handover_id)?;
    let id = handover_id.rsplit('/').next().unwrap_or(handover_id);
    let path = manifest_path(&intake, id);
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let manifest: Manifest =
        serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;
    if manifest.id != id || manifest.intake != intake.id {
        bail!(
            "{} does not describe {id} of intake {}",
            path.display(),
            intake.id
        );
    }
    let mut files = Vec::with_capacity(manifest.files.len());
    for pin in &manifest.files {
        crate::intake::validate_file(&pin.file)
            .with_context(|| format!("{} pins an invalid file", path.display()))?;
        let text = record::read_snapshot(&intake, &pin.file, pin.revision).with_context(|| {
            format!(
                "contract snapshot {} rev {} of {id} is missing; nothing was run",
                pin.file, pin.revision
            )
        })?;
        if hash::sha256(&text) != pin.sha256 {
            bail!(
                "contract snapshot {} rev {} does not match {id}; nothing was run",
                pin.file,
                pin.revision
            );
        }
        files.push(ContractFile {
            file: pin.file.clone(),
            revision: pin.revision,
            sha256: pin.sha256.clone(),
            text,
        });
    }

    // The handover's pinned knowledge (ONBOARD TASK-007), verified the same
    // way `knowledge::read_pinned` already gives TASK-006's callers: a
    // tampered or missing snapshot stops the run, not just the code it pins.
    let config = crate::config::load_from(&project_root.join(".zforge").join("config.yaml"))
        .with_context(|| format!("load the project config to read {id}'s pinned knowledge"))?;
    let k = Knowledge::open(&config);
    let read = knowledge::read_pinned(&k, &manifest.knowledge)
        .with_context(|| format!("{id}'s pinned knowledge; nothing was run"))?;
    let knowledge: Vec<KnowledgeFile> = manifest
        .knowledge
        .iter()
        .zip(read)
        .map(|(pin, (file, text))| KnowledgeFile {
            snapshot_path: record::snapshot_path(&k, &file, pin.revision),
            file,
            revision: pin.revision,
            sha256: pin.sha256.clone(),
            text,
        })
        .collect();
    let reference_docs = config
        .knowledge_extra()
        .into_iter()
        .filter_map(|(_, p)| std::fs::canonicalize(p).ok())
        .collect();

    // Tasks the runs added since (`added`), verified like the pins.
    let mut manifest = manifest;
    for a in super::added::list(&intake, id)? {
        let file = format!("tasks/{}.md", a.task);
        let text = record::read_snapshot(&intake, &file, a.revision)
            .with_context(|| format!("{file}, added to {id} by {}", a.by_run))?;
        if hash::sha256(&text) != a.sha256 {
            bail!(
                "{file}, added to {id} by {}, does not match; nothing was run",
                a.by_run
            );
        }
        manifest.tasks.push(a.task.clone());
        files.push(ContractFile {
            file,
            revision: a.revision,
            sha256: a.sha256,
            text,
        });
    }

    Ok(Handover {
        intake: intake.id,
        manifest,
        manifest_sha256: hash::sha256(&raw),
        files,
        knowledge,
        reference_docs,
    })
}

impl Handover {
    fn file(&self, name: &str) -> Result<&ContractFile> {
        self.files
            .iter()
            .find(|f| f.file == name)
            .ok_or_else(|| anyhow::anyhow!("{} does not pin {name}", self.manifest.id))
    }

    /// `task`'s frontmatter, from its pinned snapshot.
    pub fn task_meta(&self, task: &str) -> Result<lint::TaskMeta> {
        let name = format!("tasks/{task}.md");
        lint::parse_task_meta(&self.file(&name)?.text).map_err(|e| anyhow::anyhow!("{name}: {e}"))
    }

    /// `task`'s dependencies, from its pinned snapshot.
    pub fn depends_on(&self, task: &str) -> Result<Vec<String>> {
        Ok(self.task_meta(task)?.depends_on)
    }

    /// Tasks no other handed-over task depends on, in manifest order. Their
    /// outputs hold every other task's (MOC-C 02-behavior, rule 3).
    pub fn leaves(&self) -> Result<Vec<String>> {
        let mut needed = std::collections::BTreeSet::new();
        for t in &self.manifest.tasks {
            needed.extend(self.depends_on(t)?);
        }
        Ok(self
            .manifest
            .tasks
            .iter()
            .filter(|t| !needed.contains(*t))
            .cloned()
            .collect())
    }

    /// The integration check: the first code block under "Integration
    /// verification" in the pinned breakdown, one command per non-empty,
    /// non-comment line; without one, `integration_command` (same lines),
    /// else `test_command`.
    pub fn checks(&self, integration_command: Option<&str>, test_command: &str) -> Result<Checks> {
        let breakdown = self.file(STAGES[3])?;
        let commands = integration_block(&breakdown.text);
        if !commands.is_empty() {
            return Ok(Checks {
                from: ChecksFrom::Breakdown,
                commands,
            });
        }
        let commands = command_lines(integration_command.unwrap_or_default().lines());
        if !commands.is_empty() {
            return Ok(Checks {
                from: ChecksFrom::IntegrationCommand,
                commands,
            });
        }
        let test_command = test_command.trim();
        if test_command.is_empty() {
            bail!(
                "no integration check: {} has no code block under \"{}\" and neither `project.integration_command` nor `project.test_command` is configured",
                STAGES[3],
                lint::INTEGRATION
            );
        }
        Ok(Checks {
            from: ChecksFrom::Config,
            commands: vec![test_command.to_string()],
        })
    }
}

/// Commands of the first fenced code block in the integration section.
/// HTML comments are dropped first: a block in one — the template's
/// example — is not a command.
fn integration_block(breakdown: &str) -> Vec<String> {
    let breakdown = lint::strip_comments(breakdown);
    let fence = |l: &str| l.trim_start().starts_with("```");
    let mut lines = breakdown
        .lines()
        .skip_while(|l| {
            !l.strip_prefix("## ")
                .is_some_and(|t| lint::INTEGRATION.matches(t))
        })
        .skip(1);
    // Outside a block, the next heading ends the section; inside one, a
    // line starting with `#` is a shell comment.
    loop {
        match lines.next() {
            None => return Vec::new(),
            Some(l) if fence(l) => break,
            Some(l) if l.starts_with("## ") || l.starts_with("# ") => return Vec::new(),
            Some(_) => {}
        }
    }
    command_lines(lines.take_while(|l| !fence(l)))
}

/// One command per non-empty line; `#` lines are comments.
fn command_lines<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    lines
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

impl Contract {
    /// Whether the runs own this intake's tasks: no `tasks: user` in the
    /// pinned 01-outcome (`lint::agent_owns_tasks`).
    pub fn agent_owns_task(&self) -> bool {
        self.files
            .iter()
            .find(|f| f.file == lint::OUTCOME)
            .is_some_and(|f| lint::agent_owns_tasks(&f.text))
    }

    /// The reviewer's section on ownership and tests: for a task the runs
    /// own, the stages are the contract; every protected test the pass
    /// changed is named, and those left with fewer assertions.
    fn ownership_block(&self, weakened: &super::guard::Weakened, changed: &[String]) -> String {
        let mut out = String::new();
        if self.agent_owns_task() {
            out.push_str(
                "\n## The runs own this task\n\nThe user settled 01-outcome, 02-behavior and \
                 03-solution; the breakdown and the task file below are the runs' own plan. \
                 Judge the work against the accepted stages: a departure from the task's text that the coder names in its summary \
                 is fine when every requirement, behavior row, binding decision, the skeleton and \"Must not \
                 change\" still holds.\n",
            );
        }
        if !changed.is_empty() {
            out.push_str("\n## Protected tests changed\n");
            out.push_str(
                "\nThese protected tests were changed. Read each change (`git diff <start> -- \
                 <file>`): updating an expectation the change makes obsolete is fine; a removed \
                 or loosened assertion, a skipped case, or an expectation that no longer checks \
                 what a requirement or behavior row says is a `VERDICT: CHANGES` finding.\n\n",
            );
            for c in changed {
                out.push_str(&format!("- `{c}`\n"));
            }
        }
        if !weakened.fewer_assertions.is_empty() {
            out.push_str("\nFewer assertions than before — look closely:\n\n");
            for f in &weakened.fewer_assertions {
                out.push_str(&format!("- {f}\n"));
            }
        }
        out
    }

    /// The binding decisions (`D-n`) the pinned 03-solution defines, with
    /// each one's row.
    fn decisions(&self) -> Vec<(String, String)> {
        let Some(solution) = self.files.iter().find(|f| f.file == lint::SOLUTION) else {
            return Vec::new();
        };
        let mut all: Vec<(String, String)> = items::parse(lint::SOLUTION, &solution.text)
            .map(|p| p.items.into_iter().map(|(id, i)| (id, i.text)).collect())
            .unwrap_or_default();
        let number = |id: &str| id[2..].parse::<u32>().unwrap_or(u32::MAX);
        all.sort_by_key(|(id, _)| number(id));
        all
    }

    /// The binding decisions this task's pinned text cites and the pinned
    /// solution defines: a review's approval must answer for each
    /// (`review::judge`).
    pub fn cited_decisions(&self) -> std::collections::BTreeSet<String> {
        let (_, body) = lint::split_frontmatter(&self.task_file().text);
        let cited = items::decision_refs(&lint::strip_comments(body));
        self.decisions()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| cited.contains(id))
            .collect()
    }

    /// The reviewer's `## Binding decisions to answer for` section; empty
    /// when the accepted solution binds nothing.
    fn decisions_block(&self) -> String {
        let all = self.decisions();
        if all.is_empty() {
            return String::new();
        }
        let cited = self.cited_decisions();
        let mut out = String::from(
            "\n## Binding decisions to answer for\n\nBefore the verdict, write a line \
             `DECISIONS:` and under it one line for each decision below, with where in the \
             changed code it holds or what breaks it:\n\n    - D-1: kept — path/file.go:17\n    \
             - D-2: not touched\n    - D-3: violated — path/file.go:84 does … before …\n\n\
             `kept`: the change follows it, at that `path:line`. `not touched`: the change does \
             not reach it. `violated`: the change goes against it — that alone is `VERDICT: \
             CHANGES`. An approval that leaves out a decision marked `(cited by the task)` does \
             not count.\n\n",
        );
        for (id, _) in &all {
            match cited.contains(id) {
                true => out.push_str(&format!("- {id} (cited by the task)\n")),
                false => out.push_str(&format!("- {id}\n")),
            }
        }
        out
    }

    pub fn task_file(&self) -> &ContractFile {
        let name = format!("tasks/{}.md", self.task);
        self.files
            .iter()
            .find(|f| f.file == name)
            .expect("load checks the task is pinned")
    }

    /// The requirement and task IDs this handover pins, to lint what an
    /// agent writes against the contract (a change request) — from the
    /// pinned 01-outcome and task files, never the working ones.
    pub fn known(&self) -> lint::Known {
        let outcome = self
            .files
            .iter()
            .find(|f| f.file == lint::OUTCOME)
            .map_or("", |f| f.text.as_str());
        lint::Known {
            requirements: lint::defined_requirements(outcome).into_iter().collect(),
            tasks: self
                .files
                .iter()
                .filter_map(|f| f.file.strip_prefix("tasks/")?.strip_suffix(".md"))
                .map(String::from)
                .collect(),
            ..lint::Known::default()
        }
    }

    /// The code prompt for this run. `feedback` is the verifier's report on
    /// the previous attempt, if any. `change_request_path` is where the agent
    /// writes a change request when the contract must change. `checklists`
    /// are the project's checklists for writing code and tests, by absolute
    /// path (`agent_env::checklists`); `test_command` is what verification
    /// runs. `knowledge` is this task's selection of the project's
    /// knowledge (`knowledge_selection`), given identically to the review
    /// prompt (AC-04).
    pub fn prompt(
        &self,
        feedback: Option<&str>,
        change_request_path: &str,
        checklists: &[std::path::PathBuf],
        test_command: &str,
        knowledge: &select::Selection,
    ) -> String {
        let feedback = match feedback {
            Some(text) if !text.trim().is_empty() => format!(
                "## Verifier feedback\n\nThe previous attempt did not pass verification. Fix the \
                 cause; do not weaken the tests.\n\n{}\n\n",
                text.trim_end()
            ),
            _ => String::new(),
        };
        let checklists = match checklists {
            [] => String::new(),
            files => format!(
                "## Checklists\n\nRead these before writing code or tests. They are general: where \
                 the project knowledge below or the code around your change does it differently, \
                 the project wins.\n\n{}\n\n",
                files
                    .iter()
                    .map(|f| format!("- `{}`", f.display()))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        };
        TEMPLATE
            .replace("{{checklists}}\n", &checklists)
            .replace("{{test_command}}", test_command)
            .replace("{{task_id}}", &self.task)
            .replace("{{intake_id}}", &self.intake)
            .replace("{{handover_id}}", &self.manifest.id)
            .replace("{{test_rule}}\n", test_rule())
            .replace("{{change_scope}}\n", change_scope(self.agent_owns_task()))
            .replace("{{change_request_path}}", change_request_path)
            .replace("{{verifier_feedback}}\n", &feedback)
            .replace(
                "{{previous_attempt}}\n",
                self.previous_attempt.as_deref().unwrap_or(""),
            )
            .replace("{{project_knowledge}}\n", &Self::knowledge_block(knowledge))
            .replace("{{reference_docs}}\n", &self.reference_block())
            .replace("{{protected_tests}}\n", &self.protected_tests)
            .replace("{{new_tasks}}\n", &self.new_tasks)
            .replace("{{task_contract}}", self.task_file().text.trim_end())
            .replace("{{stage_context}}", &self.stage_context())
    }

    /// The prompt for reviewing a run's passing work (`run::review`):
    /// `start` is the commit the task started from. `knowledge` is the same
    /// selection given to the code prompt (AC-04).
    pub fn review_prompt(
        &self,
        start: &str,
        test_command: &str,
        knowledge: &select::Selection,
    ) -> String {
        self.review_prompt_with(
            start,
            test_command,
            knowledge,
            &Default::default(),
            &[],
            false,
        )
    }

    /// [`Contract::review_prompt`] for a task the runs own (the default):
    /// `changed` the protected tests the pass changed, `weakened` what
    /// `guard::Guard::weakened` found short of a failure.
    /// `no_change`: the work changed nothing since the task started, and
    /// the reviewer is asked whether the task was already met (V153-001).
    pub fn review_prompt_with(
        &self,
        start: &str,
        test_command: &str,
        knowledge: &select::Selection,
        weakened: &super::guard::Weakened,
        changed: &[String],
        no_change: bool,
    ) -> String {
        REVIEW_TEMPLATE
            .replace(
                "{{review_scope}}\n",
                self.review_scope.as_deref().unwrap_or(""),
            )
            .replace("{{ownership}}\n", &self.ownership_block(weakened, changed))
            .replace("{{decisions}}\n", &self.decisions_block())
            .replace("{{no_change}}\n", if no_change { NO_CHANGE } else { "" })
            .replace("{{test_command}}", test_command)
            .replace("{{start}}", start)
            .replace("{{task_id}}", &self.task)
            .replace("{{intake_id}}", &self.intake)
            .replace("{{handover_id}}", &self.manifest.id)
            .replace("{{project_knowledge}}\n", &Self::knowledge_block(knowledge))
            .replace("{{task_contract}}", self.task_file().text.trim_end())
            .replace("{{stage_context}}", &self.stage_context())
    }

    /// What this task's agents get from the project's accepted knowledge
    /// (ONBOARD REQ-008): every pinned `rules.md`/`conventions.md` item and
    /// the `domain.md` items this task's contract and stages name, within
    /// `limit` bytes (`knowledge.prompt_limit`), of which conventions and
    /// rules unrelated to the task take at most `general_limit`
    /// (`knowledge.general_limit`) — drawn only from the pinned snapshots
    /// (AC-01, AC-02, AC-03). Empty when the handover pinned no knowledge
    /// (AC-05).
    pub fn knowledge_selection(&self, limit: usize, general_limit: usize) -> select::Selection {
        if self.knowledge.is_empty() {
            return select::Selection::default();
        }
        let search_text = format!("{}\n\n{}", self.task_file().text, self.stage_context());
        let pins: Vec<select::PinnedFile> = self
            .knowledge
            .iter()
            .map(|k| select::PinnedFile {
                file: &k.file,
                revision: k.revision,
                text: &k.text,
                snapshot_path: &k.snapshot_path,
            })
            .collect();
        select::for_task(&pins, &search_text, limit, general_limit)
    }

    /// The `## Project knowledge` block for a prompt; empty (so the whole
    /// section disappears, AC-05) when the selection has nothing to show.
    fn knowledge_block(knowledge: &select::Selection) -> String {
        if knowledge.text.trim().is_empty() {
            return String::new();
        }
        format!("## Project knowledge\n\n{}\n\n", knowledge.text.trim_end())
    }

    /// `knowledge.extra` named for the agent; empty (the line disappears)
    /// when none is configured or none exists.
    fn reference_block(&self) -> String {
        if self.reference_docs.is_empty() {
            return String::new();
        }
        format!(
            "Reference docs (read only what applies; not part of the contract): {}\n\n",
            self.reference_docs
                .iter()
                .map(|p| format!("`{}`", p.display()))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    /// The accepted stages, as pinned, in order.
    fn stage_context(&self) -> String {
        STAGES
            .iter()
            .filter_map(|s| self.files.iter().find(|f| f.file == *s))
            .map(|f| {
                format!(
                    "### {} (revision {})\n\n{}",
                    f.file,
                    f.revision,
                    f.text.trim_end()
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// The code prompt's rule on tests: an existing test may follow the
/// change, as `guard::Guard::brief` says, but never lose a test.
pub(crate) fn test_rule() -> &'static str {
    "- Meet every acceptance criterion. Do not delete or weaken a test, an\n  \
     assertion or a criterion to make the suite pass. Adding tests is fine.\n  \
     Update an existing test only where your change makes its expectation\n  \
     obsolete, as \"Tests you may update\" says — no change request for that.\n"
}

/// When the code agent writes a change request: anything the contract
/// fixes, or — for a task the runs own — only what the stages fix.
fn change_scope(owned: bool) -> &'static str {
    if owned {
        "The runs own this task file and the breakdown; the user settled\n\
         01-outcome, 02-behavior and 03-solution. Where\n\
         the task's own text — its output, acceptance criteria, constraints or\n\
         `tests_may_change` — does not fit what the stages require, follow the\n\
         stages and say what you did differently in your summary, under `Task\n\
         changes`: that needs no change request. Only when something the stages\n\
         fix must change — a requirement, a behavior row, a binding decision,\n\
         the skeleton, \"Must not change\", the scope — or something outside this repository\n\
         is needed, stop working on the code. Write a change request to\n\
         `{{change_request_path}}` with these sections, then end your turn:\n"
    } else {
        "If the task cannot be done without changing something the contract fixes —\n\
         an output, an interface, a binding decision, the skeleton, an acceptance\n\
         criterion, the scope or the permissions — stop working on the code. Write a change request\n\
         to `{{change_request_path}}` with these sections, then end your turn:\n"
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::intake::{handover, readiness, review};
    use std::path::PathBuf;

    const OUTCOME: &str = "# F — Outcome\n\n## Yêu cầu\n\n- REQ-001: lọc\n\n## Câu hỏi còn mở\n";
    const BREAKDOWN: &str = "# F — Breakdown\n\n## Task\nTASK-001, TASK-002\n\n## Kiểm chứng tích hợp\nChạy toàn bộ test.\n\n## Câu hỏi còn mở\n";

    fn task(id: &str, deps: &str) -> String {
        format!(
            "---\nid: {id}\nparent: F\nrequirements: [REQ-001]\ndepends_on: [{deps}]\n---\n\n# {id}\n\n\
             ## Mục tiêu\nLọc theo {id}.\n## Input\nAPI.\n## Output\nDanh sách.\n\
             ## Ràng buộc\nGiữ shape. Xem `internal/audit/writer.rs`. Knowledge: DOM-001.\n\
             ## Tự chủ\nTự chọn hàm.\n## Acceptance và kiểm chứng\n- AC-01: lọc đúng\n## Bàn giao\nLocal.\n\
             ## Cần amendment khi\nĐổi shape.\n## Câu hỏi còn mở\n"
        )
    }

    pub(crate) struct Fixture {
        _dir: tempfile::TempDir,
        pub root: PathBuf,
        pub intake: Intake,
    }

    /// A git project with intake F accepted and handed over as HANDOVER-001:
    /// TASK-001 (no dependency) and TASK-002 (depends on TASK-001).
    pub(crate) fn handed_over() -> Fixture {
        handed_over_with(|_, _| {})
    }

    /// As [`handed_over`], but `setup_knowledge` runs first — writing and
    /// accepting `docs/knowledge/*.md` — so the handover pins them.
    pub(crate) fn handed_over_with(
        setup_knowledge: impl FnOnce(&Path, &crate::config::Config),
    ) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join(".zforge")).unwrap();
        std::fs::write(
            root.join(".zforge/config.yaml"),
            "project:\n  name: t\n  test_command: \"true\"\nexecution:\n  budget_usd: 2.0\n",
        )
        .unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success())
        };
        git(&["init", "-q", "."]);
        git(&[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ]);

        let intake = review::create(&root, "F").unwrap();
        let d = &intake.dir;
        std::fs::write(d.join("01-outcome.md"), OUTCOME).unwrap();
        std::fs::write(
            d.join("02-behavior.md"),
            "# B\n\n## Tình huống\nREQ-001 lọc.\n\n## Câu hỏi còn mở\n",
        )
        .unwrap();
        std::fs::write(
            d.join("03-solution.md"),
            "# S\n\n## Luồng\nLọc.\n\n## Câu hỏi còn mở\n",
        )
        .unwrap();
        std::fs::write(d.join("04-breakdown.md"), BREAKDOWN).unwrap();
        std::fs::write(d.join("tasks/TASK-001.md"), task("TASK-001", "")).unwrap();
        std::fs::write(d.join("tasks/TASK-002.md"), task("TASK-002", "TASK-001")).unwrap();
        for f in intake.user_files() {
            review::review(&intake, &f).unwrap();
            review::accept(&intake, &f, None).unwrap();
        }
        let config = crate::config::load_from(&root.join(".zforge/config.yaml")).unwrap();
        setup_knowledge(&root, &config);
        let r = readiness::check(&intake, &root, &[], &config).unwrap();
        assert!(r.ready, "{:?}", r.checks);
        handover::create(&intake, &root, &[], &config, &r.files, None).unwrap();
        Fixture {
            _dir: dir,
            root,
            intake,
        }
    }

    /// Write and accept `rel` as `text` in `config`'s knowledge directory.
    fn accept_knowledge(root: &Path, config: &crate::config::Config, rel: &str, text: &str) {
        let k = crate::knowledge::Knowledge::open(config);
        std::fs::create_dir_all(&k.dir).unwrap();
        std::fs::write(k.dir.join(rel), text).unwrap();
        crate::knowledge::review(root, &k, rel).unwrap();
        crate::knowledge::accept(&k, rel, None).unwrap();
    }

    /// AC-01.
    #[test]
    fn loads_verified_snapshots_and_refuses_a_tampered_one() {
        let f = handed_over();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        assert_eq!(c.intake, "F");
        assert_eq!(c.files.len(), 6);
        assert_eq!(c.manifest_sha256.len(), 64);
        assert!(c.task_file().text.contains("Lọc theo TASK-001"));
        assert_eq!(
            load(&f.root, "F/HANDOVER-001", "TASK-001").unwrap().files,
            c.files
        );

        let snap = record::snapshot_path(&f.intake, "03-solution.md", 1);
        let text = std::fs::read_to_string(&snap).unwrap();
        std::fs::write(&snap, text.replacen('L', "l", 1)).unwrap();
        let err = load(&f.root, "HANDOVER-001", "TASK-001")
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "contract snapshot 03-solution.md rev 1 does not match HANDOVER-001; nothing was run"
        );

        std::fs::remove_file(&snap).unwrap();
        let err = load(&f.root, "HANDOVER-001", "TASK-001")
            .unwrap_err()
            .to_string();
        assert!(err.contains("is missing"), "{err}");
    }

    /// AC-02.
    #[test]
    fn editing_the_working_files_does_not_change_the_prompt() {
        let f = handed_over();
        let empty = select::Selection::default();
        let before = load(&f.root, "HANDOVER-001", "TASK-001").unwrap().prompt(
            None,
            ".zforge/intakes/F/changes/CHANGE-001.md",
            &[],
            "cargo test",
            &empty,
        );
        std::fs::write(
            f.intake.dir.join("tasks/TASK-001.md"),
            task("TASK-001", "").replace("Lọc theo", "SỬA"),
        )
        .unwrap();
        std::fs::write(f.intake.dir.join("01-outcome.md"), "edited").unwrap();
        let after = load(&f.root, "HANDOVER-001", "TASK-001").unwrap().prompt(
            None,
            ".zforge/intakes/F/changes/CHANGE-001.md",
            &[],
            "cargo test",
            &empty,
        );
        assert_eq!(before, after);
        assert!(!after.contains("SỬA"));
    }

    /// MOC-C TASK-003: the leaves hold every other task's output; a
    /// breakdown without a code block falls back to the test command.
    #[test]
    fn a_handover_knows_its_leaves_and_its_integration_check() {
        let f = handed_over();
        let h = load_handover(&f.root, "HANDOVER-001").unwrap();
        assert_eq!(h.leaves().unwrap(), ["TASK-002"]);
        assert_eq!(
            h.checks(None, "cargo test").unwrap(),
            Checks {
                from: ChecksFrom::Config,
                commands: vec!["cargo test".into()]
            }
        );
        // `project.integration_command` comes before the test command.
        assert_eq!(
            h.checks(
                Some("# integration\nmake it\n\n  go test ./test/...  \n"),
                "cargo test"
            )
            .unwrap(),
            Checks {
                from: ChecksFrom::IntegrationCommand,
                commands: vec!["make it".into(), "go test ./test/...".into()]
            }
        );
        assert_eq!(
            h.checks(Some("  "), "cargo test").unwrap().from,
            ChecksFrom::Config
        );
        let err = h.checks(None, "  ").unwrap_err().to_string();
        assert!(err.contains("no integration check"), "{err}");
    }

    /// AC-01/AC-04: the first block of the integration section, line by
    /// line, comments and blank lines dropped; blocks elsewhere ignored.
    #[test]
    fn the_integration_block_is_read_from_its_section_only() {
        let breakdown = "# K\n\n## Task\n\n```bash\nnot this\n```\n\n\
            ## Kiểm chứng tích hợp\n\nChạy ở gốc repo:\n\n```bash\n# all of it\ncargo test\n\n  cargo fmt --check  \n```\n\n\
            ```bash\nnor this\n```\n\n## Câu hỏi còn mở\n\n```\nnor this either\n```\n";
        assert_eq!(
            integration_block(breakdown),
            ["cargo test", "cargo fmt --check"]
        );
        assert!(integration_block(
            "# K\n\n## Kiểm chứng tích hợp\nprose only\n\n## Câu hỏi còn mở\n```\nx\n```\n"
        )
        .is_empty());
        // The English title the templates now write.
        assert_eq!(
            integration_block(
                "# K\n\n## Integration verification\n\n```bash\nmake check\n```\n\n## Open questions\n"
            ),
            ["make check"]
        );
    }

    /// The breakdown template shows an example block inside a comment: an
    /// untouched template yields no command.
    #[test]
    fn a_block_inside_a_comment_is_not_a_command() {
        let template = crate::intake::templates::stage("04-breakdown.md", "F").unwrap();
        assert!(template.contains("```bash"), "the example is still there");
        assert!(integration_block(&template).is_empty());
    }

    /// MOC-C TASK-002: a dependent task loads, with its dependencies.
    #[test]
    fn a_task_carries_its_dependencies() {
        let f = handed_over();
        assert_eq!(
            load(&f.root, "HANDOVER-001", "TASK-002")
                .unwrap()
                .depends_on,
            ["TASK-001"]
        );
        assert!(load(&f.root, "HANDOVER-001", "TASK-001")
            .unwrap()
            .depends_on
            .is_empty());
        let err = load(&f.root, "HANDOVER-001", "TASK-009")
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not in HANDOVER-001"), "{err}");
        assert!(load(&f.root, "HANDOVER-404", "TASK-001")
            .unwrap_err()
            .to_string()
            .contains("not found"));
    }

    /// Layer 1 of `agent_env`: checklists are named by absolute path, and
    /// the section is absent when there are none.
    #[test]
    fn prompt_names_the_checklists_by_path() {
        let f = handed_over();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let list = [std::path::PathBuf::from("/store/write-tests-first.md")];
        let empty = select::Selection::default();
        let p = c.prompt(None, "CR.md", &list, "cargo test", &empty);
        assert!(p.contains("## Checklists"), "{p}");
        assert!(p.contains("- `/store/write-tests-first.md`"), "{p}");
        assert!(!c
            .prompt(None, "CR.md", &[], "cargo test", &empty)
            .contains("## Checklists"));
        assert!(!p.contains("{{checklists}}"));
    }

    /// The protected-tests section lands before the change request
    /// section it points to; without one the slot leaves no trace.
    #[test]
    fn prompt_carries_the_protected_tests_section() {
        let f = handed_over();
        let empty = select::Selection::default();
        let mut c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let p = c.prompt(None, "CR.md", &[], "cargo test", &empty);
        assert!(
            !p.contains("## Tests you may update") && !p.contains("{{"),
            "{p}"
        );

        let tracked = vec!["internal/audit/writer_test.rs".to_string()];
        c.protected_tests = crate::run::guard::Guard::new(None, "cargo test", &[], &f.root)
            .brief(&tracked, &c.task_file().text);
        let p = c.prompt(None, "CR.md", &[], "cargo test", &empty);
        let at = p.find("## Tests you may update").expect("section");
        assert!(at < p.find("## When the contract itself must change").unwrap());
        assert!(p.contains("- `internal/audit/writer_test.rs`"), "{p}");
    }

    #[test]
    fn prompt_names_existing_reference_docs_only_when_configured() {
        let f = handed_over();
        let empty = select::Selection::default();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let p = c.prompt(None, "CR.md", &[], "cargo test", &empty);
        assert!(!p.contains("Reference docs") && !p.contains("{{"), "{p}");

        std::fs::create_dir_all(f.root.join("team-docs")).unwrap();
        std::fs::write(
            f.root.join(".zforge/config.yaml"),
            "project:\n  name: t\n  test_command: \"true\"\nexecution:\n  budget_usd: 2.0\n\
             knowledge:\n  extra: [team-docs, gone-docs]\n",
        )
        .unwrap();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let p = c.prompt(None, "CR.md", &[], "cargo test", &empty);
        let want = format!(
            "Reference docs (read only what applies; not part of the contract): `{}`\n",
            f.root.join("team-docs").display()
        );
        assert!(p.contains(&want), "{p}");
        assert!(!p.contains("gone-docs"), "{p}");
    }

    #[test]
    fn prompt_carries_the_contract_context_feedback_and_change_path() {
        let f = handed_over();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let empty = select::Selection::default();
        let p = c.prompt(None, "CR.md", &[], "cargo test", &empty);
        assert!(p.starts_with("# Leaf task TASK-001 — F / HANDOVER-001"));
        assert!(p.contains("## The task contract\n\n---\nid: TASK-001"));
        assert!(
            p.contains("### 01-outcome.md (revision 1)")
                && p.contains("### 04-breakdown.md (revision 1)")
        );
        assert!(!p.contains("### tasks/"), "other tasks are not context");
        assert!(p.contains("change request to\n`CR.md`"), "{p}");
        assert!(p.contains("Verification runs `cargo test` in this directory"));
        assert!(!p.contains("Verifier feedback") && !p.contains("{{"));

        let p = c.prompt(Some("FAIL add_small"), "CR.md", &[], "cargo test", &empty);
        assert!(p.contains("## Verifier feedback") && p.contains("FAIL add_small"));
        assert!(p.find("Verifier feedback").unwrap() < p.find("The task contract").unwrap());
    }

    #[test]
    fn an_ambiguous_handover_id_must_be_qualified() {
        let f = handed_over();
        let other = f.root.join(".zforge/intakes/G/.records/handovers");
        std::fs::create_dir_all(&other).unwrap();
        for sub in ["tasks", "changes"] {
            std::fs::create_dir_all(f.root.join(".zforge/intakes/G").join(sub)).unwrap();
        }
        std::fs::write(other.join("HANDOVER-001.json"), "{}").unwrap();
        let err = find_handover(&f.root, "HANDOVER-001")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("exists in intakes F, G") || err.contains("exists in intakes G, F"),
            "{err}"
        );
        assert_eq!(find_handover(&f.root, "F/HANDOVER-001").unwrap().id, "F");
    }

    const RULES: &str = "## general\n- RULE-001: never log secrets. (a/log.rs:10)\n";
    const CONVENTIONS: &str = "## general\n- CONV-001: errors wrap with %w. (a/err.rs:20)\n";
    const DOMAIN: &str = "## internal/token\n\
        - DOM-001: a refresh token is single-use. (internal/token/refresh.rs:88)\n\
        ## internal/audit\n\
        - DOM-002: every export is logged. (internal/audit/writer.rs:12)\n\
        ## internal/other\n\
        - DOM-003: unrelated detail. (internal/other/x.rs:1)\n";

    /// Commits the files `RULES`/`CONVENTIONS`/`DOMAIN` cite (lint checks
    /// each citation against a real, pinned commit) and hands over a
    /// project with all three knowledge files accepted against it.
    fn handed_over_with_full_knowledge() -> Fixture {
        handed_over_with(|root, config| {
            for (rel, n) in [
                ("a/log.rs", 10),
                ("a/err.rs", 20),
                ("internal/token/refresh.rs", 88),
                ("internal/audit/writer.rs", 12),
                ("internal/other/x.rs", 1),
            ] {
                let path = root.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                let content: String = (1..=n).map(|i| format!("line{i}\n")).collect();
                std::fs::write(&path, content).unwrap();
            }
            assert!(std::process::Command::new("git")
                .args(["add", "-A"])
                .current_dir(root)
                .status()
                .unwrap()
                .success());
            assert!(std::process::Command::new("git")
                .args([
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "user.name=t",
                    "commit",
                    "-q",
                    "-m",
                    "evidence",
                ])
                .current_dir(root)
                .status()
                .unwrap()
                .success());
            let sha = crate::run::git::head(root).unwrap();
            accept_knowledge(
                root,
                config,
                "rules.md",
                &format!("---\npinned: {sha}\n---\n{RULES}"),
            );
            accept_knowledge(
                root,
                config,
                "conventions.md",
                &format!("---\npinned: {sha}\n---\n{CONVENTIONS}"),
            );
            accept_knowledge(
                root,
                config,
                "domain.md",
                &format!("---\npinned: {sha}\n---\n{DOMAIN}"),
            );
        })
    }

    /// AC-01, AC-02: every rules/conventions item, the domain item the
    /// contract cites by ID, and the domain section a path it names
    /// belongs to; a section neither cited nor named is left out.
    #[test]
    fn knowledge_selection_includes_rules_conventions_and_cited_or_named_domain_items() {
        let f = handed_over_with_full_knowledge();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        assert_eq!(c.knowledge.len(), 3, "{:?}", c.knowledge);

        let s = c.knowledge_selection(10_000, usize::MAX);
        assert_eq!(s.items, ["CONV-001", "RULE-001", "DOM-001", "DOM-002"]);
        assert!(s.omitted.is_empty());
        assert!(!s.items.contains(&"DOM-003".to_string()));
        assert!(!s.text.contains("DOM-003"), "{}", s.text);
    }

    /// AC-04: the code and review prompts carry the same knowledge.
    #[test]
    fn code_and_review_prompts_carry_the_same_knowledge() {
        let f = handed_over_with_full_knowledge();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let s = c.knowledge_selection(10_000, usize::MAX);
        let code_prompt = c.prompt(None, "CR.md", &[], "cargo test", &s);
        let review_prompt = c.review_prompt("abc123", "cargo test", &s);
        assert!(code_prompt.contains("## Project knowledge") && code_prompt.contains("RULE-001"));
        let code_block = code_prompt
            .split("## Project knowledge")
            .nth(1)
            .unwrap()
            .split("## ")
            .next()
            .unwrap();
        let review_block = review_prompt
            .split("## Project knowledge")
            .nth(1)
            .unwrap()
            .split("## ")
            .next()
            .unwrap();
        assert_eq!(code_block, review_block);
    }

    /// AC-03: over the limit, the omitted IDs and the accepted snapshot's
    /// absolute path are named in the prompt.
    #[test]
    fn over_the_limit_prompt_names_what_did_not_fit_and_its_snapshot() {
        let f = handed_over_with_full_knowledge();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        // Room for the first item only.
        let s = c.knowledge_selection(80, usize::MAX);
        assert!(!s.items.is_empty());
        assert!(!s.omitted.is_empty(), "{:?}", s);
        assert!(!s.snapshots.is_empty());
        for p in &s.snapshots {
            assert!(p.is_absolute(), "{}", p.display());
            assert!(p.starts_with(f.root.join("docs/knowledge/.records/revisions")));
        }
        let prompt = c.prompt(None, "CR.md", &[], "cargo test", &s);
        assert!(prompt.contains("Not shown"), "{prompt}");
        for id in &s.omitted {
            assert!(prompt.contains(id), "{prompt}");
        }
        for p in &s.snapshots {
            assert!(prompt.contains(&p.display().to_string()), "{prompt}");
        }
    }

    /// AC-05: a handover with no pinned knowledge gets no `## Project
    /// knowledge` section at all — not an empty one — and the rest of the
    /// prompt is unaffected.
    #[test]
    fn no_pinned_knowledge_means_no_knowledge_section() {
        let f = handed_over();
        let c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        assert!(c.knowledge.is_empty());
        let s = c.knowledge_selection(10_000, usize::MAX);
        assert_eq!(s, select::Selection::default());
        let p = c.prompt(None, "CR.md", &[], "cargo test", &s);
        assert!(!p.contains("## Project knowledge"), "{p}");
        let rp = c.review_prompt("abc123", "cargo test", &s);
        assert!(!rp.contains("## Project knowledge"), "{rp}");
    }

    /// A continued run's reviewer is told where the whole task's change
    /// starts; a fresh run's prompt carries no trace of the slot.
    #[test]
    fn a_continued_runs_review_names_the_whole_task_diff() {
        let f = handed_over();
        let mut c = load(&f.root, "HANDOVER-001", "TASK-001").unwrap();
        let s = select::Selection::default();
        let fresh = c.review_prompt("abc123", "cargo test", &s);
        assert!(!fresh.contains("review_scope"), "{fresh}");
        assert!(!fresh.contains("continues"), "{fresh}");

        c.review_scope = Some(
            "This run continues RUN-001's verified output, so `git diff {{start}}` shows only \
             this run. Review the whole task with `git diff base0`.\n"
                .into(),
        );
        let rp = c.review_prompt("abc123", "cargo test", &s);
        assert!(rp.contains("`git diff abc123` shows only this run"), "{rp}");
        assert!(rp.contains("`git diff base0`"), "{rp}");
    }
}
