#![cfg(unix)]
//! Known failures in run verification (ONBOARD TASK-011; REQ-010, business
//! rule 8), end to end through the real binary with a stub agent that
//! changes nothing the tests see (it leaves a note, so the pass is not
//! empty — V153-001): a run whose test command fails only pinned known tests
//! still verifies, tolerating them; one that also fails an unknown test
//! still fails, naming only that one; unreadable output still fails
//! regardless of the known list; and a handover with no known failures
//! carries neither new field at all.

#[path = "support/run_project.rs"]
mod run_project;

use run_project::*;

/// A test command whose output the "rust" parser can read: `test.sh` is
/// replaced (and committed, so the run's worktree sees it) with `script`,
/// the project's language is switched to "rust" so `run_with_language` can
/// parse test names out of it, `known` is recorded as the project's
/// known-failure list, and the intake is handed over again so the new
/// handover (`HANDOVER-002`) pins that list against the updated baseline
/// (TASK-006).
fn known_project(known: &[&str], script: &str) -> Project {
    known_project_with(known, script, "sh test.sh")
}

/// [`known_project`] with `integration` as the breakdown's check.
fn known_project_with(known: &[&str], script: &str, integration: &str) -> Project {
    let p = Project::with(3.0, 2, &[("TASK-001", "")], integration);
    std::fs::write(p.root.join("test.sh"), script).unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "known-setup",
    ]);

    let config_path = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&config_path).unwrap();
    std::fs::write(
        &config_path,
        // Only the pinned list here: comparing with the baseline would
        // tolerate every failure the committed script has.
        format!(
            "{}  baseline_compare: false\n",
            text.replace("language: shell", "language: rust")
        ),
    )
    .unwrap();

    let config = zforge::config::load_from(&config_path).unwrap();
    let k = zforge::knowledge::Knowledge::open(&config);
    std::fs::create_dir_all(&k.dir).unwrap();
    zforge::knowledge::known::record_known(
        &k,
        &known.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        None,
    )
    .unwrap();
    p.hand_over_again();
    p
}

const FAILS_TEST_A: &str =
    "#!/bin/sh\necho \"test TestA ... FAILED\"\necho \"test result: FAILED.\"\nexit 1\n";

const FAILS_TEST_A_AND_LOGIN: &str = "#!/bin/sh\necho \"test TestA ... FAILED\"\necho \"test TestLogin ... FAILED\"\necho \"test result: FAILED.\"\nexit 1\n";

const UNREADABLE_FAILURE: &str = "#!/bin/sh\necho boom\nexit 1\n";

/// What the stub agent changes: a file no test reads.
const WORK: &str = "echo work >> notes.txt\n";

