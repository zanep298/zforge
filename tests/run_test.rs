#![cfg(unix)]
//! Mốc B `zforge run` end to end (MOC-B TASK-004).
//!
//! The project, the stub agent and the helpers are in
//! `support/run_project.rs`, shared with `feature_run_test.rs`.

#[path = "support/run_project.rs"]
mod run_project;

use run_project::*;
use std::path::Path;
use std::time::{Duration, Instant};

/// AC-01 and AC-04.
#[test]
fn a_run_fixes_the_task_in_its_worktree_and_is_verified() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());
    let status_before = p.git(&["status", "--porcelain"]);

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("RUN-001 verified"));

    let worktree = p.root.join(".zforge/worktrees/RUN-001");
    let last = p.last("RUN-001");
    assert_eq!(last["event"], "verified");
    assert!(last["candidate"].as_str().is_some());
    assert_eq!(p.count("RUN-001", "attempt"), 1);
    let attempt = p
        .events("RUN-001")
        .into_iter()
        .find(|e| e["event"] == "attempt")
        .unwrap();
    assert!((attempt["cost_usd"].as_f64().unwrap() - 0.2003).abs() < 0.001);

    // The work happened in the worktree, not in the user's checkout; the
    // verified run's worktree is gone, its branch holds the work.
    assert!(!worktree.exists(), "a verified run releases its worktree");
    assert!(p.git(&["worktree", "list"]).lines().count() == 1);
    assert_eq!(p.git(&["show", "zforge/TASK-001/RUN-001:lib.sh"]), FIX);
    assert_eq!(std::fs::read_to_string(p.root.join("lib.sh")).unwrap(), BUG);
    assert_eq!(
        std::fs::read_to_string(p.marks.join("cwd")).unwrap().trim(),
        worktree.display().to_string()
    );
    assert_eq!(
        p.git(&["status", "--porcelain"]),
        status_before,
        "checkout unchanged"
    );
    assert_eq!(p.git(&["branch", "--show-current"]).trim(), "main");
    assert!(p
        .git(&["branch", "--list", "zforge/TASK-001/RUN-001"])
        .contains("RUN-001"));

    // AC-04: the agent ran headless in the worktree, its cost not limited.
    let args = std::fs::read_to_string(p.marks.join("args")).unwrap();
    assert!(!args.contains("--max-budget-usd"), "{args}");
    assert!(args.contains("--dangerously-skip-permissions"), "{args}");
    let trace: serde_json::Value = serde_json::from_str(
        std::fs::read_to_string(p.run_dir("RUN-001").join("trace.jsonl"))
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!(trace["command"]
        .to_string()
        .contains("--dangerously-skip-permissions"));
}

/// MOC-C TASK-001 AC-01 and AC-03: the tested tree is sealed as the run's
/// output — a commit on its branch — and a later commit to the branch does
/// not change what the run verified.
#[test]
fn a_verified_run_seals_the_tested_tree_as_its_output() {
    let p = Project::new(3.0, 3);
    // The test looks at the worktree after the run.
    p.keep_worktrees();
    // The stub leaves its fix uncommitted.
    p.stub(&fix_and_report());

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));

    let worktree = p.root.join(".zforge/worktrees/RUN-001");
    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    let commit = verified["commit"]
        .as_str()
        .expect("verified carries its output");
    let branch = "zforge/TASK-001/RUN-001";
    assert_eq!(p.git(&["rev-parse", branch]).trim(), commit);
    assert_eq!(p.git(&["show", &format!("{commit}:lib.sh")]), FIX);
    assert_eq!(
        p.git(&["log", "-1", "--format=%an|%s", commit]).trim(),
        "zforge|zforge: output of RUN-001 (TASK-001)"
    );
    // The output is the tree the tests ran on.
    assert!(p
        .git(&[
            "-C",
            &worktree.display().to_string(),
            "status",
            "--porcelain"
        ])
        .is_empty());
    assert_eq!(
        zforge::evidence::fingerprint(&worktree).hash(),
        verified["candidate"].as_str()
    );

    let status = p.zforge(&["run", "status", "RUN-001", "--json"]);
    let state: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(state["state"]["output"], commit);

    // Whatever lands on the branch afterwards is not the output.
    std::fs::write(worktree.join("later.txt"), "after the run\n").unwrap();
    let wt = worktree.display().to_string();
    p.git(&["-C", &wt, "add", "-A"]);
    p.git(&[
        "-C",
        &wt,
        "-c",
        "user.email=u@u",
        "-c",
        "user.name=u",
        "commit",
        "-qm",
        "later",
    ]);
    assert_ne!(p.git(&["rev-parse", branch]).trim(), commit);
    let status = p.zforge(&["run", "status", "RUN-001", "--json"]);
    let state: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(state["state"]["output"], commit);
}

