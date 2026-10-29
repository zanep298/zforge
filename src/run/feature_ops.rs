//! Running a whole handover (MOC-C TASK-005; REQ-001, REQ-005, REQ-008).
//!
//! `zforge run <HANDOVER>` walks the handover's tasks in manifest order and
//! then its integration check, running up to `execution.parallel` (default
//! 3) ready tasks side by side, each in its own worktree and thread. What to do next is always
//! decided from [`FeatureState`] — the run records — never from memory of
//! an earlier invocation, so running the command again after an interruption
//! continues where it stopped:
//!
//! - a verified task is skipped; a task whose dependencies stopped is left
//!   blocked, and tasks that do not depend on it go on;
//! - a task whose latest run was interrupted (its worker died) or cancelled
//!   gets a new run (`retry_of`), with what is left of its budget; a run
//!   that failed or was blocked is a verdict and stays until the user acts —
//!   except an integration that failed on the environment
//!   ([`integrate::INFRA`]), which is run again like an interrupted one;
//! - within one invocation a task gets at most one new run, so a run the
//!   user cancels by id is not restarted behind their back;
//! - a task that has not run in this handover reuses its verified output
//!   from an earlier handover when nothing it was built from changed
//!   ([`super::reuse`]).
//!
//! Two locks keep runs from overlapping: the handover's loop lock, held for
//! the whole command, and [`claim`], taken by every run creation — here and
//! in `--task` / `--integration` — which refuses while that task already has
//! a run that has not ended.
//!
//! The loop's own bookkeeping — its pid, a background loop's launch pid and
//! log — lives in `.zforge/runs/features/<INTAKE>/<HANDOVER>/`. It says only
//! whether a loop is alive; the state is the runs'.

use super::feature::{self, FeatureState, Progress};
use super::record::{self, RunKind, RunStatus};
use super::{contract, execute, integrate, ops, reconcile, view};
use crate::lock::{self, LockError, LockGuard};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub const PID: &str = "pid";
pub const LAUNCH_PID: &str = "launch.pid";
pub const LOG: &str = "log";

/// The loop's bookkeeping directory.
pub fn dir(project_root: &Path, intake: &str, handover: &str) -> PathBuf {
    super::runs_dir(project_root)
        .join("features")
        .join(intake)
        .join(handover)
}

fn locks_dir(project_root: &Path, intake: &str) -> PathBuf {
    super::runs_dir(project_root).join(".locks").join(intake)
}

/// A run of this handover was stopped by a signal; the command stops too.
#[derive(Debug)]
pub struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("interrupted")
    }
}

impl std::error::Error for Interrupted {}

/// Hold the right to create a run of `task` (or the integration) in
/// `handover`, refusing while one has not ended. Held only around the
/// creation: the new run, `ready`, is what refuses the next claim.
pub fn claim(
    project_root: &Path,
    intake: &str,
    handover: &str,
    task: &str,
    kind: RunKind,
) -> Result<LockGuard> {
    let guard =
        lock::try_acquire(&locks_dir(project_root, intake).join(handover), task).map_err(|e| {
            match e {
                LockError::Busy { owner_pid, .. } => anyhow!(
                    "another zforge process{} is starting a run of {task} in {handover}",
                    owner_pid.map(|p| format!(" (pid {p})")).unwrap_or_default()
                ),
                LockError::Io(e) => e,
            }
        })?;
    for run in record::list(project_root)? {
        let meta = run.meta()?;
        if meta.intake == intake
            && meta.handover == handover
            && meta.kind == kind
            && meta.task == task
        {
            let state = ops::refresh(&run)?;
            if !state.status.is_final() {
                bail!(
                    "{task} already has {} {} in {handover}; wait for it or `zforge run cancel {}`",
                    run.id,
                    state.status.as_str(),
                    run.id
                );
            }
        }
    }
    Ok(guard)
}

/// What the loop does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Task {
        task: String,
        retry_of: Option<String>,
    },
    Integration {
        retry_of: Option<String>,
    },
    /// Something of this handover is running outside this command.
    Busy {
        what: String,
        run: String,
    },
    Done,
}

