//! Readable views of a run (MOC-B TASK-005): the timeline and the result,
//! used by `zforge run status` and written to `progress.md` / `result.md`;
//! and of a whole handover (`feature`).
//! Generated from `run.yaml` and `events.jsonl`; editing them changes
//! nothing.

use super::feature::{FeatureState, Progress};
use super::record::{Evidence, ReviewEvidence, Run, RunEvent, RunMeta, RunState, RunStatus};
use anyhow::Result;
use std::fmt::Write as _;
use std::path::Path;

pub const PROGRESS: &str = "progress.md";
pub const RESULT: &str = "result.md";

fn short(hash: &str) -> &str {
    &hash[..hash.len().min(12)]
}

/// One line per task and one for the integration check (MOC-C TASK-004).
pub fn feature(f: &FeatureState) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{} of {}", f.handover, f.intake);
    let width = f
        .tasks
        .iter()
        .map(|t| t.task.len())
        .chain([super::integrate::TASK.len()])
        .max()
        .unwrap_or(0);
    let rows = f
        .tasks
        .iter()
        .map(|t| (t.task.as_str(), &t.progress))
        .chain([(super::integrate::TASK, &f.integration)]);
    for (name, p) in rows {
        let _ = writeln!(
            out,
            "  {name:<width$}  {:<9} {}",
            p.label(),
            progress_detail(p)
        );
    }
    let _ = writeln!(
        out,
        "feature: {}",
        match &f.integration {
            Progress::Verified { run, .. } => format!("verified ({run})"),
            _ => "not verified".to_string(),
        }
    );
    out
}

fn progress_detail(p: &Progress) -> String {
    match p {
        Progress::Waiting { on } if on.is_empty() => String::new(),
        Progress::Waiting { on } => format!("on {}", on.join(", ")),
        Progress::Running { run } => run.clone(),
        Progress::Verified {
            run,
            commit,
            from,
            outdated,
            reused_from,
        } => {
            let mut d = run.clone();
            if let Some(r) = reused_from {
                let _ = write!(d, "  reuses {r}");
            }
            if let Some(c) = commit {
                let _ = write!(d, "  output {}", short(c));
            }
            if !from.is_empty() {
                let from: Vec<String> = from
                    .iter()
                    .map(|s| format!("{} ({})", s.task, s.run))
                    .collect();
                let _ = write!(d, "  from {}", from.join(" + "));
            }
            if !outdated.is_empty() {
                let _ = write!(d, "  — built on an older output of {}", outdated.join(", "));
            }
            d
        }
        Progress::Stopped { run, reason, .. } => match reason {
            Some(r) => format!("{run} — {}", r.lines().next().unwrap_or_default()),
            None => run.clone(),
        },
        Progress::Blocked { by } => format!("by {}", by.join(", ")),
    }
}

/// One line per event.
/// " (up to $X)" for an older run that had an allotment.
fn up_to(allotted: Option<f64>) -> String {
    allotted
        .map(|a| format!(" (up to ${a:.2})"))
        .unwrap_or_default()
}

/// A call that reported no cost: an older run counted its allotment.
fn cost_unknown(allotted: Option<f64>) -> String {
    match allotted {
        Some(a) => format!("cost unknown (counted ${a:.2})"),
        None => "cost unknown".to_string(),
    }
}

pub fn event_line(e: &RunEvent) -> String {
    let t = e.at().format("%H:%M:%S");
    match e {
        RunEvent::Started { pid, .. } => format!("{t} started (worker {pid})"),
        RunEvent::AttemptStarted {
            n, allotted_usd, ..
        } => format!("{t} attempt {n} started{}", up_to(*allotted_usd)),
        RunEvent::Attempt {
            n,
            exit_code,
            cost_usd,
            allotted_usd,
            ..
        } => format!(
            "{t} attempt {n} finished, exit {exit_code}, {}",
            match cost_usd {
                Some(c) => format!("${c:.2}"),
                None => cost_unknown(*allotted_usd),
            }
        ),
        RunEvent::VerifyStarted { .. } => format!("{t} verifying"),
        RunEvent::ReviewStarted { allotted_usd, .. } => {
            format!("{t} review started{}", up_to(*allotted_usd))
        }
        RunEvent::Reviewed {
            approved,
            cost_usd,
            allotted_usd,
            findings,
            ..
        } => format!(
            "{t} review {}, {}{}",
            if *approved {
                "approved"
            } else {
                "asked for changes"
            },
            match cost_usd {
                Some(c) => format!("${c:.2}"),
                None => cost_unknown(*allotted_usd),
            },
            if findings.is_empty() {
                String::new()
            } else {
                format!(": {}", findings.join("; "))
            }
        ),
        RunEvent::Verified {
            candidate,
            commit,
            tests_changed,
            evidence,
            ..
        } => format!(
            "{t} verified — candidate {}{}{}{}",
            short(candidate),
            output_note(commit.as_deref()),
            tests_note(tests_changed),
            evidence_note(evidence.as_ref())
        ),
        RunEvent::VerifyFailed {
            candidate,
            failed_tests,
            ..
        } => format!(
            "{t} verification failed{}{}",
            candidate
                .as_deref()
                .map(|c| format!(" — candidate {}", short(c)))
                .unwrap_or_default(),
            if failed_tests.is_empty() {
                String::new()
            } else {
                format!(": {}", failed_tests.join(", "))
            }
        ),
        RunEvent::Blocked { reason, .. } => format!("{t} blocked — {reason}"),
        RunEvent::Failed { reason, .. } => format!("{t} failed — {reason}"),
        RunEvent::Cancelled { reason, .. } => format!("{t} cancelled — {reason}"),
        RunEvent::Reused {
            from_run,
            from_handover,
            candidate,
            commit,
            ..
        } => format!(
            "{t} reused {from_run} of {from_handover} — candidate {}, output {}",
            short(candidate),
            short(commit)
        ),
    }
}

