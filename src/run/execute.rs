//! Executing one run (MOC-B TASK-004; REQ-004, REQ-005, REQ-006).
//!
//! [`create`] records a run for a handed-over task — refusing when the
//! task's budget in that handover is used up — and [`execute`] carries it
//! out: worktree from where the task starts (the baseline, or its
//! dependencies' outputs — `start`), then the v1 verifier loop
//! (`orchestrator::verifier_loop::iterate`, flow `Contract`) with the agent
//! and the test suite running in the worktree, never in zforge's own cwd.
//!
//! Every step is an event in the run's log (`record`): each agent call with
//! its cost and trace, each verification with the candidate it tested, and
//! how the run ended. The agent is Claude (`claude` in the registry), run
//! headless in the run's worktree, with `--max-budget-usd` set to what is
//! left of the budget; an attempt whose cost is unknown counts its whole
//! allotment as spent.

use super::contract::{self, Contract};
use super::record::{self, Run, RunEvent, RunKind, RunMeta, RunState, RunStatus, Start};
use super::worktree;
use crate::config::Config;
use crate::orchestrator::agent_args::{named_agent_for, NamedAgent};
use crate::orchestrator::verifier_loop::VerifyOutcome;
use crate::orchestrator::{headless_args, model_args, spawn, trace_record};
use crate::registry::schema::AgentSpec;
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// The only runner for leaf tasks in Mốc B.
pub const RUNNER: &str = "claude";
/// Below this, no agent call is made: `--max-budget-usd` works in cents.
const MIN_ALLOTMENT_USD: f64 = 0.01;
/// Lines of test output handed back to the agent after a failed verification.
const FEEDBACK_LINES: usize = 60;
/// The result subtype Claude reports when `--max-budget-usd` stopped the
/// agent.
const BUDGET_EXHAUSTED: &str = "error_max_budget_usd";

/// Why a run stopped before the verifier loop finished.
#[derive(Debug)]
enum Halt {
    Blocked(String),
    Failed(String),
    Cancelled(String),
}

impl std::fmt::Display for Halt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Halt::Blocked(r) | Halt::Failed(r) | Halt::Cancelled(r) => f.write_str(r),
        }
    }
}

impl std::error::Error for Halt {}

pub(crate) fn load_config(project_root: &Path) -> Result<Config> {
    crate::config::load_from(&project_root.join(".zforge").join("config.yaml"))
}

/// What earlier runs of `task` in handover `handover` of `intake` spent.
pub fn spent_before(project_root: &Path, intake: &str, handover: &str, task: &str) -> Result<f64> {
    let mut spent = 0.0;
    for run in record::list(project_root)? {
        let meta = run.meta()?;
        if meta.kind == RunKind::Task
            && meta.intake == intake
            && meta.handover == handover
            && meta.task == task
        {
            spent += run.state()?.cost_usd;
        }
    }
    Ok(spent)
}

/// Record a new run of `task` from handover `handover_id`. The contract is
/// loaded and verified first, so a tampered snapshot or a dependency
/// without a verified output creates nothing; so does a used-up budget.
pub fn create(
    project_root: &Path,
    handover_id: &str,
    task: &str,
    retry_of: Option<&str>,
) -> Result<Run> {
    let c = contract::load(project_root, handover_id, task)?;
    // A dependency without an output refuses the task before anything is
    // created (MOC-C REQ-003).
    let start = super::start::plan(project_root, &c.intake, &c.manifest.id, task, &c.depends_on)?;
    // A task run before in another handover of the intake continues from
    // its own verified output, when its dependencies' outputs are the same.
    let continue_from_previous = load_config(project_root)
        .map(|c| c.execution.continue_from_previous)
        .unwrap_or(true);
    let start = match continue_from_previous {
        true => super::start::previous(
            project_root,
            &c.intake,
            &c.manifest.id,
            task,
            &c.manifest.baseline.commit,
            start.as_ref(),
        )?
        .or(start),
        false => start,
    };
    record_run(project_root, &c, task, retry_of, start)
}