/// The next step for `f`. `own` are runs this invocation created (never
/// retried again); `refused` are tasks whose run could not be created.
pub fn next_step(f: &FeatureState, own: &BTreeSet<String>, refused: &BTreeSet<String>) -> Step {
    let act = |what: &str, p: &Progress| -> Option<Result<Option<String>, String>> {
        if refused.contains(what) {
            return None;
        }
        match p {
            Progress::Waiting { on } if on.is_empty() => Some(Ok(None)),
            // This loop's own run in flight: nothing to do for it now.
            Progress::Running { run } if own.contains(run) => None,
            Progress::Running { run } => Some(Err(run.clone())),
            Progress::Stopped {
                run,
                status,
                reason,
            } if !own.contains(run) && resumable(*status, reason.as_deref()) => {
                Some(Ok(Some(run.clone())))
            }
            _ => None,
        }
    };
    for t in &f.tasks {
        match act(&t.task, &t.progress) {
            Some(Ok(retry_of)) => {
                return Step::Task {
                    task: t.task.clone(),
                    retry_of,
                }
            }
            Some(Err(run)) => {
                return Step::Busy {
                    what: t.task.clone(),
                    run,
                }
            }
            None => {}
        }
    }
    match act(integrate::TASK, &f.integration) {
        Some(Ok(retry_of)) => Step::Integration { retry_of },
        Some(Err(run)) => Step::Busy {
            what: integrate::TASK.into(),
            run,
        },
        None => Step::Done,
    }
}

/// A run that stopped without a verdict on the work.
fn resumable(status: RunStatus, reason: Option<&str>) -> bool {
    match status {
        RunStatus::Cancelled => true,
        // An integration that failed on the environment was not a verdict
        // on the code either (`integrate::INFRA`).
        RunStatus::Failed => reason.is_some_and(|r| {
            r.starts_with(reconcile::INTERRUPTED) || r.starts_with(integrate::INFRA)
        }),
        _ => false,
    }
}

/// Run handover `handover_id` as far as it goes. Returns its state at the
/// end; `Err(Interrupted)` when a signal stopped it.
pub fn run_feature(project_root: &Path, handover_id: &str) -> Result<FeatureState> {
    let h = contract::load_handover(project_root, handover_id)?;
    let (intake, id) = (h.intake.clone(), h.manifest.id.clone());
    let _lock = lock::try_acquire(&locks_dir(project_root, &intake), &format!("{id}.loop"))
        .map_err(|e| match e {
            LockError::Busy { owner_pid, .. } => anyhow!(
                "{id} is already being run{}",
                owner_pid
                    .map(|p| format!(" by pid {p}"))
                    .unwrap_or_default()
            ),
            LockError::Io(e) => e,
        })?;
    let dir = dir(project_root, &intake, &id);
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    crate::fs::write_atomic(
        &dir.join(PID),
        format!("{}\n", std::process::id()).as_bytes(),
    )?;
    let result = drive(project_root, &format!("{intake}/{id}"));
    let _ = std::fs::remove_file(dir.join(PID));
    match &result {
        Ok(f) => super::notify::send(
            project_root,
            &intake,
            &id,
            super::notify::result(f),
            &super::notify::summary(f),
        ),
        Err(e) if e.is::<Interrupted>() => super::notify::send(
            project_root,
            &intake,
            &id,
            "interrupted",
            &format!("{intake}/{id} interrupted"),
        ),
        Err(e) => super::notify::send(
            project_root,
            &intake,
            &id,
            "error",
            &format!("{intake}/{id} stopped: {e:#}"),
        ),
    }
    result
}

/// A run of the loop that ended, sent back by its thread.
struct Finished {
    what: String,
    run: record::Run,
    state: Result<record::RunState>,
}

/// What starting the next step did.
enum Started {
    /// A run is going (or a task was reused): look again.
    Yes,
    /// Nothing to start now.
    Nothing(Step, Box<FeatureState>),
}