/// MOC-C TASK-002 AC-01 and AC-05: a dependent task starts from its
/// dependency's sealed output. TASK-002's agent changes no code (it leaves
/// a note), so its tests pass only because TASK-001's fix is where it
/// starts.
#[test]
fn a_dependent_task_starts_from_its_dependencys_output() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let output = status_json(&p, "RUN-001")["state"]["output"]
        .as_str()
        .unwrap()
        .to_string();

    p.stub(&format!("echo work > notes.txt\ncat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert!(out.status.success(), "{}", err(&out));

    let meta = &status_json(&p, "RUN-002")["meta"];
    assert_eq!(meta["start"]["commit"], output.as_str());
    assert_eq!(
        meta["start"]["from"],
        serde_json::json!([{"task": "TASK-001", "run": "RUN-001", "commit": output}])
    );
    assert_eq!(p.last("RUN-002")["event"], "verified");
    assert_eq!(p.git(&["show", "zforge/TASK-002/RUN-002:lib.sh"]), FIX);
    // Its branch continues from TASK-001's output.
    p.git(&[
        "merge-base",
        "--is-ancestor",
        &output,
        "zforge/TASK-002/RUN-002",
    ]);

    // AC-05: a task without dependencies records no start.
    assert!(status_json(&p, "RUN-001")["meta"].get("start").is_none());
    let yaml = std::fs::read_to_string(p.run_dir("RUN-001").join("run.yaml")).unwrap();
    assert!(!yaml.contains("start"), "{yaml}");
}

/// MOC-C TASK-002 AC-02: a dependency that ran but was not verified.
#[test]
fn a_dependency_that_failed_refuses_the_task() {
    let p = Project::new(3.0, 1);
    p.stub(&format!("cat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert!(!out.status.success());
    assert!(
        err(&out).contains(
            "TASK-002 depends on TASK-001, which has no verified run in HANDOVER-001 (latest: RUN-001 failed)"
        ),
        "{}",
        err(&out)
    );
    assert!(!p.run_dir("RUN-002").exists());
}

/// AC-02.
#[test]
fn a_run_that_never_passes_fails_after_its_verifications() {
    let p = Project::new(5.0, 2);
    p.stub(&format!("cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let last = p.last("RUN-001");
    assert_eq!(last["event"], "failed");
    assert!(
        last["reason"]
            .as_str()
            .unwrap()
            .contains("verifier budget exhausted"),
        "{last}"
    );
    assert_eq!(p.count("RUN-001", "verify_started"), 2);
    assert_eq!(p.count("RUN-001", "verify_failed"), 2);
    assert_eq!(p.count("RUN-001", "attempt"), 2);
    assert!(
        p.root.join(".zforge/worktrees/RUN-001").is_dir(),
        "kept for inspection"
    );
}

/// A run is not limited by cost: a budget left in the config is ignored,
/// every attempt runs, and what each call reported is recorded.
#[test]
fn a_run_is_not_limited_by_cost() {
    let p = Project::new(0.3, 3);
    p.stub(&format!("cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());
    assert_eq!(p.last("RUN-001")["event"], "failed");
    assert_eq!(p.count("RUN-001", "attempt"), 3, "every attempt ran");
    let args = std::fs::read_to_string(p.marks.join("args")).unwrap();
    assert!(!args.contains("--max-budget-usd"), "{args}");
    let cost = status_json(&p, "RUN-001")["state"]["cost_usd"]
        .as_f64()
        .unwrap();
    assert!((cost - 3.0 * 0.2003).abs() < 0.001, "{cost}");

    // Another run of the task is not refused either.
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(p.run_dir("RUN-002").exists(), "{}", err(&out));
}

/// Foreground Ctrl-C: the agent is stopped and the run recorded cancelled.
#[test]
fn an_interrupted_foreground_run_is_recorded_as_cancelled() {
    let p = Project::new(3.0, 3);
    p.stub("sleep 30");
    let child = p
        .cmd(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !p.marks.join("cwd").exists() {
        assert!(Instant::now() < deadline, "agent never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: signalling a child we spawned.
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let out = child.wait_with_output().unwrap();

    assert_eq!(out.status.code(), Some(130), "{}", err(&out));
    let last = p.last("RUN-001");
    assert_eq!(last["event"], "cancelled");
    assert!(last["reason"].as_str().unwrap().contains("signal 2"));
}

/// Refusals before anything is created: dependent task, unknown runner.
#[test]
fn refusals_create_no_run() {
    let p = Project::new(3.0, 3);
    p.stub(&format!("cat {FIXTURE}"));
    // MOC-C TASK-002 AC-02: a dependency without output refuses the task.
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert!(!out.status.success());
    assert!(
        err(&out).contains("TASK-002 depends on TASK-001, which has not run in HANDOVER-001"),
        "{}",
        err(&out)
    );
    assert!(!p.root.join(".zforge/runs").join("RUN-001").exists());

    std::fs::write(p.home.join("registry.yaml"), "agents: {}\n").unwrap();
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let last = p.last("RUN-001");
    assert_eq!(last["event"], "failed");
    assert!(
        last["reason"]
            .as_str()
            .unwrap()
            .contains("leaf tasks run on Claude"),
        "{last}"
    );
    assert!(!Path::new(&p.root.join(".zforge/worktrees/RUN-001")).exists());
}

// ─── TASK-005: status, list, background, cancel, retry, clean ───────────────

/// AC-01: what `run status` and `run list` show.
#[test]
fn status_and_list_show_the_run() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());

    let out = p.zforge(&["run", "status", "RUN-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    for want in [
        "RUN-001 — TASK-001 of F/HANDOVER-001: verified",
        "branch zforge/TASK-001/RUN-001",
        "  spent $0.20; 1 attempt(s), 1 verification(s)",
        "attempt 1 started\n",
        "attempt 1 finished, exit 0, $0.20",
        "verified — candidate",
        "agent calls",
        "code · attempt 1 · claude",
    ] {
        assert!(text.contains(want), "missing {want:?} in:\n{text}");
    }
    let v: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["run", "status", "RUN-001", "--json"]).stdout).unwrap();
    assert_eq!(v["state"]["status"], "verified");
    assert_eq!(v["traces"].as_array().unwrap().len(), 1);
    assert!(p.run_dir("RUN-001").join("result.md").is_file());
    assert!(p.run_dir("RUN-001").join("progress.md").is_file());

    let list = String::from_utf8_lossy(
        &p.zforge(&["run", "list", "--handover", "HANDOVER-001"])
            .stdout,
    )
    .into_owned();
    assert!(
        list.contains("RUN-001") && list.contains("verified"),
        "{list}"
    );
    let none = String::from_utf8_lossy(
        &p.zforge(&["run", "list", "--handover", "HANDOVER-009"])
            .stdout,
    )
    .into_owned();
    assert!(none.contains("no runs yet"), "{none}");
}

/// AC-02: a background run whose worker dies is interrupted; retry makes a
/// new run with what is left of the budget.
#[test]
fn a_dead_background_worker_is_interrupted_and_retry_starts_over() {
    let p = Project::new(3.0, 3);
    p.stub(&slow_suite(&p.marks));
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--async"]);
    assert!(out.status.success(), "{}", err(&out));
    p.wait_for("RUN-001", "verify_started");
    let test_pid = p.pid_file("test.pid");
    p.wait_for_recorded_child("RUN-001");

    let worker: i32 = std::fs::read_to_string(p.run_dir("RUN-001").join("launch.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: killing the worker we started; SIGKILL cannot be caught.
    unsafe { libc::kill(worker, libc::SIGKILL) };
    assert!(dies_within(worker, Duration::from_secs(5)));

    let v: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["run", "status", "RUN-001", "--json"]).stdout).unwrap();
    assert_eq!(v["state"]["status"], "failed");
    assert!(v["state"]["reason"]
        .as_str()
        .unwrap()
        .starts_with("interrupted"));
    // Recording the interruption also stops what the dead worker left
    // running — its test suite here, an agent still spending money there.
    assert!(
        dies_within(test_pid, Duration::from_secs(10)),
        "the dead worker's test process was left running"
    );
    assert!(
        p.zforge(&["run", "cancel", "RUN-001"]).status.code() != Some(0),
        "already final"
    );

    let out = p.zforge(&["run", "retry", "RUN-001", "--async"]);
    assert!(out.status.success(), "{}", err(&out));
    let meta: serde_yaml::Value = serde_yaml::from_str(
        &std::fs::read_to_string(p.run_dir("RUN-002").join("run.yaml")).unwrap(),
    )
    .unwrap();
    assert_eq!(meta["retry_of"], "RUN-001");
    assert!(meta.get("budget_usd").is_none(), "{meta:?}");
    p.wait_for("RUN-002", "started");
    assert!(p.zforge(&["run", "cancel", "RUN-002"]).status.success());
}

/// AC-03: cancelling a background run stops its test process and records it.
#[test]
fn cancel_stops_a_background_run_while_it_verifies() {
    let p = Project::new(3.0, 3);
    p.stub(&slow_suite(&p.marks));
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--async"])
        .status
        .success());
    p.wait_for("RUN-001", "verify_started");
    let test_pid = p.pid_file("test.pid");
    p.wait_for_recorded_child("RUN-001");

    let out = p.zforge(&["run", "cancel", "RUN-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        dies_within(test_pid, Duration::from_secs(10)),
        "test process survived the cancel"
    );
    assert_eq!(p.last("RUN-001")["event"], "cancelled");
}

/// AC-03: cancelling while the agent runs stops the agent.
#[test]
fn cancel_stops_a_background_run_while_the_agent_works() {
    let p = Project::new(3.0, 3);
    p.stub(&format!(
        "echo $$ > {}/agent.pid\nsleep 30",
        p.marks.display()
    ));
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--async"])
        .status
        .success());
    let agent = p.pid_file("agent.pid");

    let out = p.zforge(&["run", "cancel", "RUN-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        dies_within(agent, Duration::from_secs(10)),
        "agent survived the cancel"
    );
    let state: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["run", "status", "RUN-001", "--json"]).stdout).unwrap();
    assert_eq!(state["state"]["status"], "cancelled");
    assert_eq!(
        state["state"]["cost_usd"], 0.0,
        "a call killed in flight reported no cost"
    );
}

/// AC-04: clean refuses a live run, and keeps the branch — with the
/// worktree's uncommitted work committed to it.
#[test]
fn clean_removes_a_finished_worktree_and_keeps_the_work() {
    let p = Project::new(3.0, 3);
    p.stub(&slow_suite(&p.marks));
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--async"])
        .status
        .success());
    p.wait_for("RUN-001", "verify_started");

    let out = p.zforge(&["run", "clean", "RUN-001"]);
    assert!(!out.status.success());
    assert!(err(&out).contains("still verifying"), "{}", err(&out));

    assert!(p.zforge(&["run", "cancel", "RUN-001"]).status.success());
    let out = p.zforge(&["run", "clean", "RUN-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("uncommitted work saved"));
    assert!(!p.root.join(".zforge/worktrees/RUN-001").exists());
    let log = p.git(&["log", "--format=%s", "-1", "zforge/TASK-001/RUN-001"]);
    assert!(log.contains("zforge: uncommitted work of RUN-001"), "{log}");
    let saved = p.git(&["show", "zforge/TASK-001/RUN-001:test.sh"]);
    assert!(
        saved.contains("sleep 30"),
        "the agent's change is on the branch"
    );

    let out = p.zforge(&["run", "clean", "RUN-001"]);
    assert!(err(&out).contains("already cleaned"), "{}", err(&out));
}

// ─── Worktree housekeeping ──────────────────────────────────────────────────

/// Two independent tasks, one verification per run.
fn housekeeping_project() -> Project {
    Project::with(3.0, 1, &[("TASK-001", ""), ("TASK-002", "")], "sh test.sh")
}

/// A verified run releases its worktree and keeps its branch; a failed one
/// keeps both, for inspection.
#[test]
fn a_verified_run_releases_its_worktree_and_a_failed_one_keeps_it() {
    let p = housekeeping_project();
    p.stub(&fix_and_report());
    let output = verify_task(&p, "TASK-001");
    assert!(!p.worktree("RUN-001").exists());
    assert_eq!(
        p.git(&["rev-parse", "zforge/TASK-001/RUN-001"]).trim(),
        output
    );
    assert!(
        !p.git(&["worktree", "list"]).contains("RUN-001"),
        "git forgot the worktree"
    );
    let status = p.zforge(&["run", "status", "RUN-001"]);
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("(removed; the branch keeps the work)"),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );

    p.stub(&format!("cat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert!(!out.status.success());
    assert_eq!(p.last("RUN-002")["event"], "failed");
    assert!(p.worktree("RUN-002").is_dir(), "kept for inspection");
    assert!(String::from_utf8_lossy(&out.stdout).contains("worktree kept at"));
}

/// `execution.keep_worktrees: true` keeps the old behaviour.
#[test]
fn keep_worktrees_keeps_a_verified_runs_worktree() {
    let p = housekeeping_project();
    p.keep_worktrees();
    p.stub(&fix_and_report());
    verify_task(&p, "TASK-001");
    assert_eq!(
        std::fs::read_to_string(p.worktree("RUN-001").join("lib.sh")).unwrap(),
        FIX
    );
}

/// `clean --all` removes every finished run's worktree (`--verified`: only
/// the verified ones), never one in progress, and keeps every branch.
#[test]
fn clean_all_removes_every_finished_worktree() {
    let p = housekeeping_project();
    p.keep_worktrees();
    p.stub(&fix_and_report());
    verify_task(&p, "TASK-001"); // RUN-001 verified, worktree kept
    p.stub(&format!("cat {FIXTURE}"));
    assert!(!p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-002"])
        .status
        .success()); // RUN-002 failed
                     // RUN-003: created, not started, with a worktree.
    let pending = zforge::run::execute::create(&p.root, "HANDOVER-001", "TASK-002", None).unwrap();
    assert_eq!(pending.id, "RUN-003");
    let baseline = p.git(&["rev-parse", "HEAD"]);
    zforge::run::worktree::create(&p.root, "RUN-003", "TASK-002", baseline.trim()).unwrap();

    let out = p.zforge(&["run", "clean", "--all", "--verified"]);
    assert!(out.status.success(), "{}", err(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("RUN-001 worktree removed"), "{stdout}");
    assert!(stdout.contains("1 worktree(s) removed"), "{stdout}");
    assert!(!p.worktree("RUN-001").exists());
    assert!(p.worktree("RUN-002").exists());

    let out = p.zforge(&["run", "clean", "--all"]);
    assert!(out.status.success(), "{}", err(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("RUN-002 worktree removed"), "{stdout}");
    assert!(stdout.contains("1 worktree(s) removed"), "{stdout}");
    assert!(!p.worktree("RUN-002").exists());
    assert!(
        p.worktree("RUN-003").exists(),
        "a run in progress is untouched"
    );
    assert_eq!(
        p.run_branches(),
        [
            "zforge/TASK-001/RUN-001",
            "zforge/TASK-002/RUN-002",
            "zforge/TASK-002/RUN-003"
        ]
    );

    let out = p.zforge(&["run", "clean"]);
    assert!(!out.status.success(), "a run or --all is required");
}

/// `prune-branches` deletes only branches of finished runs that hold no
/// worktree and are already in the baseline.
#[test]
fn prune_branches_deletes_only_merged_branches_of_finished_runs() {
    let p = housekeeping_project();
    p.stub(&fix_and_report());
    verify_task(&p, "TASK-001"); // RUN-001 verified, worktree released
    verify_task(&p, "TASK-002"); // RUN-002 verified, not merged
    merge_into_main(&p, &["--ff-only", "zforge/TASK-001/RUN-001"]);
    p.stub(&format!("cat {FIXTURE}"));
    // RUN-003 fails: its branch is at the baseline (so merged) but it keeps
    // its worktree.
    let _ = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert_eq!(p.last("RUN-003")["event"], "failed");
    // RUN-004: not started, its branch left behind without a worktree.
    zforge::run::execute::create(&p.root, "HANDOVER-001", "TASK-002", None).unwrap();
    let baseline = p.git(&["rev-parse", "HEAD~1"]);
    let wt =
        zforge::run::worktree::create(&p.root, "RUN-004", "TASK-002", baseline.trim()).unwrap();
    zforge::run::worktree::remove(&p.root, &wt, false).unwrap();
    // A branch no run records.
    p.git(&["branch", "zforge/mine", "main"]);

    let out = p.zforge(&["run", "prune-branches", "--dry-run"]);
    assert!(out.status.success(), "{}", err(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("would delete zforge/TASK-001/RUN-001"),
        "{stdout}"
    );
    assert!(stdout.contains("1 branch(es) would be deleted"), "{stdout}");
    assert_eq!(p.run_branches().len(), 5, "a dry run deletes nothing");

    let out = p.zforge(&["run", "prune-branches"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(
        p.run_branches(),
        [
            "zforge/TASK-001/RUN-003",
            "zforge/TASK-002/RUN-002",
            "zforge/TASK-002/RUN-004",
            "zforge/mine"
        ]
    );
    // The verified output stays reachable from main.
    assert!(p.git(&["show", "main:lib.sh"]) == FIX);

    // Cleaned, the failed run's branch goes too.
    assert!(p.zforge(&["run", "clean", "RUN-003"]).status.success());
    assert!(p.zforge(&["run", "prune-branches"]).status.success());
    assert!(!p
        .run_branches()
        .contains(&"zforge/TASK-001/RUN-003".to_string()));
}

// ─── TASK-006: the contract must change ─────────────────────────────────────

/// AC-01, AC-02 and AC-03: an agent that asks for an amendment stops the
/// run, the request is judged against §8, and the contract it was given is
/// untouched.
#[test]
fn a_change_request_blocks_the_run_and_leaves_the_contract_alone() {
    let p = Project::new(3.0, 3);
    let sections = [
        "Hợp đồng đang áp dụng",
        "Bằng chứng",
        "Đề xuất",
        "Tác động",
        "Cần quyết định",
    ];
    let body: String = sections
        .iter()
        .map(|t| format!("## {t}\\nnội dung\\n"))
        .collect();
    let cr = p.root.join(".zforge/intakes/F/changes/CHANGE-RUN-001.md");
    p.stub(&format!(
        "printf '{body}' > {}\ncat {FIXTURE}",
        cr.display()
    ));
    let snapshot = p
        .root
        .join(".zforge/intakes/F/.records/revisions/tasks__TASK-001/1.md");
    let before = std::fs::read_to_string(&snapshot).unwrap();

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let last = p.last("RUN-001");
    assert_eq!(last["event"], "blocked");
    assert_eq!(last["reason"], "amendment: CHANGE-RUN-001");
    assert_eq!(p.count("RUN-001", "attempt"), 1, "no second agent call");
    assert_eq!(
        p.count("RUN-001", "verify_started"),
        0,
        "nothing was verified"
    );

    // AC-03: the contract the run used is exactly what the manifest pins.
    assert_eq!(std::fs::read_to_string(&snapshot).unwrap(), before);
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            p.root
                .join(".zforge/intakes/F/.records/handovers/HANDOVER-001.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let pinned = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"] == "tasks/TASK-001.md")
        .unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let digest = zforge::intake::hash::sha256(&before);
    assert_eq!(digest, pinned, "snapshot still matches the handover");

    // The user sees the request where the intake is reviewed.
    let status = String::from_utf8_lossy(&p.zforge(&["intake", "status", "F"]).stdout).into_owned();
    assert!(status.contains("changes/CHANGE-RUN-001.md"), "{status}");
}

/// A run's agent call is limited by `execution.agent_timeout_secs`, not the
/// ten minutes every spawn once had (RUN-002 of ONBOARD was cut at 600s).
#[test]
fn the_agent_timeout_comes_from_the_config() {
    let p = Project::new(3.0, 3);
    let cfg = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        text.replace(
            "  max_iterations:",
            "  agent_timeout_secs: 1\n  max_iterations:",
        ),
    )
    .unwrap();
    p.stub("sleep 30");
    assert!(!p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    assert_eq!(
        p.last("RUN-001")["reason"].as_str().unwrap(),
        "agent timed out after 1s"
    );
}

/// An agent that fails before working — here an expired login — ends the
/// run with the client's own message, not a bare exit code (found on the
/// first real run).
#[test]
fn a_failed_agent_call_says_why() {
    let p = Project::new(3.0, 3);
    p.stub(
        "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Failed to authenticate: OAuth session expired\",\"total_cost_usd\":0}'\nexit 1",
    );
    assert!(!p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    let reason = p.last("RUN-001")["reason"].as_str().unwrap().to_string();
    assert_eq!(
        reason,
        "agent exited with 1: Failed to authenticate: OAuth session expired"
    );
}

/// A complete request that names the task's requirement and task is not
/// reported incomplete: IDs are checked against the handover's pinned
/// 01-outcome and tasks (the linter used to be given none, so every REQ
/// reference read as undefined).
#[test]
fn a_complete_change_request_citing_the_contract_is_complete() {
    let p = Project::new(3.0, 3);
    let cr = p.root.join(".zforge/intakes/F/changes/CHANGE-RUN-001.md");
    let body = [
        "## Contract in force",
        "TASK-001 for REQ-001",
        "## Evidence",
        "add is wrong",
        "## Proposal",
        "change the output",
        "## Impact",
        "TASK-001 only",
        "## Decision needed",
        "accept the proposal",
    ]
    .join("\\n");
    p.stub(&format!(
        "printf '{body}\\n' > {}\ncat {FIXTURE}",
        cr.display()
    ));

    assert!(!p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    assert_eq!(
        p.last("RUN-001")["reason"].as_str().unwrap(),
        "amendment: CHANGE-RUN-001"
    );
}

/// An incomplete request still stops the run, and says what is missing.
#[test]
fn an_incomplete_change_request_says_what_it_lacks() {
    let p = Project::new(3.0, 3);
    let cr = p.root.join(".zforge/intakes/F/changes/CHANGE-RUN-001.md");
    p.stub(&format!(
        "printf '## Đề xuất\\nđổi output\\n' > {}\ncat {FIXTURE}",
        cr.display()
    ));

    assert!(!p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    let reason = p.last("RUN-001")["reason"].as_str().unwrap().to_string();
    assert!(
        reason.starts_with("amendment: CHANGE-RUN-001 (incomplete"),
        "{reason}"
    );
    assert!(reason.contains("Evidence"), "{reason}");
    assert!(
        !reason.contains("Proposal"),
        "the Vietnamese \"Đề xuất\" the agent wrote counts: {reason}"
    );
}

// ─── TASK-007: knowledge and the run's result ───────────────────────────────

/// AC-01 and AC-03.
#[test]
fn a_verified_run_makes_its_requirement_verified() {
    let p = Project::new(3.0, 3);
    // The candidate is compared with the worktree's fingerprint.
    p.keep_worktrees();

    // Before any run: handed over, not built.
    let before = entry(&p.knowledge(), "REQ-001");
    assert_eq!(before["implementation"], "handed_over");

    // A failed run changes nothing.
    p.stub(&format!("cat {FIXTURE}"));
    assert!(!p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    assert_eq!(
        entry(&p.knowledge(), "REQ-001")["implementation"],
        "handed_over"
    );

    p.stub(&fix_and_report());
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    let e = entry(&p.knowledge(), "REQ-001");
    assert_eq!(e["implementation"], "verified");
    assert_eq!(e["verified_by"], "RUN-002");
    let candidate = e["candidate"].as_str().unwrap();
    assert_eq!(
        Some(candidate),
        zforge::evidence::fingerprint(&p.root.join(".zforge/worktrees/RUN-002")).hash(),
        "the candidate is the tree that passed"
    );
    let md = std::fs::read_to_string(p.root.join("docs/knowledge/commitments.md")).unwrap();
    assert!(md.contains("verified (RUN-002"), "{md}");

    // The run's own result reads back what it used and proved.
    let result = std::fs::read_to_string(p.run_dir("RUN-002").join("result.md")).unwrap();
    for want in [
        "RUN-002 — TASK-001 of F/HANDOVER-001: verified",
        "branch zforge/TASK-001/RUN-002",
        "## Contract",
        "tasks/TASK-001.md rev 1",
        "## Verifications",
        "1. passed — candidate",
    ] {
        assert!(result.contains(want), "missing {want:?} in:\n{result}");
    }

    // AC-03: the views are generated; editing them changes nothing.
    std::fs::write(p.run_dir("RUN-002").join("result.md"), "RUN-002 failed\n").unwrap();
    let after = entry(&p.knowledge(), "REQ-001");
    assert_eq!(after["implementation"], "verified");
    let status: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["run", "status", "RUN-002", "--json"]).stdout).unwrap();
    assert_eq!(status["state"]["status"], "verified");
}

/// AC-02: a requirement dropped from the accepted outcome is never reported
/// as built, whatever its tasks' runs did.
#[test]
fn a_superseded_requirement_is_never_verified() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    assert_eq!(
        entry(&p.knowledge(), "REQ-001")["implementation"],
        "verified"
    );

    // The user accepts an outcome without REQ-001.
    let intake = zforge::intake::Intake::open(&p.root, "F").unwrap();
    std::fs::write(
        intake.dir.join("01-outcome.md"),
        "# F\n\n## Yêu cầu\n\n- REQ-002: cộng đúng\n\n## Câu hỏi còn mở\n",
    )
    .unwrap();
    zforge::intake::review::review(&intake, "01-outcome.md").unwrap();
    zforge::intake::review::accept(&intake, "01-outcome.md", None).unwrap();

    let e = entry(&p.knowledge(), "REQ-001");
    assert_eq!(e["decision"], "superseded");
    assert_eq!(e["implementation"], "not_implemented");
    assert!(e["verified_by"].is_null());
}

// ─── following a background run (outside the MOC-B contracts) ───────────────

/// `run log --follow` prints the worker's output and returns when the run
/// ends; `run wait` reports the verdict.
#[test]
fn log_and_wait_follow_a_background_run_to_its_end() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--async"])
        .status
        .success());

    let out = p.zforge(&["run", "wait", "RUN-001", "--timeout", "60"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("RUN-001 verified"));

    let out = p.zforge(&["run", "log", "RUN-001", "--follow"]);
    assert!(out.status.success(), "{}", err(&out));
    let log = String::from_utf8_lossy(&out.stdout);
    assert!(
        log.contains("attempt 1") && log.contains("verifying"),
        "{log}"
    );

    let out = p.zforge(&["run", "log", "RUN-001", "--tail", "1"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 1);

    // A foreground run keeps its output on the terminal, so it has no log.
    let p2 = Project::new(3.0, 3);
    p2.stub(&fix_and_report());
    assert!(p2
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001"])
        .status
        .success());
    let out = p2.zforge(&["run", "log", "RUN-001"]);
    assert!(!out.status.success());
    assert!(
        err(&out).contains("only a run started with --async"),
        "{}",
        err(&out)
    );
}

/// A run that fails makes `wait` exit non-zero.
#[test]
fn wait_reports_a_failed_run() {
    let p = Project::new(5.0, 1);
    p.stub(&format!("cat {FIXTURE}"));
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--async"])
        .status
        .success());
    let out = p.zforge(&["run", "wait", "RUN-001", "--timeout", "60"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("failed"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

// ─── MOC-C TASK-003: integration runs ───────────────────────────────────────

/// AC-01 and AC-04: one leaf, so the check runs on its output as is; the
/// breakdown's check is prose, so the project's test command is used. No
/// agent, no budget.
#[test]
fn an_integration_run_checks_the_leaf_output() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());
    verify_task(&p, "TASK-001");
    p.stub(&format!("echo work > notes.txt\ncat {FIXTURE}"));
    let leaf = verify_task(&p, "TASK-002");
    let calls = std::fs::read_to_string(p.marks.join("cwd"))
        .unwrap()
        .lines()
        .count();

    let out = p.zforge(&["run", "HANDOVER-001", "--integration"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(err(&out)
        .contains("integration of HANDOVER-001: 1 check(s) from the project's test command"));

    let v = status_json(&p, "RUN-003");
    let meta = &v["meta"];
    assert_eq!(meta["kind"], "integration");
    assert_eq!(meta["task"], "integration");
    assert_eq!(meta["branch"], "zforge/F/integration/RUN-003");
    assert!(meta.get("budget_usd").is_none(), "{meta}");
    assert_eq!(
        meta["checks"],
        serde_json::json!({"from": "config", "commands": ["sh test.sh"]})
    );
    assert_eq!(meta["start"]["commit"], leaf.as_str());
    assert_eq!(meta["start"]["from"][0]["task"], "TASK-002");

    let state = &v["state"];
    assert_eq!(state["status"], "verified");
    assert_eq!(state["attempts"], 0);
    assert_eq!(state["cost_usd"], 0.0);
    let commit = state["output"].as_str().unwrap();
    // Nothing to seal on top of the leaf's output: it is the output.
    assert_eq!(commit, leaf);
    assert_eq!(
        p.git(&["rev-parse", "zforge/F/integration/RUN-003"]).trim(),
        commit
    );
    assert_eq!(p.git(&["show", &format!("{commit}:lib.sh")]), FIX);
    // Verified: its worktree is released, its branch kept.
    assert!(!p.worktree("RUN-003").exists());
    let log = std::fs::read_to_string(p.run_dir("RUN-003").join("checks.log")).unwrap();
    assert!(log.contains("$ sh test.sh") && log.contains("ok"), "{log}");
    // No agent was called.
    assert_eq!(
        std::fs::read_to_string(p.marks.join("cwd"))
            .unwrap()
            .lines()
            .count(),
        calls
    );
    // Its run is not an output a task could depend on, nor task spending.
    assert!(!p.root.join(".zforge/runs/RUN-003/trace.jsonl").exists());
}

/// AC-02: two leaves meet in the integration worktree, and the checks come
/// from the breakdown's code block.
#[test]
fn an_integration_run_merges_every_leaf() {
    let p = Project::with(
        3.0,
        3,
        &[("TASK-001", ""), ("TASK-002", "")],
        "```bash\nsh test.sh\ntest -f extra.txt\n```",
    );
    // Both tasks fix lib.sh the same way; TASK-002 also adds extra.txt.
    p.stub(&format!(
        "{}\n[ \"$(sed -n '1s/^# Leaf task \\([^ ]*\\).*/\\1/p' {marks}/prompt)\" = TASK-002 ] && echo extra > extra.txt\ntrue",
        fix_and_report(),
        marks = p.marks.display()
    ));
    let a = verify_task(&p, "TASK-001");
    let b = verify_task(&p, "TASK-002");

    let out = p.zforge(&["run", "HANDOVER-001", "--integration"]);
    assert!(out.status.success(), "{}", err(&out));

    let meta = &status_json(&p, "RUN-003")["meta"];
    assert_eq!(meta["checks"]["from"], "breakdown");
    assert_eq!(
        meta["checks"]["commands"],
        serde_json::json!(["sh test.sh", "test -f extra.txt"])
    );
    let from: Vec<&str> = meta["start"]["from"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["commit"].as_str().unwrap())
        .collect();
    assert_eq!(from, [a.as_str(), b.as_str()]);
    let branch = "zforge/F/integration/RUN-003";
    for c in [&a, &b] {
        p.git(&["merge-base", "--is-ancestor", c, branch]);
    }
    assert_eq!(p.last("RUN-003")["event"], "verified");
}

/// AC-03: the first failing command fails the run and stops the rest.
#[test]
fn a_failing_integration_command_fails_the_run() {
    let p = Project::with(
        3.0,
        3,
        &[("TASK-001", "")],
        "```bash\nsh test.sh\necho boom; exit 3\ntouch third-ran\n```",
    );
    p.stub(&fix_and_report());
    verify_task(&p, "TASK-001");

    let out = p.zforge(&["run", "HANDOVER-001", "--integration"]);
    assert!(!out.status.success());

    let events = p.events("RUN-002");
    let failed = events
        .iter()
        .find(|e| e["event"] == "verify_failed")
        .unwrap();
    assert_eq!(
        failed["failed_tests"],
        serde_json::json!(["echo boom; exit 3"])
    );
    let last = p.last("RUN-002");
    assert_eq!(last["event"], "failed");
    let reason = last["reason"].as_str().unwrap();
    assert!(
        reason.contains("`echo boom; exit 3` failed (exit 3)"),
        "{reason}"
    );
    assert!(reason.contains("boom"), "{reason}");
    assert!(!p.root.join(".zforge/worktrees/RUN-002/third-ran").exists());
    assert!(status_json(&p, "RUN-002")["state"].get("output").is_none());
}

/// AC-05: not every task is verified yet.
#[test]
fn an_integration_run_waits_for_every_task() {
    let p = Project::new(3.0, 3);
    let out = p.zforge(&["run", "HANDOVER-001", "--integration"]);
    assert!(!out.status.success());
    assert!(
        err(&out).contains(
            "integration needs every task verified: TASK-001, which has not run in HANDOVER-001"
        ),
        "{}",
        err(&out)
    );
    assert!(!p.run_dir("RUN-001").exists());

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001", "--integration"]);
    assert!(
        !out.status.success(),
        "--task and --integration exclude each other"
    );
}

// ─── MOC-C TASK-004: the state of a handover ────────────────────────────────

/// AC-03: `run status <HANDOVER>` shows what the records say, as the
/// library derives it; a stopped task blocks the integration.
#[test]
fn status_of_a_handover_is_derived_from_its_runs() {
    let p = Project::new(3.0, 1);
    let feature = |id: &str| -> serde_json::Value {
        let out = p.zforge(&["run", "status", id, "--json"]);
        assert!(out.status.success(), "{}", err(&out));
        serde_json::from_slice(&out.stdout).unwrap()
    };

    let f = feature("HANDOVER-001");
    assert_eq!(
        f["tasks"][0],
        serde_json::json!({"task": "TASK-001", "state": "waiting", "on": []})
    );
    assert_eq!(f["tasks"][1]["on"], serde_json::json!(["TASK-001"]));
    assert_eq!(f["integration"]["state"], "waiting");

    p.stub(&fix_and_report());
    let a = verify_task(&p, "TASK-001");
    let f = feature("F/HANDOVER-001");
    assert_eq!(f["tasks"][0]["state"], "verified");
    assert_eq!(f["tasks"][0]["run"], "RUN-001");
    assert_eq!(f["tasks"][0]["commit"], a.as_str());
    assert_eq!(
        f["tasks"][1],
        serde_json::json!({"task": "TASK-002", "state": "waiting", "on": []})
    );
    assert_eq!(f["integration"]["on"], serde_json::json!(["TASK-002"]));

    // TASK-002 undoes the fix: its only verification fails.
    p.stub(&format!(
        "printf '{}' > lib.sh\ncat {FIXTURE}",
        BUG.trim_end().replace('%', "%%") + "\\n"
    ));
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert!(!out.status.success());
    let f = feature("HANDOVER-001");
    assert_eq!(f["tasks"][1]["state"], "stopped");
    assert_eq!(f["tasks"][1]["status"], "failed");
    assert_eq!(f["tasks"][1]["run"], "RUN-002");
    assert_eq!(
        f["integration"],
        serde_json::json!({"state": "blocked", "by": ["TASK-002"]})
    );
    // The CLI shows exactly what the library derives from the records.
    let derived = zforge::run::feature::load(&p.root, "HANDOVER-001").unwrap();
    assert_eq!(f, serde_json::to_value(&derived).unwrap());

    let out = p.zforge(&["run", "status", "HANDOVER-001"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("HANDOVER-001 of F"), "{text}");
    assert!(
        text.contains("TASK-001     verified  RUN-001  output"),
        "{text}"
    );
    assert!(text.contains("TASK-002     failed    RUN-002 — "), "{text}");
    assert!(
        text.contains("integration  blocked   by TASK-002"),
        "{text}"
    );
    assert!(text.contains("feature: not verified"), "{text}");

    // Nothing was written for the handover: its state is only derived.
    assert!(!p.root.join(".zforge/runs/features").exists());
}

// ─── MOC-C TASK-005: running a whole handover ───────────────────────────────

/// AC-01: one command, four task runs in order — each dependent one from
/// its dependency's output — then the integration.
#[test]
fn a_handover_runs_end_to_end() {
    let p = feature_project(3);
    p.stub(&per_task(&p, ""));

    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("feature: verified (RUN-005)"), "{text}");

    let meta = |id: &str| status_json(&p, id)["meta"].clone();
    let output = |id: &str| status_json(&p, id)["state"]["output"].clone();
    for (run, task) in [
        ("RUN-001", "TASK-001"),
        ("RUN-002", "TASK-002"),
        ("RUN-003", "TASK-003"),
        ("RUN-004", "TASK-004"),
    ] {
        assert_eq!(meta(run)["task"], task);
        assert_eq!(p.last(run)["event"], "verified", "{run}");
    }
    assert_eq!(meta("RUN-002")["start"]["commit"], output("RUN-001"));
    assert_eq!(meta("RUN-003")["start"]["commit"], output("RUN-002"));
    assert!(meta("RUN-004").get("start").is_none());
    let integration = meta("RUN-005");
    assert_eq!(integration["kind"], "integration");
    let from: Vec<&str> = integration["start"]["from"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["task"].as_str().unwrap())
        .collect();
    assert_eq!(from, ["TASK-003", "TASK-004"]);
    assert_eq!(p.last("RUN-005")["event"], "verified");

    // Nothing left to do: running it again changes nothing.
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(!p.run_dir("RUN-006").exists());
    // The loop is gone and says so.
    assert!(!feature_dir(&p).join("pid").exists());
}

/// AC-02: a task that fails stops its chain; the independent task still
/// runs; no integration; exit 1 with the picture.
#[test]
fn a_stopped_task_stops_only_its_chain() {
    let p = feature_project(1);
    // TASK-001 changes nothing, so its only verification fails.
    p.stub(&per_task(
        &p,
        &format!("[ \"$task\" = TASK-001 ] && {{ cat {FIXTURE}; exit 0; }}"),
    ));

    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("TASK-001     failed"), "{text}");
    assert!(
        text.contains("TASK-002     blocked   by TASK-001"),
        "{text}"
    );
    assert!(
        text.contains("TASK-003     blocked   by TASK-001"),
        "{text}"
    );
    assert!(text.contains("TASK-004     verified  RUN-002"), "{text}");
    assert!(
        text.contains("integration  blocked   by TASK-001"),
        "{text}"
    );
    assert!(
        err(&out).contains("HANDOVER-001 is not verified"),
        "{}",
        err(&out)
    );
    assert!(!p.run_dir("RUN-003").exists(), "nothing else ran");

    // A failure is a verdict: running again does not retry it.
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(!out.status.success());
    assert!(!p.run_dir("RUN-003").exists());
}

/// AC-03 and AC-04: a killed loop is resumed where it stopped; while a loop
/// runs, a second loop or a run of the same task is refused. The kill lands
/// while TASK-002 verifies, after its agent call was paid for, so its
/// budget allows a new run.
#[test]
fn an_interrupted_handover_resumes_and_runs_one_at_a_time() {
    let p = feature_project(3);
    let wake = p.marks.join("wake");
    // Until woken, TASK-002's agent swaps in a suite that hangs.
    p.stub(&per_task(
        &p,
        &format!(
            "[ \"$task\" = TASK-002 ] && [ ! -e {} ] && {{ printf '#!/bin/sh\\necho $$ > {m}/test.pid\\nsleep 30\\n' > test.sh; cat {FIXTURE}; exit 0; }}",
            wake.display(),
            m = p.marks.display()
        ),
    ));
    let out = p.zforge(&["run", "HANDOVER-001", "--async"]);
    assert!(out.status.success(), "{}", err(&out));
    p.wait_for("RUN-002", "verify_started");
    let suite = p.pid_file("test.pid");
    p.wait_for_recorded_child("RUN-002");

    // AC-04: one loop, one run of a task at a time.
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(!out.status.success());
    assert!(
        err(&out).contains("HANDOVER-001 is already being run by pid"),
        "{}",
        err(&out)
    );
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert!(!out.status.success());
    assert!(
        err(&out).contains("TASK-002 already has RUN-002 verifying in HANDOVER-001"),
        "{}",
        err(&out)
    );
    let status = p.zforge(&["run", "status", "HANDOVER-001", "--json"]);
    let f: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(f["tasks"][1]["state"], "running");

    // Kill the loop outright: nothing gets to record anything.
    let loop_pid: i32 = std::fs::read_to_string(feature_dir(&p).join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: the test's own background worker.
    unsafe { libc::kill(loop_pid, libc::SIGKILL) };
    assert!(dies_within(loop_pid, Duration::from_secs(5)));
    std::fs::write(&wake, "").unwrap();

    // AC-03: run it again; the dead run is found interrupted (and its suite
    // stopped), TASK-001 is not run again, TASK-002 gets a new run.
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        dies_within(suite, Duration::from_secs(5)),
        "the orphaned suite was stopped"
    );
    let failed = p.last("RUN-002");
    assert_eq!(failed["event"], "failed");
    assert!(
        failed["reason"]
            .as_str()
            .unwrap()
            .starts_with("interrupted"),
        "{failed}"
    );
    assert_eq!(status_json(&p, "RUN-003")["meta"]["task"], "TASK-002");
    assert_eq!(status_json(&p, "RUN-003")["meta"]["retry_of"], "RUN-002");
    let task_001_runs = (1..=6)
        .filter(|n| {
            p.run_dir(&format!("RUN-{n:03}")).exists()
                && status_json(&p, &format!("RUN-{n:03}"))["meta"]["task"] == "TASK-001"
        })
        .count();
    assert_eq!(task_001_runs, 1);
    assert!(String::from_utf8_lossy(&out.stdout).contains("feature: verified"));
}

/// AC-04: cancelling a handover stops its loop and the agent at work;
/// running again retries the cancelled task, since no budget holds it back.
#[test]
fn cancel_stops_a_background_handover() {
    let p = feature_project(3);
    let wake = p.marks.join("wake");
    p.stub(&per_task(
        &p,
        &format!(
            "[ \"$task\" = TASK-001 ] && [ ! -e {} ] && {{ echo $$ > {}/agent.pid; sleep 30; }}",
            wake.display(),
            p.marks.display()
        ),
    ));
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--async"])
        .status
        .success());
    p.wait_for("RUN-001", "attempt_started");
    let agent = p.pid_file("agent.pid");
    let loop_pid: i32 = std::fs::read_to_string(feature_dir(&p).join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    let out = p.zforge(&["run", "cancel", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        dies_within(loop_pid, Duration::from_secs(10)),
        "the loop stopped"
    );
    assert!(
        dies_within(agent, Duration::from_secs(10)),
        "its agent stopped"
    );
    assert_eq!(p.last("RUN-001")["event"], "cancelled");
    assert!(
        !p.run_dir("RUN-002").exists(),
        "nothing started after the cancel"
    );
    let out = p.zforge(&["run", "cancel", "HANDOVER-001"]);
    assert!(
        err(&out).contains("nothing of HANDOVER-001 is running"),
        "{}",
        err(&out)
    );

    // The log of the background loop is kept.
    let out = p.zforge(&["run", "log", "HANDOVER-001"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("RUN-001 — TASK-001"));

    std::fs::write(&wake, "").unwrap();
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        err(&out).contains("RUN-002 — TASK-001 (retries RUN-001)"),
        "{}",
        err(&out)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("TASK-001     verified  RUN-002"), "{text}");
    assert!(text.contains("feature: verified"), "{text}");
}

/// `run wait <HANDOVER>` follows a background handover to its end.
#[test]
fn wait_follows_a_background_handover() {
    let p = feature_project(3);
    p.stub(&per_task(&p, ""));
    assert!(p
        .zforge(&["run", "HANDOVER-001", "--async"])
        .status
        .success());
    let out = p.zforge(&["run", "wait", "HANDOVER-001", "--timeout", "120"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("feature: verified (RUN-005)"));
}

// ─── MOC-C TASK-006: reuse across handovers ─────────────────────────────────

/// AC-01: only the amended task runs again; what it depends on and what is
/// independent of it are reused, and the integration checks the result.
#[test]
fn an_amendment_reruns_only_what_it_touches() {
    let p = handed_over_twice(|p| {
        p.amend(
            "tasks/TASK-003.md",
            "Chỉ sửa lib.sh.",
            "Chỉ sửa lib.sh, cẩn thận.",
        )
    });
    let before = p.agent_calls();

    let out = p.zforge(&["run", "HANDOVER-002"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(
        p.agent_calls(),
        before + 1,
        "only TASK-003 called the agent"
    );
    assert_eq!(
        states(&p, "HANDOVER-002"),
        expect(&[
            ("TASK-001", "reused"),
            ("TASK-002", "reused"),
            ("TASK-003", "verified"),
            ("TASK-004", "reused"),
        ])
    );
    let reused = p.last("RUN-006");
    assert_eq!(reused["event"], "reused");
    assert_eq!(reused["from_run"], "RUN-001");
    assert_eq!(reused["from_handover"], "HANDOVER-001");
    assert_eq!(p.events("RUN-006").len(), 1, "no agent, no verification");
    // TASK-003 builds on the output TASK-002 reuses — and, that being what
    // its own earlier run was built on, continues from that run's output.
    let task2_output = status_json(&p, "RUN-002")["state"]["output"].clone();
    assert_eq!(status_json(&p, "RUN-007")["state"]["output"], task2_output);
    let start = status_json(&p, "RUN-008")["meta"]["start"].clone();
    assert_eq!(start["from"][0]["commit"], task2_output);
    let task3_output = status_json(&p, "RUN-003")["state"]["output"].clone();
    assert_eq!(start["commit"], task3_output);
    assert_eq!(start["previous"]["run"], "RUN-003");
    assert_eq!(start["previous"]["handover"], "HANDOVER-001");
    assert_eq!(p.last("RUN-010")["event"], "verified", "integration ran");
    let text =
        String::from_utf8_lossy(&p.zforge(&["run", "status", "HANDOVER-002"]).stdout).into_owned();
    assert!(
        text.contains("TASK-001     reused    RUN-006  reuses HANDOVER-001/RUN-001"),
        "{text}"
    );
}

/// D6 as amended 12/10/2026: a requirement only TASK-002 serves changes.
/// Only what rests on it is confirmed again; TASK-001 is reused, and
/// TASK-002 runs again from its own earlier output, told what changed.
#[test]
fn a_changed_requirement_reruns_only_its_task_from_its_earlier_output() {
    let files = vec![
        (
            "01-outcome.md",
            "# F — Outcome\n\n## Requirements\n\n- REQ-001: add returns the sum\n\
             - REQ-002: add is fast\n\n## Open questions\n"
                .to_string(),
        ),
        (
            "02-behavior.md",
            "# F — Behavior\n\n## Situations\n\n| # | Kind | When | Then | REQ |\n|---|---|---|---|---|\n\
             | 1 | normal | add 2 3 | 5 | REQ-001 |\n| 2 | normal | add 1 1 | at once | REQ-002 |\n\n\
             ## Open questions\n"
                .to_string(),
        ),
        (
            "03-solution.md",
            "# F — Solution\n\n## Flow\n\nFix the arithmetic.\n\n## Binding decisions\n\nNone.\n\n\
             ## Open questions\n"
                .to_string(),
        ),
        (
            "04-breakdown.md",
            "# F — Breakdown\n\n## Tasks and dependencies\n\n| Task | Serves | Depends on | Output |\n\
             |---|---|---|---|\n| TASK-001 Sum | REQ-001 | — | add |\n| TASK-002 Fast | REQ-002 | TASK-001 | add |\n\n\
             ## Integration verification\n\nsh test.sh\n\n## Open questions\n"
                .to_string(),
        ),
        ("tasks/TASK-001.md", task_for("TASK-001", "REQ-001", "")),
        ("tasks/TASK-002.md", task_for("TASK-002", "REQ-002", "TASK-001")),
    ];
    let p = Project::with_files(3.0, 3, &files);
    p.stub(&per_task(&p, ""));
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));

    p.amend(
        "01-outcome.md",
        "add is fast",
        "add is fast, under a millisecond",
    );
    let i = zforge::intake::Intake::open(&p.root, "F").unwrap();
    let stale: Vec<String> = zforge::intake::readiness::stale(&i)
        .unwrap()
        .into_iter()
        .collect();
    // The breakdown and tasks are the runs': pinned afresh, never stale.
    assert_eq!(stale, ["02-behavior.md"]);
    p.hand_over_again();
    let before = p.agent_calls();

    let out = p.zforge(&["run", "HANDOVER-002"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(
        p.agent_calls(),
        before + 1,
        "only TASK-002 called the agent"
    );
    assert_eq!(
        states(&p, "HANDOVER-002"),
        expect(&[("TASK-001", "reused"), ("TASK-002", "verified")])
    );
    // RUN-004 reuses TASK-001; RUN-005 continues TASK-002 from RUN-002.
    assert_eq!(p.last("RUN-004")["event"], "reused");
    let start = status_json(&p, "RUN-005")["meta"]["start"].clone();
    assert_eq!(start["previous"]["run"], "RUN-002");
    assert_eq!(
        start["commit"],
        status_json(&p, "RUN-002")["state"]["output"]
    );
    assert_eq!(
        start["from"][0]["commit"],
        status_json(&p, "RUN-001")["state"]["output"]
    );
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(prompt.contains("## Previous attempt"), "{prompt}");
    assert!(
        prompt.contains("output of RUN-002 — TASK-002 in HANDOVER-001"),
        "{prompt}"
    );
    assert!(prompt.contains("- REQ-002 of 01-outcome.md\n  before:\n    - REQ-002: add is fast\n  now:\n    - REQ-002: add is fast, under a millisecond"), "{prompt}");
    assert_eq!(p.last("RUN-006")["event"], "verified", "integration ran");
}

/// `execution.continue_from_previous: false`: a task run again starts
/// from the baseline, as before.
#[test]
fn continuing_from_previous_output_can_be_turned_off() {
    let p = handed_over_twice(|p| {
        p.amend(
            "tasks/TASK-004.md",
            "Chỉ sửa lib.sh.",
            "Chỉ sửa lib.sh, cẩn thận.",
        );
        let config = p.root.join(".zforge/config.yaml");
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::write(&config, text + "  continue_from_previous: false\n").unwrap();
    });
    assert!(p.zforge(&["run", "HANDOVER-002"]).status.success());
    let runs: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["run", "list", "--json"]).stdout).unwrap();
    let run = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["meta"]["task"] == "TASK-004" && r["meta"]["handover"] == "HANDOVER-002")
        .unwrap();
    assert!(run["meta"].get("start").is_none(), "{run}");
    assert_eq!(run["state"]["status"], "verified");
}

/// AC-04: amending a task reruns it and everything depending on it.
#[test]
fn an_amended_dependency_reruns_its_chain() {
    let p = handed_over_twice(|p| {
        p.amend(
            "tasks/TASK-001.md",
            "Chỉ sửa lib.sh.",
            "Chỉ sửa lib.sh, cẩn thận.",
        )
    });
    let before = p.agent_calls();
    assert!(p.zforge(&["run", "HANDOVER-002"]).status.success());
    assert_eq!(p.agent_calls(), before + 3);
    assert_eq!(
        states(&p, "HANDOVER-002"),
        expect(&[
            ("TASK-001", "verified"),
            ("TASK-002", "verified"),
            ("TASK-003", "verified"),
            ("TASK-004", "reused"),
        ])
    );
}

/// AC-02: a stage is part of every task's contract.
#[test]
fn an_amended_stage_reruns_everything() {
    let p = handed_over_twice(|p| {
        p.amend(
            "03-solution.md",
            "Sửa phép tính.",
            "Sửa phép tính cẩn thận.",
        )
    });
    let before = p.agent_calls();
    assert!(p.zforge(&["run", "HANDOVER-002"]).status.success());
    assert_eq!(p.agent_calls(), before + 4);
    assert!(states(&p, "HANDOVER-002")
        .iter()
        .all(|(_, s)| s == "verified"));
}

/// AC-03: a new baseline is new code under every task.
#[test]
fn a_new_baseline_reruns_everything() {
    let p = handed_over_twice(|p| {
        std::fs::write(p.root.join("README"), "moved on\n").unwrap();
        p.git(&["add", "README"]);
        p.git(&[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "later",
        ]);
    });
    let before = p.agent_calls();
    assert!(p.zforge(&["run", "HANDOVER-002"]).status.success());
    assert_eq!(p.agent_calls(), before + 4);
    assert!(states(&p, "HANDOVER-002")
        .iter()
        .all(|(_, s)| s == "verified"));
    // TASK-001 continues from its earlier output, with the new baseline
    // merged in.
    let runs: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["run", "list", "--json"]).stdout).unwrap();
    let run = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["meta"]["task"] == "TASK-001" && r["meta"]["handover"] == "HANDOVER-002")
        .unwrap();
    assert_eq!(run["meta"]["start"]["previous"]["run"], "RUN-001", "{run}");
    let output = run["state"]["output"].as_str().unwrap();
    assert_eq!(p.git(&["show", &format!("{output}:README")]), "moved on\n");
}

// ─── MOC-C TASK-007: three levels of implementation ─────────────────────────

/// AC-01 and AC-02: a passed integration raises its requirements; merging
/// its output into the baseline branch makes them integrated.
#[test]
fn knowledge_follows_the_integration_into_the_baseline() {
    let p = feature_project(3);
    p.stub(&per_task(&p, ""));
    assert!(p.zforge(&["run", "HANDOVER-001"]).status.success());

    let req = entry(&p.knowledge(), "REQ-001");
    assert_eq!(req["implementation"], "integration_verified");
    assert_eq!(req["integration"]["run"], "RUN-005");
    assert_eq!(req["integration"]["handover"], "HANDOVER-001");
    assert_eq!(req["integration"]["branch"], "main");
    let commit = req["integration"]["commit"].as_str().unwrap().to_string();
    assert_eq!(
        status_json(&p, "RUN-005")["state"]["output"]
            .as_str()
            .unwrap(),
        commit
    );

    assert!(
        next(&p).contains("merge its integration branch"),
        "{}",
        next(&p)
    );

    merge_into_main(&p, &["--no-edit", "zforge/F/integration/RUN-005"]);
    let req = entry(&p.knowledge(), "REQ-001");
    assert_eq!(req["implementation"], "integrated");
    // Merged: status no longer asks for the merge.
    assert!(next(&p).contains("is in main"), "{}", next(&p));
    let out = p.zforge(&["knowledge", "index"]);
    assert!(out.status.success());
    let md = std::fs::read_to_string(p.root.join("docs/knowledge/commitments.md")).unwrap();
    assert!(
        md.contains(&format!(
            "integrated (RUN-005 of HANDOVER-001, {} in main)",
            &commit[..12]
        )),
        "{md}"
    );
}

/// What `zforge status` says to do next for intake F.
fn next(p: &Project) -> String {
    let v: serde_json::Value =
        serde_json::from_slice(&p.zforge(&["status", "--json"]).stdout).unwrap();
    v["intakes"][0]["next"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// AC-03: a squash merge carries the content but not the commit; knowledge
/// does not guess.
#[test]
fn a_squash_merge_is_not_taken_for_integrated() {
    let p = feature_project(3);
    p.stub(&per_task(&p, ""));
    assert!(p.zforge(&["run", "HANDOVER-001"]).status.success());
    merge_into_main(&p, &["--squash", "zforge/F/integration/RUN-005"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "squashed",
    ]);
    assert_eq!(
        entry(&p.knowledge(), "REQ-001")["implementation"],
        "integration_verified"
    );
}

/// AC-04: a failed integration leaves the requirement verified by its task.
#[test]
fn a_failed_integration_leaves_the_task_level() {
    let p = Project::with(
        3.0,
        3,
        &[("TASK-001", "")],
        "```bash\nsh test.sh\nexit 1\n```",
    );
    p.stub(&fix_and_report());
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(!out.status.success());
    assert_eq!(p.last("RUN-002")["event"], "failed");
    let req = entry(&p.knowledge(), "REQ-001");
    assert_eq!(req["implementation"], "verified");
    assert_eq!(req["verified_by"], "RUN-001");
    assert!(req.get("integration").is_none());
}

// ─── workflow §13: an agent may not change the tests ────────────────────────

/// The agent leaves `lib.sh` broken and makes the suite pass by gutting
/// `test.sh`, which the test command names.
fn weaken_the_suite() -> String {
    format!("printf 'exit 0\\n' > test.sh\ncat {FIXTURE}")
}

/// A suite that passes only because its test was changed is not a pass.
#[test]
fn a_run_that_changes_a_test_is_not_verified() {
    let p = Project::new(3.0, 1);
    p.stub(&weaken_the_suite());

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());
    assert_eq!(p.count("RUN-001", "verified"), 0);
    let failed = p
        .events("RUN-001")
        .into_iter()
        .find(|e| e["event"] == "verify_failed")
        .expect("the pass was refused");
    assert_eq!(
        failed["failed_tests"],
        serde_json::json!([
            "protected test removed: test.sh: run by the test command, never changed"
        ])
    );
    assert_eq!(p.last("RUN-001")["event"], "failed");
    assert!(status_json(&p, "RUN-001")["state"].get("output").is_none());
}

/// The refusal is feedback: an agent that restores the test and fixes the
/// code on its next attempt is verified.
#[test]
fn an_agent_told_about_a_changed_test_can_restore_it() {
    let p = Project::new(3.0, 2);
    p.stub(&format!(
        "if grep -q 'test.sh: run by the test command' {m}/prompt; then\n  \
         git checkout -- test.sh\n  {fix}\nelse\n  {weaken}\nfi",
        m = p.marks.display(),
        fix = fix_and_report(),
        weaken = weaken_the_suite(),
    ));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(p.count("RUN-001", "attempt"), 2);
    assert_eq!(p.last("RUN-001")["event"], "verified");
    let output = status_json(&p, "RUN-001")["state"]["output"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(p
        .git(&["show", &format!("{output}:test.sh")])
        .contains("add 2 3"));
}

/// Only the accepted contract can let a task change a test.
#[test]
fn a_contract_can_let_a_task_change_a_test() {
    let p = Project::new(3.0, 1);
    p.amend(
        "tasks/TASK-001.md",
        "depends_on: []",
        "depends_on: []\ntests_may_change: [test.sh]",
    );
    p.hand_over_again();
    p.stub(&weaken_the_suite());

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(p.last("RUN-001")["event"], "verified");
}

/// Hand intake F's tasks to the runs (`tasks: agent` in 01-outcome) and
/// hand it over again.
fn agent_owns_tasks(p: &Project) {
    p.amend("01-outcome.md", "# F\n", "---\ntasks: agent\n---\n\n# F\n");
    p.hand_over_again();
}

/// Commit `tests/add.test.js` with `text`: a protected test the test
/// command does not name.
fn commit_js_test(p: &Project, text: &str) {
    std::fs::create_dir_all(p.root.join("tests")).unwrap();
    std::fs::write(p.root.join("tests/add.test.js"), text).unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "js",
    ]);
}

/// A protected test may follow the change: no change request, no review
/// while its assertions stay; the pass records which tests changed.
#[test]
fn a_task_may_update_a_protected_test() {
    let p = Project::new(3.0, 1);
    commit_js_test(&p, "test(\"adds\", () => expect(add(2, 3)).toBe(5));\n");
    p.hand_over_again();
    p.stub(&format!(
        "printf 'test(\"adds\", () => expect(add(2, 3)).toBe(5)); // sum\\n' > tests/add.test.js\n{}",
        fix_and_report()
    ));

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(
        out.status.success(),
        "{}\n{:?}",
        err(&out),
        p.events("RUN-001")
    );
    let last = p.last("RUN-001");
    assert_eq!(last["event"], "verified");
    assert_eq!(
        last["tests_changed"],
        serde_json::json!(["tests/add.test.js"])
    );
    assert_eq!(p.count("RUN-001", "reviewed"), 0);
}

/// A protected test left with fewer assertions is reviewed, though review
/// is off, and the reviewer is told which.
#[test]
fn a_test_with_fewer_assertions_is_reviewed() {
    let p = Project::new(3.0, 1);
    commit_js_test(
        &p,
        "test(\"adds\", () => { expect(add(2, 3)).toBe(5); expect(add(1, 1)).toBe(2); });\n",
    );
    p.hand_over_again();
    p.stub(
        &coder_and_reviewer(&p, "true", "- tests/add.test.js: fine\nVERDICT: APPROVE").replace(
            "fi\n",
            "fi\nprintf 'test(\"adds\", () => { expect(add(2, 3)).toBe(5); });\\n' > tests/add.test.js\n",
        ),
    );

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(
        out.status.success(),
        "{}\n{:?}",
        err(&out),
        p.events("RUN-001")
    );
    assert_eq!(p.last("RUN-001")["event"], "verified");
    assert_eq!(
        p.count("RUN-001", "reviewed"),
        1,
        "reviewed though review is off"
    );
    let review = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(review.contains("## Protected tests changed"), "{review}");
    assert!(review.contains("- `tests/add.test.js`"), "{review}");
    assert!(review.contains("Fewer assertions than before"), "{review}");
}

/// The runs own the tasks, but a test removed from a protected file still
/// fails the pass, before any review.
#[test]
fn an_agent_owned_task_may_not_remove_a_test() {
    let p = Project::new(3.0, 1);
    commit_js_test(&p, "test(\"adds\", () => expect(add(2, 3)).toBe(5));\n");
    agent_owns_tasks(&p);
    p.stub(&format!(
        "printf '' > tests/add.test.js\n{}",
        fix_and_report()
    ));

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let failed = p
        .events("RUN-001")
        .into_iter()
        .find(|e| e["event"] == "verify_failed")
        .expect("the pass was refused");
    assert_eq!(
        failed["failed_tests"],
        serde_json::json!(["protected test removed: tests/add.test.js: removed adds"])
    );
    assert_eq!(p.count("RUN-001", "reviewed"), 0);
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(prompt.contains("## Tests you may update"), "{prompt}");
    assert!(prompt.contains("under `Task\nchanges`"), "{prompt}");
}

// ─── what the agent gets besides the contract (run::agent_env) ──────────────

/// A project that ignores `.claude/`: the run brings the agent definitions
/// in, so `--agent code-agent` resolves, and names the checklists by path.
#[test]
fn a_run_gets_the_ignored_claude_config_and_the_checklists() {
    let p = Project::new(3.0, 3);
    std::fs::write(p.root.join(".gitignore"), ".zforge/\n.claude/\n").unwrap();
    p.git(&["add", ".gitignore"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "ignore .claude",
    ]);
    let agents = p.root.join(".claude/agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("code-agent.md"),
        "---\nname: code-agent\n---\nCode.\n",
    )
    .unwrap();
    let settings = r#"{"permissions":{"deny":["Bash(zforge intake accept:*)"]}}"#;
    std::fs::write(p.root.join(".claude/settings.json"), settings).unwrap();
    let store = p.root.join(".zforge/skills");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("write-tests-first.md"), "# Tests first\n").unwrap();
    // The new baseline carries the ignore rule.
    p.hand_over_again();
    // The test looks inside the worktree after the run.
    p.keep_worktrees();
    p.stub(&fix_and_report());

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        err(&out).contains("RUN-001: brought .claude/agents from the main checkout"),
        "{}",
        err(&out)
    );
    assert!(
        err(&out).contains("brought .claude/settings.json"),
        "{}",
        err(&out)
    );
    assert_eq!(
        std::fs::read_to_string(
            p.root
                .join(".zforge/worktrees/RUN-001/.claude/settings.json")
        )
        .unwrap(),
        settings
    );
    let args = std::fs::read_to_string(p.marks.join("args")).unwrap();
    assert!(args.contains("--agent code-agent"), "{args}");
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(
        prompt.contains(&format!(
            "- `{}`",
            store.join("write-tests-first.md").display()
        )),
        "{prompt}"
    );
    // Ignored, so the sealed output does not carry it.
    let output = status_json(&p, "RUN-001")["state"]["output"]
        .as_str()
        .unwrap()
        .to_string();
    let files = p.git(&["ls-tree", "-r", "--name-only", &output]);
    assert!(!files.contains(".claude"), "{files}");
}

/// Config that is neither committed nor ignored is not brought — the output
/// would carry it — and the run says so.
#[test]
fn a_run_warns_about_claude_config_it_cannot_bring() {
    let p = Project::new(3.0, 3);
    let agents = p.root.join(".claude/agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("code-agent.md"), "---\nname: code-agent\n---\n").unwrap();
    p.stub(&fix_and_report());

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        err(&out).contains(".claude/agents is neither committed nor ignored"),
        "{}",
        err(&out)
    );
    let args = std::fs::read_to_string(p.marks.join("args")).unwrap();
    assert!(!args.contains("--agent code-agent"), "{args}");
}

// ─── workflow §7: reviewing the passing work (execution.review) ─────────────

/// Turn on `execution.review` for runs of this project.
fn enable_review(p: &Project) {
    let cfg = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, format!("{text}  review: true\n")).unwrap();
}

/// A stub that codes like `fix_and_report` and, called to review, answers
/// with `review` — the text of its result — after running `before_review`.
fn coder_and_reviewer(p: &Project, before_review: &str, review: &str) -> String {
    let result = serde_json::json!({
        "type": "result", "subtype": "success", "is_error": false,
        "total_cost_usd": 0.01, "result": review,
    });
    format!(
        "if head -1 {m}/prompt | grep -q '^# Review of leaf task'; then\n  \
         {before_review}\n  printf '%s\\n' '{result}'\n  exit 0\nfi\n{fix}",
        m = p.marks.display(),
        result = result.to_string().replace('\'', "'\\''"),
        fix = fix_and_report(),
    )
}

/// A task that cites a binding decision: the reviewer must say whether it
/// is kept. An approval silent about it does not count; one that answers
/// is recorded with the run's evidence.
#[test]
fn an_approval_answers_for_the_decisions_the_task_cites() {
    let files = [
        (
            "01-outcome.md",
            "# F\n\n## Yêu cầu\n\n- REQ-001: add trả về tổng\n\n## Câu hỏi còn mở\n".to_string(),
        ),
        (
            "02-behavior.md",
            "# B\n\n## Tình huống\nREQ-001: add 2 3 = 5.\n\n## Câu hỏi còn mở\n".to_string(),
        ),
        (
            "03-solution.md",
            "# S\n\n## Luồng\nSửa phép tính.\n\n## Quyết định bắt buộc\n\n\
             | # | Decision |\n|---|---|\n| D-1 | add stays in lib.sh |\n| D-2 | No new file |\n\n\
             ## Câu hỏi còn mở\n"
                .to_string(),
        ),
        (
            "04-breakdown.md",
            "# K\n\n## Task\nTASK-001\n\n## Kiểm chứng tích hợp\nChạy test.\n\n## Câu hỏi còn mở\n"
                .to_string(),
        ),
        (
            "tasks/TASK-001.md",
            task("TASK-001", "").replace("Chỉ sửa lib.sh.", "Chỉ sửa lib.sh (D-1)."),
        ),
    ];
    let p = Project::with_files(3.0, 3, &files);
    enable_review(&p);
    let s = p.marks.join("silent");
    let answer = |text: &str| {
        serde_json::json!({
            "type": "result", "subtype": "success", "is_error": false,
            "total_cost_usd": 0.01, "result": text,
        })
        .to_string()
    };
    p.stub(&coder_and_reviewer(
        &p,
        &format!(
            "if [ ! -e {s} ]; then touch {s}; printf '%s\\n' '{silent}'; exit 0; fi",
            s = s.display(),
            silent = answer("- lib.sh: correct\nVERDICT: APPROVE"),
        ),
        "DECISIONS:\n- D-1: kept — lib.sh:1\n- D-2: not touched\nVERDICT: APPROVE",
    ));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(
        out.status.success(),
        "{}\n{:?}",
        err(&out),
        p.events("RUN-001")
    );
    let events = p.events("RUN-001");
    let reviews: Vec<&serde_json::Value> =
        events.iter().filter(|e| e["event"] == "reviewed").collect();
    assert_eq!(reviews.len(), 2, "{events:?}");
    assert_eq!(reviews[0]["approved"], false);
    let finding = reviews[0]["findings"][0].as_str().unwrap();
    assert!(
        finding.contains("D-1") && !finding.contains("D-2"),
        "{finding}"
    );
    assert_eq!(reviews[1]["approved"], true);

    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    let decisions = &verified["evidence"]["decisions"];
    assert_eq!(decisions[0]["id"], "D-1");
    assert_eq!(decisions[0]["status"], "kept");
    assert_eq!(decisions[0]["note"], "lib.sh:1");
    assert_eq!(decisions[1]["status"], "not_touched");
    let status =
        String::from_utf8_lossy(&p.zforge(&["run", "status", "RUN-001"]).stdout).into_owned();
    assert!(
        status.contains("decisions: D-1 kept (lib.sh:1), D-2 not touched"),
        "{status}"
    );
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(
        prompt.contains("- D-1 (cited by the task)\n- D-2\n"),
        "{prompt}"
    );
}

#[test]
fn an_approved_review_lets_the_run_be_verified() {
    let p = Project::new(3.0, 2);
    enable_review(&p);
    p.stub(&coder_and_reviewer(
        &p,
        "true",
        "- lib.sh: correct\nVERDICT: APPROVE",
    ));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(
        out.status.success(),
        "{}\n{:?}",
        err(&out),
        p.events("RUN-001")
    );
    let names: Vec<String> = p
        .events("RUN-001")
        .iter()
        .map(|e| e["event"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        [
            "started",
            "attempt_started",
            "attempt",
            "verify_started",
            "review_started",
            "reviewed",
            "verified"
        ]
    );
    let reviewed = p.events("RUN-001")[5].clone();
    assert_eq!(reviewed["approved"], true);
    assert_eq!(reviewed["cost_usd"], 0.01);
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(prompt.contains("git diff "), "{prompt}");
}

/// A task's accepted `review: true` asks for a review in a project that
/// has it off.
#[test]
fn a_task_can_ask_for_a_review_the_project_does_not() {
    let p = Project::new(3.0, 2);
    p.amend(
        "tasks/TASK-001.md",
        "depends_on: []",
        "depends_on: []\nreview: true",
    );
    p.hand_over_again();
    p.stub(&coder_and_reviewer(
        &p,
        "true",
        "- lib.sh: correct\nVERDICT: APPROVE",
    ));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(
        p.count("RUN-001", "reviewed"),
        1,
        "{:?}",
        p.events("RUN-001")
    );
    assert_eq!(p.last("RUN-001")["event"], "verified");
    assert_eq!(p.agent_calls(), 2);
}

/// A task's accepted `review: false` skips the review the project asks for.
#[test]
fn a_task_can_skip_the_review_the_project_asks_for() {
    let p = Project::new(3.0, 2);
    enable_review(&p);
    p.amend(
        "tasks/TASK-001.md",
        "depends_on: []",
        "depends_on: []\nreview: false",
    );
    p.hand_over_again();
    p.stub(&coder_and_reviewer(&p, "true", "VERDICT: CHANGES"));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert_eq!(p.count("RUN-001", "review_started"), 0);
    assert_eq!(p.last("RUN-001")["event"], "verified");
    assert_eq!(p.agent_calls(), 1);
}

// ─── V153-001: a pass that changed nothing ──────────────────────────────────

/// A stub that, called to code, runs `code`; called to review, answers
/// `review`.
fn code_then_review(p: &Project, code: &str, review: &str) -> String {
    let result = serde_json::json!({
        "type": "result", "subtype": "success", "is_error": false,
        "total_cost_usd": 0.01, "result": review,
    });
    format!(
        "if head -1 {m}/prompt | grep -q '^# Review of leaf task'; then\n  \
         printf '%s\\n' '{result}'\n  exit 0\nfi\n{code}",
        m = p.marks.display(),
        result = result.to_string().replace('\'', "'\\''"),
    )
}

/// E-001 (RUN-160): the suite passes but the agent changed nothing. With
/// review off a reviewer is still asked, and one that does not find the
/// task already met keeps the run from being verified — so the task that
/// depends on it never starts.
#[test]
fn a_pass_that_changed_nothing_is_not_verified() {
    let p = Project::new(3.0, 2);
    // The suite passes at the start: the bug is already fixed.
    std::fs::write(p.root.join("lib.sh"), FIX).unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "fixed",
    ]);
    p.hand_over_again();
    p.stub(&code_then_review(
        &p,
        &format!("cat {FIXTURE}"),
        "- internal/adapter: the gRPC adapter the contract asks for does not exist\nVERDICT: CHANGES",
    ));
    let out = p.zforge(&["run", "HANDOVER-002"]);
    assert!(!out.status.success());
    let run = p.last("RUN-001");
    assert_eq!(run["event"], "failed", "{:?}", p.events("RUN-001"));
    let failed: Vec<serde_json::Value> = p
        .events("RUN-001")
        .into_iter()
        .filter(|e| e["event"] == "verify_failed")
        .collect();
    assert!(!failed.is_empty());
    let first = failed[0]["failed_tests"].to_string();
    assert!(first.contains("no change: "), "{first}");
    assert!(first.contains("gRPC adapter"), "{first}");
    assert_eq!(p.count("RUN-001", "verified"), 0);
    // The reviewer was told nothing changed.
    let reviews = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(reviews.contains("## Nothing changed") || p.count("RUN-001", "reviewed") > 0);
    // TASK-002 depends on TASK-001: it never ran.
    let runs = p.zforge(&["run", "list", "--json"]);
    let runs: serde_json::Value = serde_json::from_slice(&runs.stdout).unwrap();
    assert!(
        runs.as_array()
            .unwrap()
            .iter()
            .all(|r| r["meta"]["task"] != "TASK-002"),
        "{runs}"
    );
}

/// An empty commit changes nothing either.
#[test]
fn an_empty_commit_is_no_change() {
    let p = Project::new(3.0, 1);
    std::fs::write(p.root.join("lib.sh"), FIX).unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "fixed",
    ]);
    p.hand_over_again();
    p.stub(&code_then_review(
        &p,
        &format!(
            "git -c user.email=a@a -c user.name=a commit -q --allow-empty -m done\ncat {FIXTURE}"
        ),
        "VERDICT: CHANGES",
    ));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(!out.status.success());
    assert_eq!(p.count("RUN-001", "verified"), 0);
    assert_eq!(p.count("RUN-001", "review_started"), 1);
}

/// A task already met at its start: nothing to change, and the reviewer
/// confirms it — verified as a no-op, review off or not, and shown so.
#[test]
fn a_task_already_met_is_verified_as_a_no_op_after_a_review() {
    let p = Project::new(3.0, 2);
    std::fs::write(p.root.join("lib.sh"), FIX).unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "fixed",
    ]);
    p.hand_over_again();
    p.stub(&code_then_review(
        &p,
        &format!("cat {FIXTURE}"),
        "- lib.sh: add already sums; AC-01 holds (sh test.sh)\nVERDICT: APPROVE",
    ));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(
        out.status.success(),
        "{}\n{:?}",
        err(&out),
        p.events("RUN-001")
    );
    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    assert_eq!(verified["evidence"]["changed_files"], 0);
    assert_eq!(verified["evidence"]["review"]["status"], "approved");
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(prompt.contains("## Nothing changed"), "{prompt}");
    let status = p.zforge(&["run", "status", "RUN-001"]);
    let text = String::from_utf8_lossy(&status.stdout).into_owned();
    assert!(text.contains("change: none"), "{text}");
}

/// V153-003: a verified pass says what it rested on; a run verified before
/// that was recorded says its evidence is unknown, not clean.
#[test]
fn a_verified_run_shows_its_evidence() {
    let p = Project::new(3.0, 2);
    p.stub(&fix_and_report());
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let verified = p.last("RUN-001");
    assert_eq!(
        verified["evidence"]["commands"],
        serde_json::json!(["sh test.sh"])
    );
    assert_eq!(verified["evidence"]["review"]["status"], "skipped");
    let text =
        String::from_utf8_lossy(&p.zforge(&["run", "status", "RUN-001"]).stdout).into_owned();
    assert!(text.contains("verified by `sh test.sh` (whole)"), "{text}");
    assert!(
        text.contains("review: skipped (execution.review is off)"),
        "{text}"
    );
    assert!(
        text.contains("tests: every test the command ran passed"),
        "{text}"
    );
    let json = status_json(&p, "RUN-001");
    assert_eq!(json["state"]["evidence"]["review"]["status"], "skipped");

    // The same record as an older zforge wrote it.
    let events = p.run_dir("RUN-001").join("events.jsonl");
    let text = std::fs::read_to_string(&events).unwrap();
    let old: Vec<String> = text
        .lines()
        .map(|l| {
            let mut v: serde_json::Value = serde_json::from_str(l).unwrap();
            v.as_object_mut().unwrap().remove("evidence");
            v.to_string()
        })
        .collect();
    std::fs::write(&events, old.join("\n") + "\n").unwrap();
    let text =
        String::from_utf8_lossy(&p.zforge(&["run", "status", "RUN-001"]).stdout).into_owned();
    assert!(text.contains("evidence: unknown"), "{text}");
}

/// Before its first attempt the code agent is told which tests it may not
/// change — here the script the test command names.
#[test]
fn the_first_prompt_names_the_protected_tests() {
    let p = Project::new(3.0, 2);
    p.stub(&fix_and_report());
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    assert!(prompt.contains("## Tests you may update"), "{prompt}");
    assert!(
        prompt.contains("`test.sh` (named by the test command: never changed)"),
        "{prompt}"
    );
    assert!(prompt.contains("no change request is needed"), "{prompt}");
    assert!(!prompt.contains("{{protected_tests}}"), "{prompt}");
}

/// The review's findings go back to the coder, whose next attempt is
/// reviewed again.
#[test]
fn a_review_asking_for_changes_sends_the_work_back() {
    let p = Project::new(3.0, 2);
    enable_review(&p);
    let seen = p.marks.join("reviewed-once");
    p.stub(&coder_and_reviewer(
        &p,
        &format!(
            "if [ ! -e {s} ]; then touch {s}; printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"total_cost_usd\":0.01,\"result\":\"- lib.sh: AC-01 has no test of its own\\nVERDICT: CHANGES\"}}'; exit 0; fi",
            s = seen.display()
        ),
        "VERDICT: APPROVE",
    ));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let failed = p
        .events("RUN-001")
        .into_iter()
        .find(|e| e["event"] == "verify_failed")
        .unwrap();
    assert_eq!(
        failed["failed_tests"],
        serde_json::json!(["review: lib.sh: AC-01 has no test of its own"])
    );
    assert_eq!(p.count("RUN-001", "attempt"), 2);
    assert_eq!(p.count("RUN-001", "reviewed"), 2);
    assert_eq!(p.last("RUN-001")["event"], "verified");
}

/// A reviewer may only read: one that changes a file does not count.
#[test]
fn a_reviewer_that_changes_files_is_not_an_approval() {
    let p = Project::new(3.0, 1);
    enable_review(&p);
    p.stub(&coder_and_reviewer(
        &p,
        "echo tweak >> lib.sh",
        "VERDICT: APPROVE",
    ));

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let reviewed = p
        .events("RUN-001")
        .into_iter()
        .find(|e| e["event"] == "reviewed")
        .unwrap();
    assert_eq!(reviewed["approved"], false);
    assert!(
        reviewed["findings"][0]
            .as_str()
            .unwrap()
            .contains("changed files in the worktree"),
        "{reviewed}"
    );
    assert_eq!(p.count("RUN-001", "verified"), 0);
}

/// `run compare` lays two runs side by side from their records, traces and
/// git — and `--check` runs a command on each output in a worktree it
/// removes again.
#[test]
fn compare_shows_two_runs_side_by_side() {
    let p = housekeeping_project();
    p.stub(&fix_and_report());
    let output = verify_task(&p, "TASK-001");
    p.stub(&format!("cat {FIXTURE}"));
    p.zforge(&["run", "HANDOVER-001", "--task", "TASK-002"]);
    assert_eq!(p.last("RUN-002")["event"], "failed");

    let out = p.zforge(&[
        "run",
        "compare",
        "RUN-001",
        "RUN-002",
        "--check",
        "grep -q . lib.sh",
        "--json",
    ]);
    assert!(out.status.success(), "{}", err(&out));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let (a, b) = (&v[0], &v[1]);
    assert_eq!(a["status"], "verified");
    assert_eq!(a["diff"]["commit"], output.as_str());
    assert!(a["diff"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == "lib.sh" && f["status"] == "M"));
    assert_eq!(a["check"]["exit_code"], 0);
    assert!(a["agent"]["calls"].as_u64().unwrap() >= 1);
    assert!(
        a["agent"]["commands"]["test"].as_u64().unwrap_or(0) >= 1,
        "{a}"
    );
    assert_eq!(b["status"], "failed");
    assert!(b.get("diff").is_none() && b.get("check").is_none());
    assert!(!p.worktree("compare-RUN-001").exists());

    let text = p.zforge(&["run", "compare", "RUN-001", "RUN-002"]);
    let text = String::from_utf8_lossy(&text.stdout);
    for want in ["run ", "RUN-001", "RUN-002", "verify failed", "M lib.sh"] {
        assert!(text.contains(want), "{want}:\n{text}");
    }

    let one = p.zforge(&["run", "compare", "RUN-001"]);
    assert!(!one.status.success(), "one run is not a comparison");
}

/// `execution.notify_command` runs once when a handover's loop ends, with
/// what ended in its environment.
#[test]
fn the_notify_command_is_told_how_a_handover_ended() {
    let p = Project::with(3.0, 2, &[("TASK-001", "")], "sh test.sh");
    let seen = p.marks.join("notified");
    let cfg = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        format!(
            "{text}  notify_command: echo \"$ZFORGE_HANDOVER $ZFORGE_RESULT|$ZFORGE_SUMMARY\" >> {}\n",
            seen.display()
        ),
    )
    .unwrap();
    p.stub(&fix_and_report());

    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let notified = std::fs::read_to_string(&seen).unwrap();
    assert_eq!(notified.lines().count(), 1, "{notified}");
    assert!(
        notified.starts_with("HANDOVER-001 verified|F/HANDOVER-001 verified — tasks: 1 verified, integration verified"),
        "{notified}"
    );
}

/// `execution.parallel`: independent ready tasks run at the same time,
/// each in its own worktree, and the handover still ends verified.
#[test]
fn independent_tasks_run_side_by_side() {
    let p = feature_project(3);
    let cfg = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, text.replace("parallel: 1", "parallel: 3")).unwrap();
    // The task from the worktree's branch: the shared prompt file is not
    // safe to read when agents overlap. Each records when it started and
    // ended, holding on long enough for the other to start.
    p.stub(&format!(
        "task=$(git rev-parse --abbrev-ref HEAD | cut -d/ -f2)\n\
         {now} > {m}/$task.start\nsleep 1\n{fix}\ntouch \"$task.done\"\n\
         {now} > {m}/$task.end",
        now = "perl -MTime::HiRes=time -e 'printf \"%d\\n\", time * 1e6'",
        m = p.marks.display(),
        fix = fix_and_report(),
    ));

    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("feature: verified"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let at = |f: &str| -> u128 {
        std::fs::read_to_string(p.marks.join(f))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    // TASK-001 and TASK-004 depend on nothing: they overlapped.
    assert!(
        at("TASK-004.start") < at("TASK-001.end") && at("TASK-001.start") < at("TASK-004.end"),
        "TASK-001 and TASK-004 ran one after the other"
    );
    // TASK-002 waited for TASK-001.
    assert!(at("TASK-002.start") > at("TASK-001.end"));
}

/// The runs own the tasks: an agent that finds work no task covers writes
/// it as a task file; once its run is verified the task is numbered,
/// pinned and run by the same loop. One serving no accepted requirement
/// is refused.
#[test]
fn a_run_adds_a_task_the_loop_then_runs() {
    let p = Project::with(3.0, 3, &[("TASK-001", "")], "sh test.sh");
    std::fs::write(
        p.marks.join("extra.md"),
        task("TASK-900", "TASK-001").replace("# TASK-900", "# TASK-900 — the extra work"),
    )
    .unwrap();
    std::fs::write(p.marks.join("bad.md"), task_for("TASK-901", "REQ-999", "")).unwrap();
    p.stub(&per_task(
        &p,
        &format!(
            "if [ \"$task\" = TASK-001 ]; then\n\
             dir=$(sed -n 's/.*task file under `\\([^`]*\\)\\/`.*/\\1/p' {m}/prompt | head -1)\n\
             mkdir -p \"$dir\" && cp {m}/extra.md \"$dir/a.md\" && cp {m}/bad.md \"$dir/b.md\"\nfi",
            m = p.marks.display()
        ),
    ));

    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let e = err(&out);
    assert!(e.contains("+ TASK-002 added by RUN-001 (TASK-001)"), "{e}");
    assert!(
        e.contains("task b.md from RUN-001 not added: REQ-999 is not an accepted requirement"),
        "{e}"
    );
    assert_eq!(
        states(&p, "HANDOVER-001"),
        expect(&[("TASK-001", "verified"), ("TASK-002", "verified")])
    );
    // TASK-002 started from TASK-001's output, and the integration ran last.
    let start = status_json(&p, "RUN-002")["meta"]["start"].clone();
    assert_eq!(start["from"][0]["task"], "TASK-001");
    assert_eq!(status_json(&p, "RUN-003")["meta"]["kind"], "integration");

    let i = p.root.join(".zforge/intakes/F");
    let written = std::fs::read_to_string(i.join("tasks/TASK-002.md")).unwrap();
    assert!(
        written.starts_with("---\nid: TASK-002\nparent: F\n"),
        "{written}"
    );
    assert!(written.contains("# TASK-002 — the extra work"), "{written}");
    let decisions = std::fs::read_to_string(i.join(".records/decisions.jsonl")).unwrap();
    assert!(
        decisions.contains("\"note\":\"added by RUN-001 (TASK-001) to HANDOVER-001\""),
        "{decisions}"
    );
}

/// `execution.max_added_tasks` caps what the runs add to one handover.
#[test]
fn added_tasks_are_capped_per_handover() {
    let p = Project::with(3.0, 3, &[("TASK-001", "")], "sh test.sh");
    let cfg = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        text.replace("parallel: 1", "parallel: 1\n  max_added_tasks: 1"),
    )
    .unwrap();
    std::fs::write(p.marks.join("extra.md"), task("TASK-900", "TASK-001")).unwrap();
    p.stub(&per_task(
        &p,
        &format!(
            "dir=$(sed -n 's/.*task file under `\\([^`]*\\)\\/`.*/\\1/p' {m}/prompt | head -1)\n\
             if [ -n \"$dir\" ]; then mkdir -p \"$dir\" && cp {m}/extra.md \"$dir/a.md\" && cp {m}/extra.md \"$dir/b.md\"; fi",
            m = p.marks.display()
        ),
    ));

    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let e = err(&out);
    assert!(e.contains("+ TASK-002 added by RUN-001"), "{e}");
    assert!(
        e.contains("b.md from RUN-001 not added: HANDOVER-001 already has 1 added tasks"),
        "{e}"
    );
    // Told nothing once the cap is reached: TASK-002's run adds none.
    assert!(!e.contains("added by RUN-002"), "{e}");
    assert_eq!(
        states(&p, "HANDOVER-001"),
        expect(&[("TASK-001", "verified"), ("TASK-002", "verified")])
    );
}

/// A task run on its own (`--task`) adds its tasks too.
#[test]
fn a_single_task_run_adds_its_tasks() {
    let p = Project::with(3.0, 3, &[("TASK-001", "")], "sh test.sh");
    std::fs::write(p.marks.join("extra.md"), task("TASK-900", "TASK-001")).unwrap();
    p.stub(&per_task(
        &p,
        &format!(
            "dir=$(sed -n 's/.*task file under `\\([^`]*\\)\\/`.*/\\1/p' {m}/prompt | head -1)\n\
             mkdir -p \"$dir\" && cp {m}/extra.md \"$dir/a.md\"",
            m = p.marks.display()
        ),
    ));
    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    assert!(
        err(&out).contains("+ TASK-002 added by RUN-001 (TASK-001)"),
        "{}",
        err(&out)
    );
    assert!(p.root.join(".zforge/intakes/F/tasks/TASK-002.md").is_file());
}