/// Record a run that does the conflict's later task again on top of the
/// outputs it would not merge with (`start::stacked`).
pub fn create_stacked(
    project_root: &Path,
    handover_id: &str,
    conflict: &super::start::Conflict,
) -> Result<Run> {
    let task = &conflict.later.task;
    let c = contract::load(project_root, handover_id, task)?;
    let start = super::start::stacked(
        project_root,
        &c.intake,
        &c.manifest.id,
        &c.depends_on,
        conflict,
    )?;
    record_run(project_root, &c, task, None, Some(start))
}

fn record_run(
    project_root: &Path,
    c: &Contract,
    task: &str,
    retry_of: Option<&str>,
    start: Option<Start>,
) -> Result<Run> {
    let spent = spent_before(project_root, &c.intake, &c.manifest.id, task)?;
    let left = c.manifest.policy.budget_usd - spent;
    if left < MIN_ALLOTMENT_USD {
        bail!(
            "budget of {task} in {} is used up (${spent:.2} of ${:.2}); hand over again to continue",
            c.manifest.id,
            c.manifest.policy.budget_usd
        );
    }
    let baseline = c.manifest.baseline.commit.clone();
    // One run of a task at a time in a handover (MOC-C REQ-008).
    let _claim =
        super::feature_ops::claim(project_root, &c.intake, &c.manifest.id, task, RunKind::Task)?;
    record::create(project_root, |id| RunMeta {
        id: id.to_string(),
        created_at: Utc::now(),
        intake: c.intake.clone(),
        handover: c.manifest.id.clone(),
        task: task.to_string(),
        manifest_sha256: c.manifest_sha256.clone(),
        worktree: worktree::path_for(project_root, id),
        branch: worktree::branch_name(task, id),
        baseline_commit: baseline.clone(),
        budget_usd: left,
        max_iterations: c.manifest.policy.max_iterations.max(1),
        retry_of: retry_of.map(str::to_string),
        start: start.clone(),
        kind: Default::default(),
        checks: None,
    })
}

/// Carry out a created run to its end. Returns the final state; a run that
/// could not start (worktree, contract changed) ends `failed` like any other.
/// A verified run's worktree is then removed, its branch kept
/// (`ops::release_verified`); any other end keeps it for inspection.
pub fn execute(project_root: &Path, run: &Run) -> Result<RunState> {
    let meta = run.meta()?;
    let state = match meta.kind {
        RunKind::Integration => super::integrate::execute(project_root, run)?,
        RunKind::Task => execute_task(project_root, run, &meta)?,
    };
    if state.status == RunStatus::Verified {
        super::ops::release_verified(project_root, run);
    }
    Ok(state)
}

fn execute_task(project_root: &Path, run: &Run, meta: &RunMeta) -> Result<RunState> {
    run.append(&RunEvent::Started {
        at: Utc::now(),
        pid: std::process::id(),
    })?;
    match prepare(project_root, meta) {
        Ok((contract, config, spec, timeout)) => {
            let outcome = work(project_root, run, meta, &contract, &config, &spec, timeout);
            finish(run, outcome)
        }
        Err(e) => run.append(&RunEvent::Failed {
            at: Utc::now(),
            reason: format!("{e:#}"),
        }),
    }
}

/// Everything checked before the first agent call; any error fails the run.
fn prepare(project_root: &Path, meta: &RunMeta) -> Result<(Contract, Config, AgentSpec, u64)> {
    let mut contract = contract::load(
        project_root,
        &format!("{}/{}", meta.intake, meta.handover),
        &meta.task,
    )?;
    if contract.manifest_sha256 != meta.manifest_sha256 {
        bail!("{} changed after the run was created", meta.handover);
    }
    let config = load_config(project_root)?;
    if config.project.test_command.trim().is_empty() {
        bail!("no test command configured (`project.test_command`); a run cannot verify");
    }
    let registry = crate::registry::io::load()?;
    let spec = registry
        .resolved_agent(RUNNER, project_root)
        .ok_or_else(|| {
            anyhow!("runner `{RUNNER}` is not in the registry; leaf tasks run on Claude")
        })?;
    let timeout = config.execution.agent_timeout_secs;
    let wt = worktree::create(project_root, &meta.id, &meta.task, meta.start_commit())?;
    if let Some(start) = &meta.start {
        super::start::apply(&wt.path, &meta.id, start)?;
        if let Some(previous) = &start.previous {
            super::start::bring_baseline(&wt.path, &meta.id, &meta.baseline_commit)?;
            contract.previous_attempt = Some(contract::previous_attempt(
                project_root,
                &contract,
                previous,
            )?);
            contract.review_scope = Some(super::start::review_scope(
                project_root,
                previous,
                &meta.baseline_commit,
            )?);
        }
        if let Some(rebased) = &start.rebased {
            contract.previous_attempt = Some(rebased_attempt(project_root, rebased)?);
        }
    }
    // Told before the first attempt, from the tree the agent starts on: a
    // protected test edited by mistake costs a whole attempt.
    let guard = guard_for(&config, &contract, &wt.path);
    let tracked = super::guard::tracked(&wt.path)?;
    contract.protected_tests = if contract.agent_owns_task() {
        guard.brief_owned(&tracked, &contract.task_file().text)
    } else {
        guard.brief(&tracked, &contract.task_file().text)
    };
    report_claude_config(
        &meta.id,
        &super::agent_env::bring_claude_config(project_root, &wt.path)?,
    );
    Ok((contract, config, spec, timeout))
}