fn drive(project_root: &Path, handover: &str) -> Result<FeatureState> {
    let mut h = contract::load_handover(project_root, handover)?;
    let config = execute::load_config(project_root)?;
    // Independent ready tasks run side by side, each in its own worktree.
    let parallel = config.execution.parallel.max(1);
    let mut own = BTreeSet::new();
    let mut refused = BTreeSet::new();
    let mut stacked = BTreeSet::new();
    // What is in flight — a task, or the integration — and its run.
    let mut active: BTreeMap<String, String> = BTreeMap::new();
    let (tx, rx) = mpsc::channel::<Finished>();
    let mut failure: Option<anyhow::Error> = None;
    let mut interrupted = false;
    loop {
        if crate::process::interrupt_pending().is_some() {
            interrupted = true;
        }
        if !interrupted && failure.is_none() && active.len() < parallel {
            let mut skip = refused.clone();
            skip.extend(active.keys().cloned());
            let started = start_next(
                project_root,
                &h,
                handover,
                &mut own,
                &mut refused,
                &mut stacked,
                &skip,
                |what, run| {
                    active.insert(what.clone(), run.id.clone());
                    spawn_run(project_root, what, run, tx.clone());
                },
            )?;
            match started {
                Started::Yes => continue,
                Started::Nothing(Step::Done, f) if active.is_empty() => return Ok(*f),
                Started::Nothing(Step::Busy { what, run }, _) if active.is_empty() => bail!(
                    "{what} is being run by {run} outside this command; wait for it or `zforge run cancel {run}`"
                ),
                Started::Nothing(..) => {}
            }
        }
        if active.is_empty() {
            if let Some(e) = failure {
                return Err(e);
            }
            if interrupted {
                return Err(Interrupted.into());
            }
            // Nothing in flight and nothing to start: look again.
            continue;
        }
        let done = rx.recv().context("a run's thread ended without a word")?;
        active.remove(&done.what);
        match done.state {
            Ok(state) => {
                eprintln!(
                    "{} {} {}{}",
                    if state.status == RunStatus::Verified {
                        "✓"
                    } else {
                        "✗"
                    },
                    done.run.id,
                    state.status.as_str(),
                    state
                        .reason
                        .as_deref()
                        .and_then(|r| r.lines().next())
                        .map(|r| format!(" — {r}"))
                        .unwrap_or_default()
                );
                if state.status == RunStatus::Verified && done.what != integrate::TASK {
                    let c = super::added::collect(
                        project_root,
                        &h,
                        &done.run,
                        &done.what,
                        config.execution.max_added_tasks,
                    )
                    .unwrap_or_else(|e| {
                        eprintln!("✗ tasks added by {}: {e:#}", done.run.id);
                        super::added::Collected::default()
                    });
                    for a in &c.added {
                        eprintln!("+ {} added by {} ({})", a.task, a.by_run, a.from_task);
                    }
                    for (file, why) in &c.refused {
                        eprintln!("✗ task {file} from {} not added: {why}", done.run.id);
                    }
                    if !c.added.is_empty() {
                        match contract::load_handover(project_root, handover) {
                            Ok(new) => h = new,
                            Err(e) => {
                                failure.get_or_insert(e);
                            }
                        }
                    }
                }
                if state.status == RunStatus::Cancelled
                    && state
                        .reason
                        .as_deref()
                        .is_some_and(|r| r.contains("signal"))
                {
                    interrupted = true;
                }
            }
            Err(e) => {
                eprintln!("✗ {}: {e:#}", done.run.id);
                failure.get_or_insert(e);
            }
        }
    }
}

/// Start the next step, if there is one now: reuse, a stacked run, a new
/// run or a retry. `skip` are tasks not to start (refused, in flight);
/// `go` gets each created run.
#[allow(clippy::too_many_arguments)]
fn start_next(
    project_root: &Path,
    h: &contract::Handover,
    handover: &str,
    own: &mut BTreeSet<String>,
    refused: &mut BTreeSet<String>,
    stacked: &mut BTreeSet<String>,
    skip: &BTreeSet<String>,
    mut go: impl FnMut(&String, record::Run),
) -> Result<Started> {
    let f = feature::load(project_root, handover)?;
    let step = next_step(&f, own, skip);
    let (what, retry_of, created) = match stack(project_root, h, handover, &f, &step, stacked)? {
        Some((task, created)) => (task, None, created),
        None => match step {
            Step::Task {
                ref task,
                retry_of: None,
            } if reuse(project_root, h, task)? => return Ok(Started::Yes),
            Step::Task { task, retry_of } => {
                let r = execute::create(project_root, handover, &task, retry_of.as_deref());
                (task, retry_of, r)
            }
            Step::Integration { retry_of } => {
                let r = integrate::create(project_root, handover, retry_of.as_deref());
                (integrate::TASK.to_string(), retry_of, r)
            }
            other => return Ok(Started::Nothing(other, Box::new(f))),
        },
    };
    match created {
        Ok(run) => {
            own.insert(run.id.clone());
            eprintln!(
                "▶ {} — {what}{}",
                run.id,
                retry_of
                    .map(|r| format!(" (retries {r})"))
                    .unwrap_or_default()
            );
            go(&what, run);
        }
        Err(e) => {
            eprintln!("✗ {what}: {e:#}");
            refused.insert(what);
        }
    }
    Ok(Started::Yes)
}