fn output_note(commit: Option<&str>) -> String {
    commit
        .map(|c| format!(", output {}", short(c)))
        .unwrap_or_default()
}

/// Header lines: what the run is and where it stands.
pub fn summary(meta: &RunMeta, state: &RunState) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} — {} of {}/{}: {}{}",
        meta.id,
        meta.task,
        meta.intake,
        meta.handover,
        state.status.as_str(),
        state
            .reason
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default()
    );
    let _ = writeln!(out, "  branch {}", meta.branch);
    let _ = writeln!(
        out,
        "  worktree {}{}",
        meta.worktree.display(),
        if meta.worktree.exists() {
            ""
        } else {
            " (removed; the branch keeps the work)"
        }
    );
    if let Some(start) = &meta.start {
        let from: Vec<String> = start
            .from
            .iter()
            .map(|s| format!("{} ({}, {})", s.task, s.run, short(&s.commit)))
            .collect();
        if !from.is_empty() {
            let _ = writeln!(out, "  starts from {}", from.join(" + "));
        }
        if let Some(p) = &start.previous {
            let _ = writeln!(
                out,
                "  continues from {} ({} of {}, {})",
                p.task,
                p.run,
                p.handover,
                short(&p.commit)
            );
        }
    }
    if let Some(checks) = &meta.checks {
        let from = format!("{:?}", checks.from).to_lowercase();
        let _ = writeln!(out, "  checks (from {from}):");
        for c in &checks.commands {
            let _ = writeln!(out, "    $ {c}");
        }
    }
    let _ = writeln!(
        out,
        "  baseline {}, manifest {}",
        short(&meta.baseline_commit),
        short(&meta.manifest_sha256)
    );
    let _ = writeln!(
        out,
        "  {}spent ${:.2}{}; {} attempt(s), {} verification(s)",
        meta.budget_usd
            .map(|b| format!("budget ${b:.2}, "))
            .unwrap_or_default(),
        state.cost_usd,
        state
            .in_flight_usd
            .map(|u| format!(" (incl. ${u:.2} for an attempt in flight)"))
            .unwrap_or_default(),
        state.attempts,
        state.verifications
    );
    if let Some(c) = &state.last_candidate {
        let _ = writeln!(out, "  last candidate {c}");
    }
    if let Some(o) = &state.output {
        let _ = writeln!(out, "  output {o} on {}", meta.branch);
    }
    for line in evidence_lines(state) {
        let _ = writeln!(out, "  {line}");
    }
    if let Some(r) = &meta.retry_of {
        let _ = writeln!(out, "  retry of {r}");
    }
    out
}

pub fn timeline(events: &[RunEvent]) -> String {
    events
        .iter()
        .map(|e| format!("  {}\n", event_line(e)))
        .collect()
}

/// The contract the run was given, as the handover pins it. Read from the
/// manifest for display only — a run's own verification of those hashes
/// happened before it started.
fn contract_files(project_root: &Path, meta: &RunMeta) -> Vec<String> {
    let path = project_root
        .join(".zforge/intakes")
        .join(&meta.intake)
        .join(".records/handovers")
        .join(format!("{}.json", meta.handover));
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(manifest) = serde_json::from_str::<crate::intake::handover::Manifest>(&text) else {
        return Vec::new();
    };
    manifest
        .files
        .iter()
        .map(|f| format!("{} rev {} {}", f.file, f.revision, short(&f.sha256)))
        .collect()
}