/// The tests a run of `contract` may not change, in `work_dir`.
fn guard_for(config: &Config, contract: &Contract, work_dir: &Path) -> super::guard::Guard {
    super::guard::Guard::new(
        config.execution.protected_tests.as_deref(),
        &config.project.test_command,
        &contract.tests_may_change,
        work_dir,
    )
}

/// The prompt section for a run stacked on other tasks' outputs: which
/// earlier output of this task it replaces, why, and how to reuse it.
fn rebased_attempt(project_root: &Path, r: &record::Rebased) -> Result<String> {
    let earlier = Run::open(project_root, &r.replaces.run)?.meta()?;
    let onto = r.onto.join(", ");
    Ok(format!(
        "## Previous attempt\n\nThis task already has a verified output — {run}, commit \
         {commit} — but it does not merge with the output of {onto}: both change {files}. \
         This worktree starts from {onto}'s output (and this task's dependencies'), so do the \
         task again on top of it. Reuse the earlier work rather than starting over: \
         `git diff {start} {commit}` shows it, and `git cherry-pick {start}..{commit}` or \
         copying its hunks brings it here. Resolve the overlap in {files} so that what {onto} \
         does keeps working as well as this task; do not undo {onto}'s changes. The \
         acceptance criteria are those below.\n",
        run = r.replaces.run,
        commit = r.replaces.commit,
        files = r.files.join(", "),
        start = earlier.start_commit(),
    ))
}

/// Say what the agent will find of Claude's project configuration.
fn report_claude_config(run: &str, brought: &[super::agent_env::Brought]) {
    use super::agent_env::Brought;
    for b in brought {
        match b {
            Brought::Copied(dir) => eprintln!("{run}: brought {dir} from the main checkout"),
            Brought::Present(_) => {}
            Brought::NotIgnored(dir) => eprintln!(
                "warning: {run}: {dir} is neither committed nor ignored, so the run's agent \
                 does not get it; commit it, or ignore it to let runs bring it"
            ),
        }
    }
}