/// Carry out `run` on its own thread, recording its child process groups in
/// its own directory, and send back how it ended.
fn spawn_run(project_root: &Path, what: &str, run: record::Run, tx: mpsc::Sender<Finished>) {
    let root = project_root.to_path_buf();
    let what = what.to_string();
    std::thread::spawn(move || {
        crate::process::set_thread_child_pgids_file(Some(crate::process::child_pgids_file(
            &run.dir,
        )));
        let state = execute::execute(&root, &run).and_then(|state| {
            view::write(&root, &run, &state)?;
            Ok(state)
        });
        let _ = tx.send(Finished { what, run, state });
    });
}

/// Before a step merges verified outputs — the integration's leaves, or a
/// task's dependencies — check they merge. When one conflicts with an
/// earlier one, record a run that does the later task again on top of the
/// earlier outputs (`execute::create_stacked`), so its new output contains
/// them and the merge goes through; the agent does the reconciling and the
/// test command checks it. At most once per task per invocation, and only
/// for a task no verified task has built on yet; otherwise the step runs and
/// fails on the conflict as before.
fn stack(
    project_root: &Path,
    h: &contract::Handover,
    handover: &str,
    f: &FeatureState,
    step: &Step,
    stacked: &mut BTreeSet<String>,
) -> Result<Option<(String, Result<record::Run>)>> {
    let sources = match step {
        Step::Integration { retry_of: None } => integrate::leaf_outputs(project_root, h).ok(),
        Step::Task {
            task,
            retry_of: None,
        } => {
            let deps = h.depends_on(task)?;
            super::start::plan(project_root, &h.intake, &h.manifest.id, task, &deps)
                .ok()
                .flatten()
                .map(|s| s.from)
        }
        _ => None,
    };
    let Some(sources) = sources.filter(|s| s.len() > 1) else {
        return Ok(None);
    };
    let Some(c) = super::start::conflicts(project_root, &sources)? else {
        return Ok(None);
    };
    let later = &c.later.task;
    let built_on = f.tasks.iter().any(|t| match &t.progress {
        Progress::Verified { from, .. } => from.contains(&c.later),
        _ => false,
    });
    if built_on || !stacked.insert(later.clone()) {
        return Ok(None);
    }
    let onto: Vec<&str> = c.earlier.iter().map(|e| e.task.as_str()).collect();
    eprintln!(
        "↻ {later}'s output does not merge with {}'s ({}): running {later} again on top of it",
        onto.join(", "),
        c.files.join(", ")
    );
    let created = execute::create_stacked(project_root, handover, &c);
    Ok(Some((later.clone(), created)))
}

/// Reuse `task`'s verified output from another handover when nothing it
/// was built from changed (TASK-006). True when it was reused.
fn reuse(project_root: &Path, h: &contract::Handover, task: &str) -> Result<bool> {
    let mut runs = Vec::new();
    for run in record::list(project_root)? {
        let meta = run.meta()?;
        if meta.intake == h.intake {
            let state = run.state()?;
            runs.push((meta, state));
        }
    }
    let Some(from) = super::reuse::find(project_root, h, task, &runs)? else {
        return Ok(false);
    };
    let run = super::reuse::record(project_root, h, task, &from)?;
    let state = run.state()?;
    view::write(project_root, &run, &state)?;
    eprintln!(
        "↺ {} — {task} reuses {} of {}",
        run.id, from.0.id, from.0.handover
    );
    Ok(true)
}

