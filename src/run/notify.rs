//! Telling the user a handover's loop ended (`execution.notify_command`).
//!
//! The command runs once per `run_feature`, foreground or background, with
//! what ended in its environment: `ZFORGE_INTAKE`, `ZFORGE_HANDOVER`,
//! `ZFORGE_RESULT` (`verified`, `stopped` — a task or the integration ended
//! without being verified —, `interrupted` or `error`) and `ZFORGE_SUMMARY`,
//! one line for a notification. It never changes the outcome: a failing or
//! slow command only warns.

use super::feature::{FeatureState, Progress};
use std::path::Path;
use std::time::Duration;

/// Longest a notify command may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// `verified`, or `stopped` with what stopped it.
pub fn result(f: &FeatureState) -> &'static str {
    if f.is_verified() {
        "verified"
    } else {
        "stopped"
    }
}

/// One line: the handover, its result, and each task's label.
pub fn summary(f: &FeatureState) -> String {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for t in &f.tasks {
        *counts.entry(t.progress.label()).or_default() += 1;
    }
    let tasks = counts
        .iter()
        .map(|(l, n)| format!("{n} {l}"))
        .collect::<Vec<_>>()
        .join(", ");
    let stopped = f.tasks.iter().find_map(|t| match &t.progress {
        Progress::Stopped { reason, .. } => Some(format!(
            "; {}: {}",
            t.task,
            reason
                .as_deref()
                .and_then(|r| r.lines().next())
                .unwrap_or("stopped")
        )),
        _ => None,
    });
    format!(
        "{}/{} {} — tasks: {tasks}, integration {}{}",
        f.intake,
        f.handover,
        result(f),
        f.integration.label(),
        stopped.unwrap_or_default()
    )
}

/// Run the project's notify command, if it has one.
pub fn send(project_root: &Path, intake: &str, handover: &str, result: &str, summary: &str) {
    let Ok(config) = super::execute::load_config(project_root) else {
        return;
    };
    let Some(cmd) = config.execution.notify_command.as_deref() else {
        return;
    };
    if cmd.trim().is_empty() {
        return;
    }
    let mut c = std::process::Command::new("sh");
    c.arg("-c")
        .arg(cmd)
        .current_dir(project_root)
        .env("ZFORGE_INTAKE", intake)
        .env("ZFORGE_HANDOVER", handover)
        .env("ZFORGE_RESULT", result)
        .env("ZFORGE_SUMMARY", summary);
    match crate::process::run_bounded(c, None, TIMEOUT) {
        Ok(out) if out.timed_out => {
            eprintln!(
                "warning: notify_command timed out after {}s",
                TIMEOUT.as_secs()
            )
        }
        Ok(out) if out.exit_code() != 0 => {
            eprintln!("warning: notify_command exited with {}", out.exit_code())
        }
        Ok(_) => {}
        Err(e) => eprintln!("warning: notify_command did not run: {e}"),
    }
}