/// The verifier loop over the worktree.
fn work(
    project_root: &Path,
    run: &Run,
    meta: &RunMeta,
    contract: &Contract,
    config: &Config,
    base: &AgentSpec,
    timeout_secs: u64,
) -> Result<crate::orchestrator::LoopOutcome> {
    let work_dir = meta.worktree.clone();
    // Absolute and in the main checkout: the worktree's `.zforge/intakes/`
    // is a committed copy the runtime never reads.
    let change_request = project_root
        .join(".zforge/intakes")
        .join(&meta.intake)
        .join("changes")
        .join(format!("CHANGE-{}.md", run.id))
        .display()
        .to_string();
    let last_output = RefCell::new(String::new());
    let checklists = super::agent_env::checklists(config);
    // Where the agent starts: protected tests must still be as they are here
    // when the suite passes (`guard`).
    let start = super::git::head(&work_dir)?;
    let guard = guard_for(config, contract, &work_dir);
    // The task's accepted `review:` wins over the project's setting.
    let review = contract.review.unwrap_or(config.execution.review);
    // `tasks: agent`: protected tests may follow the change, reviewed.
    let owned = contract.agent_owns_task();
    // What this task's agents get from the project's knowledge (ONBOARD
    // REQ-008): computed once, so the code and review prompts carry the
    // same selection (AC-04), and traced with what was actually included.
    let knowledge = contract.knowledge_selection(
        config.knowledge.prompt_limit,
        config.knowledge.general_limit,
    );
    // IDs a change request may cite: those the handover pins.
    let known = contract.known();
    let knowledge_revisions: Vec<(String, u32)> = contract
        .knowledge
        .iter()
        .map(|k| (k.file.clone(), k.revision))
        .collect();

    let code = |n: u32, prev: Option<&VerifyOutcome>| -> Result<()> {
        interrupted()?;
        let state = run.state()?;
        let left = meta.budget_usd - state.cost_usd;
        if left < MIN_ALLOTMENT_USD {
            return Err(Halt::Blocked(format!(
                "budget: ${:.2} of ${:.2} used",
                state.cost_usd, meta.budget_usd
            ))
            .into());
        }
        let feedback = prev.map(|p| feedback_text(p, &last_output.borrow()));
        let prompt = contract.prompt(
            feedback.as_deref(),
            &change_request,
            &checklists,
            &config.project.test_command,
            &knowledge,
        );
        eprintln!("{}: attempt {n} (up to ${left:.2})", run.id);
        run.append(&RunEvent::AttemptStarted {
            at: Utc::now(),
            n,
            allotted_usd: left,
        })?;
        let called = call_agent(&Call {
            run,
            project_root,
            config,
            base,
            work_dir: &work_dir,
            phase: "code",
            attempt: n,
            prompt: &prompt,
            left_usd: left,
            timeout_secs,
            knowledge_revisions: &knowledge_revisions,
            knowledge_items: &knowledge.items,
        })?;
        run.append(&RunEvent::Attempt {
            at: Utc::now(),
            n,
            exit_code: called.out.exit_code,
            allotted_usd: left,
            cost_usd: called.cost_usd,
        })?;
        interrupted()?;
        // §8: the agent may only ask for the contract to change, never
        // change it. A change request ends the run; the user decides.
        if let Some(reason) = amendment_requested(&change_request, &meta.intake, &known) {
            return Err(Halt::Blocked(reason).into());
        }
        if called.budget_exhausted {
            let used = run.state()?.cost_usd;
            return Err(Halt::Blocked(format!(
                "budget: ${used:.2} of ${:.2} used",
                meta.budget_usd
            ))
            .into());
        }
        if called.out.timed_out {
            return Err(Halt::Failed(format!("agent timed out after {timeout_secs}s")).into());
        }
        if called.out.exit_code != 0 {
            return Err(Halt::Failed(called.exit_reason("agent")).into());
        }
        Ok(())
    };

    let verify = || -> Result<VerifyOutcome> {
        interrupted()?;
        run.append(&RunEvent::VerifyStarted { at: Utc::now() })?;
        eprintln!("{}: verifying — {}", run.id, config.project.test_command);
        let result = crate::runner::run_with_language(
            &config.project.test_command,
            &work_dir,
            config.execution.test_timeout_secs,
            &config.project.language,
        );
        interrupted()?;
        let result = result?;
        let candidate = crate::evidence::fingerprint(&work_dir)
            .hash()
            .map(String::from);
        *last_output.borrow_mut() = result.raw_output.clone();
        // ONBOARD TASK-011: a non-zero exit still verifies when every
        // failing name the runner read is on the handover's pinned
        // known-failure list; unreadable output (no names at all) never
        // passes this way (AC-03). The agent's feedback — `failed_names`
        // below — never names a known failure (AC-02); the full raw list
        // still goes into `verify_failed`'s record.
        let tolerance = super::known_failures::evaluate(
            &contract.manifest.known_failures,
            result.passed && !result.timed_out,
            &result.failed_names,
        );
        let outcome = VerifyOutcome {
            passed: tolerance.passes && !result.timed_out,
            total_tests: result.total_tests,
            passed_tests: result.passed_tests,
            failed_tests: tolerance.unknown.len(),
            failed_names: tolerance.unknown.clone(),
            timed_out: result.timed_out,
        };
        match (outcome.passed, candidate) {
            (true, Some(candidate)) => {
                let changed = guard
                    .changed(&work_dir, &start)
                    .map_err(|e| Halt::Failed(format!("could not check the tests: {e:#}")))?;
                let weakened = if owned {
                    guard
                        .weakened(&work_dir, &start, &changed)
                        .map_err(|e| Halt::Failed(format!("could not check the tests: {e:#}")))?
                } else {
                    Default::default()
                };
                if owned && !weakened.removed.is_empty() {
                    return refused_pass(
                        run,
                        &last_output,
                        outcome,
                        candidate,
                        weakened
                            .removed
                            .iter()
                            .map(|p| format!("protected test removed: {p}"))
                            .collect(),
                        format!(
                            "The tests passed, but tests were lost from protected test files \
                             since this task started:\n{}\n\nRestore them. You may update a \
                             protected test's expectations, but never delete or rename the file \
                             or remove a test or case.",
                            bullets(&weakened.removed)
                        ),
                    );
                }
                if !owned && !changed.is_empty() {
                    return refused_pass(
                        run,
                        &last_output,
                        outcome,
                        candidate,
                        changed
                            .iter()
                            .map(|p| format!("protected test changed: {p}"))
                            .collect(),
                        format!(
                            "The tests passed, but these test files differ from where this task \
                             started:\n{}\n\nRestore them. A task may not change existing tests \
                             unless its contract lists them under `tests_may_change`; if the \
                             contract has to change, write a change request instead.",
                            bullets(&changed)
                        ),
                    );
                }
                // A changed protected test is always reviewed.
                if review || (owned && !changed.is_empty()) {
                    let state = run.state()?;
                    let left = meta.budget_usd - state.cost_usd;
                    if left < MIN_ALLOTMENT_USD {
                        return Err(Halt::Blocked(format!(
                            "budget: nothing left to review the passing work (${:.2} of ${:.2} used)",
                            state.cost_usd, meta.budget_usd
                        ))
                        .into());
                    }
                    let prompt = contract.review_prompt_with(
                        &start,
                        &config.project.test_command,
                        &knowledge,
                        &weakened,
                        &changed,
                    );
                    let verdict = super::review::review(
                        &Call {
                            run,
                            project_root,
                            config,
                            base,
                            work_dir: &work_dir,
                            phase: "review",
                            attempt: state.reviews + 1,
                            prompt: &prompt,
                            left_usd: left,
                            timeout_secs,
                            knowledge_revisions: &knowledge_revisions,
                            knowledge_items: &knowledge.items,
                        },
                        &candidate,
                    )?;
                    interrupted()?;
                    if !verdict.approved {
                        return refused_pass(
                            run,
                            &last_output,
                            outcome,
                            candidate,
                            verdict
                                .findings
                                .iter()
                                .map(|f| format!("review: {f}"))
                                .collect(),
                            format!(
                                "The tests passed, but the review of your change against the \
                                 contract asked for changes:\n{}\n\nAddress them within the \
                                 contract; if one cannot be met without changing the contract, \
                                 write a change request instead.",
                                bullets(&verdict.findings)
                            ),
                        );
                    }
                }
                // The output a dependent task starts from: the tested tree,
                // sealed before anything else can touch the worktree.
                let message = format!("zforge: output of {} ({})", run.id, meta.task);
                let commit = super::output::seal(&work_dir, &message, &candidate).map_err(|e| {
                    Halt::Failed(format!("tests passed but the output was not sealed: {e:#}"))
                })?;
                run.append(&RunEvent::Verified {
                    at: Utc::now(),
                    candidate,
                    commit: Some(commit),
                    tolerated: tolerance.tolerated,
                    known_passing: tolerance.known_passing,
                    tests_changed: if owned { changed.clone() } else { Vec::new() },
                })?;
            }
            (true, None) => {
                return Err(Halt::Failed(
                    "tests passed but the worktree could not be fingerprinted; not verified".into(),
                )
                .into())
            }
            (false, candidate) => {
                let mut failed_tests = result.failed_names.clone();
                if result.timed_out {
                    failed_tests.push(format!(
                        "(test suite timed out after {}s; raise execution.test_timeout_secs)",
                        config.execution.test_timeout_secs
                    ));
                }
                run.append(&RunEvent::VerifyFailed {
                    at: Utc::now(),
                    candidate,
                    failed_tests,
                })?;
            }
        }
        Ok(outcome)
    };

    crate::orchestrator::iterate(meta.max_iterations, code, verify)
}