/// The pid of a live loop for this handover: the one it recorded, or a
/// background loop still starting.
pub fn loop_pid(dir: &Path) -> Option<u32> {
    [PID, LAUNCH_PID].iter().find_map(|f| {
        let pid: u32 = std::fs::read_to_string(dir.join(f))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        crate::process::pid_alive(pid).then_some(pid)
    })
}

/// Start the loop for `handover_id` in the background. Returns the
/// qualified handover id and the worker's pid.
pub fn spawn_async(project_root: &Path, handover_id: &str) -> Result<(String, u32)> {
    use std::process::{Command, Stdio};
    let h = contract::load_handover(project_root, handover_id)?;
    let (intake, id) = (h.intake.as_str(), h.manifest.id.as_str());
    let dir = dir(project_root, intake, id);
    if let Some(pid) = loop_pid(&dir) {
        bail!("{id} is already being run by pid {pid}");
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG))
        .with_context(|| format!("open {}/{LOG}", dir.display()))?;
    let err = log.try_clone()?;
    let exe = match std::env::var_os("ZFORGE_WORKER_BIN") {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe().context("locate zforge binary")?,
    };
    let qualified = format!("{intake}/{id}");
    let mut cmd = Command::new(exe);
    cmd.args(["run-worker", "--handover", &qualified])
        .current_dir(project_root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd
        .spawn()
        .with_context(|| format!("start the worker for {id}"))?;
    let pid = child.id();
    crate::fs::write_atomic(&dir.join(LAUNCH_PID), format!("{pid}\n").as_bytes())?;
    Ok((qualified, pid))
}

/// Body of the hidden `zforge run-worker --handover <H>`.
pub fn worker(project_root: &Path, handover_id: &str) -> Result<FeatureState> {
    crate::process::catch_interrupts();
    let f = run_feature(project_root, handover_id)?;
    eprint!("{}", view::feature(&f));
    Ok(f)
}

/// Stop the handover's loop and every run of it that has not ended.
pub fn cancel(project_root: &Path, handover_id: &str) -> Result<FeatureState> {
    let h = contract::load_handover(project_root, handover_id)?;
    let (intake, id) = (h.intake.as_str(), h.manifest.id.as_str());
    let mut stopped = false;
    if let Some(pid) = loop_pid(&dir(project_root, intake, id)) {
        stop_loop(pid);
        stopped = true;
    }
    for run in record::list(project_root)? {
        let meta = run.meta()?;
        if meta.intake == intake && meta.handover == id && !ops::refresh(&run)?.status.is_final() {
            ops::cancel(project_root, &run)?;
            stopped = true;
        }
    }
    if !stopped {
        bail!("nothing of {id} is running");
    }
    feature::load(project_root, &format!("{intake}/{id}"))
}