/// AC-01 and AC-04: a run failing only known tests verifies, recording what
/// it tolerated and which known test it found not failing; `zforge status`
/// then suggests dropping the recovered one.
#[test]
fn tolerates_known_failures_and_flags_a_recovered_one() {
    let p = known_project(&["TestA", "TestB"], FAILS_TEST_A);
    p.stub(&format!("{WORK}cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));

    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    assert_eq!(verified["tolerated"], serde_json::json!(["TestA"]));
    assert_eq!(verified["known_passing"], serde_json::json!(["TestB"]));

    let text = String::from_utf8_lossy(&p.zforge(&["status"]).stdout).into_owned();
    assert!(text.contains("TestB"), "{text}");
    assert!(text.contains("known failures now passing"), "{text}");
}

/// AC-02: a run also failing a test that is not known still fails, and
/// names only that test — both in why it failed and in the feedback the
/// next attempt's prompt carries.
#[test]
fn fails_naming_only_the_unknown_test() {
    let p = known_project(&["TestA"], FAILS_TEST_A_AND_LOGIN);
    p.stub(&format!("{WORK}cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(!out.status.success());

    let failed = p.last("RUN-001");
    assert_eq!(failed["event"], "failed");
    let reason = failed["reason"].as_str().unwrap();
    assert!(reason.contains("TestLogin"), "{failed}");
    assert!(!reason.contains("TestA"), "{failed}");
    assert_eq!(p.count("RUN-001", "attempt"), 2, "both attempts ran");

    // The second attempt's prompt carries the first verification's
    // feedback: the `Failing:` summary names TestLogin only (the raw test
    // output further down still shows everything, for context).
    let prompt = std::fs::read_to_string(p.marks.join("prompt")).unwrap();
    let failing_line = prompt
        .lines()
        .find(|l| l.starts_with("Failing:"))
        .unwrap_or_else(|| panic!("no `Failing:` line in the prompt:\n{prompt}"));
    assert_eq!(failing_line, "Failing: TestLogin");
}

/// AC-03: output the runner cannot read any failing test name from still
/// fails, known list or not — a known list never turns silence into a pass.
#[test]
fn unreadable_output_still_fails() {
    let p = known_project(&["TestA"], UNREADABLE_FAILURE);
    p.stub(&format!("{WORK}cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(!out.status.success());
    assert_eq!(p.last("RUN-001")["event"], "failed");
}

/// AC-05: a handover with no known failures verifies exactly as before —
/// the `verified` event carries neither `tolerated` nor `known_passing`.
#[test]
fn no_known_failures_means_no_new_fields_on_the_event() {
    let p = Project::new(3.0, 3);
    p.stub(&fix_and_report());

    let out = p.zforge(&["run", "HANDOVER-001", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));

    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    assert!(verified.get("tolerated").is_none(), "{verified}");
    assert!(verified.get("known_passing").is_none(), "{verified}");
}

/// Without a known list, what fails on the run's start commit too is not
/// the run's: a run failing only those verifies, recording them as
/// tolerated.
#[test]
fn a_failure_already_on_the_baseline_is_tolerated() {
    let p = Project::with(3.0, 2, &[("TASK-001", "")], "sh test.sh");
    std::fs::write(p.root.join("test.sh"), FAILS_TEST_A).unwrap();
    rust_and_commit(&p);
    p.hand_over_again();
    p.stub(&format!("{WORK}cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    assert_eq!(verified["tolerated"], serde_json::json!(["TestA"]));
    assert!(
        err(&out).contains("also fail the same way before this change"),
        "{}",
        err(&out)
    );
}

/// A failure the run brought is still the run's.
#[test]
fn a_new_failure_is_not_tolerated() {
    let p = Project::with(3.0, 1, &[("TASK-001", "")], "sh test.sh");
    std::fs::write(p.root.join("test.sh"), FAILS_TEST_A).unwrap();
    rust_and_commit(&p);
    p.hand_over_again();
    // The agent's change makes TestLogin fail as well.
    p.stub(&format!(
        "printf '%s' '{}' > test.sh\ncat {FIXTURE}",
        FAILS_TEST_A_AND_LOGIN
            .replace('\n', "\\n")
            .replace('"', "\\\"")
    ));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let reason = p.last("RUN-001")["reason"].as_str().unwrap().to_string();
    assert!(
        reason.contains("TestLogin") || reason.contains("test.sh"),
        "{reason}"
    );
}

/// Parse the stub's output as cargo's, and commit the test script.
fn rust_and_commit(p: &Project) {
    let config_path = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&config_path).unwrap();
    std::fs::write(
        &config_path,
        text.replace("language: shell", "language: rust"),
    )
    .unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "baseline-setup",
    ]);
}

/// The integration's test command failing only where the baseline fails
/// too passes, and its log says why.
#[test]
fn an_integration_failing_only_like_the_baseline_passes() {
    let p = Project::with(3.0, 2, &[("TASK-001", "")], "sh test.sh");
    std::fs::write(p.root.join("test.sh"), FAILS_TEST_A).unwrap();
    rust_and_commit(&p);
    p.hand_over_again();
    p.stub(&format!("{WORK}cat {FIXTURE}"));

    let out = p.zforge(&["run", "HANDOVER-002"]);
    assert!(out.status.success(), "{}", err(&out));
    let log = std::fs::read_to_string(p.run_dir("RUN-002").join("checks.log")).unwrap();
    assert!(
        log.contains("failing the same way on the baseline"),
        "{log}"
    );
    assert!(log.contains("TestA"), "{log}");
}

/// core-user-service RUN-177/183: the breakdown's own check runs the test
/// program on fewer packages; the known failure its tasks were verified
/// with does not fail the integration.
#[test]
fn an_integration_check_of_its_own_tolerates_the_pinned_known_failures() {
    let p = known_project_with(
        &["TestA"],
        FAILS_TEST_A,
        "```bash\nsh test.sh -count=1\n```",
    );
    p.stub(&format!("{WORK}cat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-002"]);
    assert!(out.status.success(), "{}", err(&out));
    let integration = p.last("RUN-002");
    assert_eq!(integration["event"], "verified");
    assert_eq!(integration["tolerated"], serde_json::json!(["TestA"]));
    let log = std::fs::read_to_string(p.run_dir("RUN-002").join("checks.log")).unwrap();
    assert!(log.contains("known failures: TestA"), "{log}");
}

/// A failure that list does not name still fails it, and so does a line
/// that runs more than the test program.
#[test]
fn an_integration_check_of_its_own_fails_on_anything_else() {
    // With an argument, as the check runs it, TestLogin fails too.
    let more = FAILS_TEST_A.replace(
        "echo \"test result",
        "[ -n \"$1\" ] && echo \"test TestLogin ... FAILED\"\necho \"test result",
    );
    for (script, check) in [
        (more.as_str(), "sh test.sh -count=1"),
        (FAILS_TEST_A, "sh test.sh && true"),
    ] {
        let p = known_project_with(&["TestA"], script, &format!("```bash\n{check}\n```"));
        p.stub(&format!("{WORK}cat {FIXTURE}"));
        let out = p.zforge(&["run", "HANDOVER-002"]);
        assert!(!out.status.success(), "{check}");
        assert_eq!(p.last("RUN-002")["event"], "failed", "{check}");
    }
}

// ─── V153-002: a package whose tests never ran ──────────────────────────────

/// `go test` output: package `a` cannot be set up (on the baseline too),
/// `b` passes.
const GO_SETUP_FAILED: &str = "#!/bin/sh\n\
echo '# ex.com/m/a'\n\
echo 'a/a.go:3:2: no required module provides package ex.com/proto/v1'\n\
printf 'FAIL\\tex.com/m/a [setup failed]\\n'\n\
printf 'ok  \\tex.com/m/b\\t0.1s\\n'\n\
echo FAIL\n\
exit 1\n";

const SETUP_FAILED: &str = "ex.com/m/a [setup failed]";

/// A project whose test command prints [`GO_SETUP_FAILED`], read as Go,
/// with `known` recorded and pinned by HANDOVER-002; `integration` is the
/// breakdown's check.
fn setup_failed_project(known: &[&str], integration: &str) -> Project {
    let p = Project::with(3.0, 2, &[("TASK-001", "")], integration);
    std::fs::write(p.root.join("test.sh"), GO_SETUP_FAILED).unwrap();
    let config_path = p.root.join(".zforge/config.yaml");
    let text = std::fs::read_to_string(&config_path).unwrap();
    std::fs::write(
        &config_path,
        text.replace("language: shell", "language: go"),
    )
    .unwrap();
    p.git(&["add", "-A"]);
    p.git(&[
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "-qm",
        "setup-failed",
    ]);
    if !known.is_empty() {
        let config = zforge::config::load_from(&config_path).unwrap();
        let k = zforge::knowledge::Knowledge::open(&config);
        std::fs::create_dir_all(&k.dir).unwrap();
        zforge::knowledge::known::record_known(
            &k,
            &known.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            None,
        )
        .unwrap();
    }
    p.hand_over_again();
    p
}

/// E-002 (RUN-154/156/160): the same `[setup failed]` on the start commit
/// no longer makes the pass; the reason names the package and how to
/// record it if it is the environment's.
#[test]
fn a_setup_failure_on_the_baseline_too_is_not_verified() {
    let p = setup_failed_project(&[], "sh test.sh");
    p.stub(&format!("{WORK}cat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(!out.status.success());
    let end = p.last("RUN-001");
    assert_eq!(end["event"], "failed", "{:?}", p.events("RUN-001"));
    let reason = end["reason"].as_str().unwrap();
    assert!(reason.contains(SETUP_FAILED), "{reason}");
    assert_eq!(p.count("RUN-001", "verified"), 0);
    let failed = p
        .events("RUN-001")
        .into_iter()
        .find(|e| e["event"] == "verify_failed")
        .unwrap();
    assert!(
        failed["failed_tests"]
            .to_string()
            .contains("zforge onboard baseline --known"),
        "{failed}"
    );
}

/// The user recorded the package as the environment's: outside a narrowed
/// command it is not checked — recorded so, never as tolerated.
#[test]
fn a_known_setup_failure_is_recorded_as_not_checked() {
    let p = setup_failed_project(&[SETUP_FAILED], "sh test.sh");
    p.stub(&format!("{WORK}cat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-002", "--task", "TASK-001"]);
    assert!(out.status.success(), "{}", err(&out));
    let verified = p.last("RUN-001");
    assert_eq!(verified["event"], "verified");
    assert!(verified.get("tolerated").is_none(), "{verified}");
    assert_eq!(
        verified["evidence"]["not_checked"],
        serde_json::json!([SETUP_FAILED])
    );
    let text =
        String::from_utf8_lossy(&p.zforge(&["run", "status", "RUN-001"]).stdout).into_owned();
    assert!(text.contains("not checked"), "{text}");
}

/// The integration's test command follows the same rule as a task's.
#[test]
fn an_integration_with_a_setup_failure_is_judged_like_a_task() {
    let p = setup_failed_project(&[SETUP_FAILED], "sh test.sh");
    p.stub(&format!("{WORK}cat {FIXTURE}"));
    let out = p.zforge(&["run", "HANDOVER-002"]);
    assert!(out.status.success(), "{}", err(&out));
    let integration = p.last("RUN-002");
    assert_eq!(integration["event"], "verified");
    assert_eq!(
        integration["evidence"]["not_checked"],
        serde_json::json!([SETUP_FAILED])
    );
    let log = std::fs::read_to_string(p.run_dir("RUN-002").join("checks.log")).unwrap();
    assert!(log.contains("not checked"), "{log}");
}

/// E-005 (RUN-164): an assertion failure next to a refused connection is
/// the code's — failed, not `infra:`, and not retried as the environment.
#[test]
fn an_assertion_failure_is_never_called_infrastructure() {
    let p = Project::with(3.0, 2, &[("TASK-001", "")], "```bash\nsh check.sh\n```");
    p.stub(&format!(
        "printf '#!/bin/sh\\necho \"--- FAIL: TestRepo (0.01s)\"\\necho \"    repo_test.go:9: want 1, got 0\"\\necho \"dial tcp 127.0.0.1:5432: connection refused\"\\necho FAIL\\nexit 1\\n' > check.sh\n{}",
        fix_and_report()
    ));
    let out = p.zforge(&["run", "HANDOVER-001"]);
    assert!(!out.status.success());
    let integration = p.zforge(&["run", "list", "--json"]).stdout;
    let runs: serde_json::Value = serde_json::from_slice(&integration).unwrap();
    let id = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["meta"]["kind"] == "integration")
        .and_then(|r| r["meta"]["id"].as_str())
        .unwrap()
        .to_string();
    let end = p.last(&id);
    assert_eq!(end["event"], "failed");
    let reason = end["reason"].as_str().unwrap();
    assert!(!reason.starts_with("infra: "), "{reason}");
    let log = std::fs::read_to_string(p.run_dir(&id).join("checks.log")).unwrap();
    assert!(!log.contains("retrying"), "{log}");
}