/// What a pass excused or left unchecked, in one clause (V153-003).
fn evidence_note(evidence: Option<&Evidence>) -> String {
    let Some(e) = evidence else {
        return String::new();
    };
    let mut parts = Vec::new();
    if e.no_op() {
        parts.push("no change, the review found the task already met".to_string());
    }
    if !e.baseline_tolerated.is_empty() {
        parts.push(format!(
            "failing before the change too: {}",
            e.baseline_tolerated.join(", ")
        ));
    }
    if !e.not_checked.is_empty() {
        parts.push(format!("not checked: {}", e.not_checked.join(", ")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join("; "))
    }
}

/// The evidence lines of a verified run's summary (V153-003): what was run,
/// what was excused or left unchecked, the review and the change. A run
/// verified before it was recorded says so instead of looking clean.
pub fn evidence_lines(state: &RunState) -> Vec<String> {
    if state.status != RunStatus::Verified {
        return Vec::new();
    }
    if let Some(from) = &state.reused_from {
        return vec![format!("evidence: as recorded on {from}")];
    }
    let Some(e) = &state.evidence else {
        return vec!["evidence: unknown (verified before zforge recorded it)".to_string()];
    };
    let mut out = Vec::new();
    let scope = if e.packages.is_empty() {
        "whole".to_string()
    } else {
        format!(
            "narrowed to {} package(s) the change reaches",
            e.packages.len()
        )
    };
    for c in &e.commands {
        out.push(format!("verified by `{c}` ({scope})"));
    }
    let known: Vec<&String> = state
        .tolerated
        .iter()
        .filter(|t| !e.baseline_tolerated.contains(t))
        .collect();
    if known.is_empty() && e.baseline_tolerated.is_empty() && e.not_checked.is_empty() {
        out.push("tests: every test the command ran passed".to_string());
    }
    if !known.is_empty() {
        out.push(format!(
            "tests: known failures not counted: {}",
            known
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !e.baseline_tolerated.is_empty() {
        out.push(format!(
            "tests: failing the same way before the change, not counted: {}",
            e.baseline_tolerated.join(", ")
        ));
    }
    if !e.not_checked.is_empty() {
        out.push(format!(
            "not checked (tests never ran; on the known-failure list): {}",
            e.not_checked.join(", ")
        ));
    }
    out.push(match &e.review {
        ReviewEvidence::Approved { why } => format!("review: approved ({why})"),
        ReviewEvidence::Skipped { why } => format!("review: skipped ({why})"),
        ReviewEvidence::Unknown => "review: unknown".to_string(),
    });
    if !e.decisions.is_empty() {
        out.push(format!(
            "decisions: {}",
            e.decisions
                .iter()
                .map(|d| match d.note.is_empty() {
                    true => format!("{} {}", d.id, d.status.as_str()),
                    false => format!("{} {} ({})", d.id, d.status.as_str(), d.note),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    match e.changed_files {
        Some(0) => out.push("change: none — the review found the task already met".to_string()),
        Some(n) => out.push(format!("change: {n} file(s) since the task started")),
        None => {}
    }
    out
}

/// The protected tests a pass updated (`tasks: agent`), for the reader.
fn tests_note(tests: &[String]) -> String {
    match tests {
        [] => String::new(),
        t => format!("; updated protected tests: {}", t.join(", ")),
    }
}

/// Verifications, newest last, with the candidate each tested.
fn verifications(events: &[RunEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            RunEvent::Verified {
                candidate,
                commit,
                tests_changed,
                evidence,
                ..
            } => Some(format!(
                "passed — candidate {}{}{}{}",
                short(candidate),
                output_note(commit.as_deref()),
                tests_note(tests_changed),
                evidence_note(evidence.as_ref())
            )),
            RunEvent::VerifyFailed {
                candidate,
                failed_tests,
                ..
            } => Some(format!(
                "failed{}{}",
                candidate
                    .as_deref()
                    .map(|c| format!(" — candidate {}", short(c)))
                    .unwrap_or_default(),
                if failed_tests.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", failed_tests.join(", "))
                }
            )),
            _ => None,
        })
        .collect()
}

/// Regenerate `progress.md` and `result.md`.
pub fn write(project_root: &Path, run: &Run, state: &RunState) -> Result<()> {
    let meta = run.meta()?;
    let events = run.events()?;
    let note =
        "<!-- Generated from run.yaml and events.jsonl by zforge; editing it changes nothing. -->";
    let progress = format!(
        "# {} progress\n\n{note}\n\n```text\n{}```\n",
        meta.id,
        timeline(&events)
    );
    crate::fs::write_atomic(&run.dir.join(PROGRESS), progress.as_bytes())?;
    let mut result = format!(
        "# {} result\n\n{note}\n\n```text\n{}```\n\n## Contract\n\n",
        meta.id,
        summary(&meta, state)
    );
    for f in contract_files(project_root, &meta) {
        result.push_str(&format!("- {f}\n"));
    }
    result.push_str("\n## Verifications\n\n");
    let runs = verifications(&events);
    if runs.is_empty() {
        result.push_str("None.\n");
    }
    for (i, v) in runs.iter().enumerate() {
        result.push_str(&format!("{}. {v}\n", i + 1));
    }
    crate::fs::write_atomic(&run.dir.join(RESULT), result.as_bytes())
}