/// Ask the loop to stop — its handler stops the current run's agent and
/// tests and records the run cancelled — and wait for it to exit.
fn stop_loop(pid: u32) {
    #[cfg(unix)]
    {
        // SAFETY: plain kill(2) on a pid the loop recorded; ESRCH is harmless.
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        let start = std::time::Instant::now();
        while start.elapsed() < crate::process::CANCEL_GRACE {
            if !crate::process::pid_alive(pid) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // SAFETY: as above.
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::feature::TaskProgress;

    fn f(tasks: Vec<(&str, Progress)>, integration: Progress) -> FeatureState {
        FeatureState {
            intake: "F".into(),
            handover: "HANDOVER-001".into(),
            tasks: tasks
                .into_iter()
                .map(|(t, progress)| TaskProgress {
                    task: t.into(),
                    progress,
                })
                .collect(),
            integration,
        }
    }

    fn ready() -> Progress {
        Progress::Waiting { on: vec![] }
    }

    fn verified(run: &str) -> Progress {
        Progress::Verified {
            run: run.into(),
            commit: Some("c".into()),
            from: vec![],
            outdated: vec![],
            reused_from: None,
        }
    }

    fn stopped(run: &str, status: RunStatus, reason: &str) -> Progress {
        Progress::Stopped {
            run: run.into(),
            status,
            reason: Some(reason.into()),
        }
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn task(t: &str, retry_of: Option<&str>) -> Step {
        Step::Task {
            task: t.into(),
            retry_of: retry_of.map(String::from),
        }
    }

    #[test]
    fn tasks_go_in_order_then_the_integration() {
        let s = f(
            vec![("A", verified("RUN-001")), ("B", ready())],
            Progress::Waiting {
                on: vec!["B".into()],
            },
        );
        assert_eq!(next_step(&s, &none(), &none()), task("B", None));

        let s = f(vec![("A", verified("RUN-001"))], ready());
        assert_eq!(
            next_step(&s, &none(), &none()),
            Step::Integration { retry_of: None }
        );

        let s = f(vec![("A", verified("RUN-001"))], verified("RUN-002"));
        assert_eq!(next_step(&s, &none(), &none()), Step::Done);
    }

    /// AC-02: a blocked task and what depends on it are passed over; an
    /// independent task still runs; nothing else is left.
    #[test]
    fn verdicts_stay_and_independent_work_goes_on() {
        let s = f(
            vec![
                ("A", stopped("RUN-001", RunStatus::Blocked, "budget")),
                (
                    "B",
                    Progress::Blocked {
                        by: vec!["A".into()],
                    },
                ),
                ("D", ready()),
            ],
            Progress::Blocked {
                by: vec!["A".into()],
            },
        );
        assert_eq!(next_step(&s, &none(), &none()), task("D", None));
        let s = f(
            vec![
                (
                    "A",
                    stopped("RUN-001", RunStatus::Failed, "agent exited with 1"),
                ),
                ("D", verified("RUN-002")),
            ],
            Progress::Blocked {
                by: vec!["A".into()],
            },
        );
        assert_eq!(next_step(&s, &none(), &none()), Step::Done);
    }

    /// AC-03: interrupted and cancelled runs are resumed, once.
    #[test]
    fn interrupted_and_cancelled_runs_are_resumed_once() {
        let s = f(
            vec![(
                "B",
                stopped(
                    "RUN-002",
                    RunStatus::Failed,
                    "interrupted (worker 42 is gone)",
                ),
            )],
            Progress::Blocked {
                by: vec!["B".into()],
            },
        );
        assert_eq!(next_step(&s, &none(), &none()), task("B", Some("RUN-002")));
        let own = BTreeSet::from(["RUN-002".to_string()]);
        assert_eq!(next_step(&s, &own, &none()), Step::Done);

        let s = f(
            vec![(
                "B",
                stopped("RUN-002", RunStatus::Cancelled, "interrupted by signal 2"),
            )],
            ready(),
        );
        assert_eq!(next_step(&s, &none(), &none()), task("B", Some("RUN-002")));
    }

    /// An integration that failed on the environment is run again on the
    /// next invocation, once; one that failed its checks is a verdict.
    #[test]
    fn an_integration_failed_on_the_environment_is_resumed() {
        let s = f(
            vec![("A", verified("RUN-001"))],
            stopped(
                "RUN-002",
                RunStatus::Failed,
                "infra: integration check `go test ./test/...` failed twice on the environment",
            ),
        );
        assert_eq!(
            next_step(&s, &none(), &none()),
            Step::Integration {
                retry_of: Some("RUN-002".into())
            }
        );
        let own = BTreeSet::from(["RUN-002".to_string()]);
        assert_eq!(next_step(&s, &own, &none()), Step::Done);

        let s = f(
            vec![("A", verified("RUN-001"))],
            stopped(
                "RUN-002",
                RunStatus::Failed,
                "integration check `go test ./test/...` failed (exit 1):\nconnection refused",
            ),
        );
        assert_eq!(next_step(&s, &none(), &none()), Step::Done);
    }

    #[test]
    fn a_refused_task_is_passed_over() {
        let s = f(vec![("A", ready()), ("D", ready())], ready());
        let refused = BTreeSet::from(["A".to_string()]);
        assert_eq!(next_step(&s, &none(), &refused), task("D", None));
        let refused = BTreeSet::from(["A".to_string(), "D".into(), "integration".into()]);
        assert_eq!(next_step(&s, &none(), &refused), Step::Done);
    }

    #[test]
    fn work_running_elsewhere_stops_the_loop() {
        let s = f(
            vec![(
                "A",
                Progress::Running {
                    run: "RUN-009".into(),
                },
            )],
            ready(),
        );
        assert_eq!(
            next_step(&s, &none(), &none()),
            Step::Busy {
                what: "A".into(),
                run: "RUN-009".into()
            }
        );
    }
}