/// Record how the loop ended. A caught signal ends the run `cancelled` and
/// the process with the conventional 128 + signal exit.
fn finish(run: &Run, outcome: Result<crate::orchestrator::LoopOutcome>) -> Result<RunState> {
    let state = match outcome {
        Ok(_) => run.state()?,
        Err(e) => {
            let event = match e.downcast_ref::<Halt>() {
                Some(Halt::Blocked(r)) => RunEvent::Blocked {
                    at: Utc::now(),
                    reason: r.clone(),
                },
                Some(Halt::Cancelled(r)) => RunEvent::Cancelled {
                    at: Utc::now(),
                    reason: r.clone(),
                },
                Some(Halt::Failed(r)) => RunEvent::Failed {
                    at: Utc::now(),
                    reason: r.clone(),
                },
                None => RunEvent::Failed {
                    at: Utc::now(),
                    reason: format!("{e:#}"),
                },
            };
            run.append(&event)?
        }
    };
    Ok(state)
}

/// The reason to block when the agent wrote a change request, with what the
/// linter makes of it (workflow §8): an incomplete request is still a stop,
/// but says what is missing.
fn amendment_requested(
    path: &str,
    intake: &str,
    known: &crate::intake::lint::Known,
) -> Option<String> {
    let path = Path::new(path);
    let text = std::fs::read_to_string(path).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let id = name.trim_end_matches(".md");
    let issues = crate::intake::lint::lint(
        &format!("{}{name}", crate::intake::lint::CHANGES_PREFIX),
        &text,
        intake,
        known,
    );
    let missing: Vec<&str> = issues
        .iter()
        .filter(|i| i.severity == crate::intake::lint::Severity::Error)
        .map(|i| i.message.as_str())
        .collect();
    Some(match missing.is_empty() {
        true => format!("amendment: {id}"),
        false => format!("amendment: {id} (incomplete — {})", missing.join("; ")),
    })
}

/// The suite passed, but the pass does not count — a protected test
/// changed, or the review asked for changes. Recorded as a failed
/// verification whose reasons go back to the agent as feedback.
fn refused_pass(
    run: &Run,
    last_output: &RefCell<String>,
    outcome: VerifyOutcome,
    candidate: String,
    failed_tests: Vec<String>,
    feedback: String,
) -> Result<VerifyOutcome> {
    run.append(&RunEvent::VerifyFailed {
        at: Utc::now(),
        candidate: Some(candidate),
        failed_tests: failed_tests.clone(),
    })?;
    *last_output.borrow_mut() = feedback;
    Ok(VerifyOutcome {
        passed: false,
        failed_tests: failed_tests.len(),
        failed_names: failed_tests,
        ..outcome
    })
}

fn bullets(items: &[String]) -> String {
    items
        .iter()
        .map(|i| format!("- {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A caught SIGINT/SIGTERM/SIGHUP stops the run (see `process::catch_interrupts`).
fn interrupted() -> Result<()> {
    match crate::process::take_interrupt() {
        Some(sig) => Err(Halt::Cancelled(format!("interrupted by signal {sig}")).into()),
        None => Ok(()),
    }
}

/// One agent call of a run.
pub(super) struct Call<'a> {
    pub run: &'a Run,
    pub project_root: &'a Path,
    pub config: &'a Config,
    pub base: &'a AgentSpec,
    pub work_dir: &'a Path,
    /// `code`, or `review`: picks the named agent and the model.
    pub phase: &'a str,
    pub attempt: u32,
    pub prompt: &'a str,
    pub left_usd: f64,
    pub timeout_secs: u64,
    /// The pinned knowledge files (and revisions) this call's prompt was
    /// drawn from, and the item IDs it actually included (ONBOARD
    /// TASK-007, AC-04) — traced alongside the call.
    pub knowledge_revisions: &'a [(String, u32)],
    pub knowledge_items: &'a [String],
}

/// Run the agent in the worktree, record its trace, and return what it
/// did with the cost it reported (if any). The caller records the events.
/// One agent call, as the run sees it.
pub(super) struct Called {
    pub out: spawn::SpawnOutcome,
    pub cost_usd: Option<f64>,
    /// The client's own account of an error result, if it gave one.
    pub error: Option<String>,
    /// The client stopped the agent at `--max-budget-usd`.
    pub budget_exhausted: bool,
}

impl Called {
    /// Why a call that exited non-zero failed, in the client's words when
    /// it said (an expired login reads as such, not as a bare exit code).
    pub(super) fn exit_reason(&self, who: &str) -> String {
        match &self.error {
            Some(e) => format!("{who} exited with {}: {e}", self.out.exit_code),
            None => format!("{who} exited with {}", self.out.exit_code),
        }
    }
}

pub(super) fn call_agent(c: &Call) -> Result<Called> {
    let model = model_for(c.config, c.project_root, c.phase);
    let (spec, named) = agent_spec(c.base, c.work_dir, c.left_usd, c.phase, model.as_deref());
    let out = spawn::spawn_agent_in(&spec, c.prompt, c.timeout_secs, c.work_dir)?;
    let trace = crate::trace::from_invocation(crate::trace::Invocation {
        task_id: &c.run.id,
        phase: c.phase,
        attempt: c.attempt,
        runner: RUNNER,
        command: std::iter::once(spec.command.clone())
            .chain(spec.args.iter().cloned())
            .collect(),
        expected: trace_record::expected_for(
            RUNNER,
            c.phase,
            c.work_dir,
            &named,
            model.as_deref(),
            Some(&c.config.project.language),
            c.knowledge_revisions,
            c.knowledge_items,
        ),
        stdout: &out.stdout,
        stderr: &out.stderr,
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
    });
    let result = trace.observed.as_ref().and_then(|o| o.result.as_ref());
    let cost_usd = result.and_then(|r| r.cost_usd);
    let error = result.and_then(|r| r.message.clone());
    let budget_exhausted = result.is_some_and(|r| r.subtype == BUDGET_EXHAUSTED);
    if let Err(e) = crate::trace::log::append(&super::runs_dir(c.project_root), &trace) {
        eprintln!("warning: trace not recorded: {e:#}");
    }
    Ok(Called {
        out,
        cost_usd,
        error,
        budget_exhausted,
    })
}

/// Registered Claude spec, run headless in the worktree: permission bypass,
/// the phase's named agent when the worktree has one, the phase's
/// configured model, and the budget left.
fn agent_spec(
    base: &AgentSpec,
    work_dir: &Path,
    left_usd: f64,
    phase: &str,
    model: Option<&str>,
) -> (AgentSpec, NamedAgent) {
    let mut spec = base.clone();
    let mut args = headless_args::headless_args_for_agent(RUNNER);
    args.append(&mut spec.args);
    let named = named_agent_for(RUNNER, phase, work_dir);
    args.extend(named.args());
    if let Some(model) = model {
        args.extend(model_args::model_args_for_agent(RUNNER, model));
    }
    args.push("--max-budget-usd".into());
    args.push(format!("{left_usd:.2}"));
    spec.args = args;
    (spec, named)
}

fn model_for(config: &Config, project_root: &Path, phase: &str) -> Option<String> {
    let models = crate::config::load_models_from_root(project_root);
    crate::fs::reader::agent_model_for_phase_with_models(
        &config.agents_dir(),
        RUNNER,
        phase,
        models.as_ref(),
    )
}

fn feedback_text(prev: &VerifyOutcome, output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let tail = lines[lines.len().saturating_sub(FEEDBACK_LINES)..].join("\n");
    let names = if prev.failed_names.is_empty() {
        "(no test names parsed)".to_string()
    } else {
        prev.failed_names.join(", ")
    };
    format!(
        "Failing: {names}{}\n\nLast {FEEDBACK_LINES} lines of the test output:\n\n```\n{tail}\n```",
        if prev.timed_out {
            " (the suite timed out)"
        } else {
            ""
        }
    )
}

/// Create and execute in one go (foreground `zforge run`).
pub fn run(project_root: &Path, handover_id: &str, task: &str) -> Result<(Run, RunState)> {
    let run = create(project_root, handover_id, task, None)?;
    let state = execute(project_root, &run)?;
    Ok((run, state))
}

/// Worktree path of a run, for display.
pub fn worktree_of(run: &Run) -> Result<PathBuf> {
    Ok(run.meta()?.worktree)
}

impl RunStatus {
    /// Process exit code for a finished foreground run.
    pub fn exit_code(self) -> i32 {
        match self {
            RunStatus::Verified => 0,
            _ => 1,
        }
    }
}
