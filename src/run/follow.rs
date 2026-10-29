//! What follows the user's decision (`execution.after_accept`, default
//! `run`): once an acceptance leaves the intake ready, it is handed over
//! through the same channel — the user's own terminal or message (D1) —
//! and its run is started in the background; after a `/handover` or
//! `zforge handover`, the run is started. The user reviews and accepts;
//! nothing waits for an agent to call `run_start`.

use super::feature_ops;
use crate::config::{AfterAccept, Config};
use crate::intake::handover::{self, Manifest};
use crate::intake::readiness;
use crate::intake::record::Decider;
use crate::intake::{hash, Intake};
use anyhow::Result;
use std::path::Path;

/// What [`after_accept`] did.
pub enum Follow {
    /// Nothing: turned off, files still to settle, or already handed over
    /// as it is.
    Nothing,
    /// Every file is accepted, but readiness fails: each failing problem.
    NotReady(Vec<String>),
    /// Handed over, and the run started when `after_accept` is `run`.
    HandedOver {
        manifest: Box<Manifest>,
        run: Option<Result<(String, u32)>>,
    },
}

/// After the user accepted files of `intake` through `who`: hand it over
/// and start its run when it is now ready and not yet handed over as it is.
pub fn after_accept(
    project_root: &Path,
    intake: &Intake,
    config: &Config,
    who: &Decider,
) -> Result<Follow> {
    if config.execution.after_accept == AfterAccept::None {
        return Ok(Follow::Nothing);
    }
    let r = readiness::check(intake, project_root, &[], config)?
        .with(readiness::runtime(project_root))
        .with_project(config);
    if !r.ready {
        // Files still being written or reviewed: a staged intake in
        // progress, not a refusal.
        if r.checks
            .iter()
            .any(|c| c.name == "accepted revisions" && !c.ok)
        {
            return Ok(Follow::Nothing);
        }
        return Ok(Follow::NotReady(
            r.checks
                .iter()
                .filter(|c| !c.ok)
                .flat_map(|c| c.problems.iter().map(move |p| format!("{}: {p}", c.name)))
                .collect(),
        ));
    }
    if handover::list(intake)?
        .last()
        .is_some_and(|m| m.files == r.files)
    {
        return Ok(Follow::Nothing);
    }
    let manifest = handover::create_as(intake, project_root, &[], config, &r.files, who)?;
    let run = after_handover(project_root, config, &manifest);
    Ok(Follow::HandedOver {
        manifest: Box::new(manifest),
        run,
    })
}

/// After a handover: start its run in the background when `after_accept`
/// is `run`.
pub fn after_handover(
    project_root: &Path,
    config: &Config,
    manifest: &Manifest,
) -> Option<Result<(String, u32)>> {
    (config.execution.after_accept == AfterAccept::Run).then(|| {
        feature_ops::spawn_async(
            project_root,
            &format!("{}/{}", manifest.intake, manifest.id),
        )
    })
}

/// One line for a recorded handover.
pub fn handover_line(m: &Manifest) -> String {
    format!(
        "✓ {} recorded: {} — {} file(s) pinned, baseline {} ({})",
        m.id,
        m.tasks.join(" → "),
        m.files.len(),
        m.baseline.branch,
        hash::short(&m.baseline.commit)
    )
}

/// Lines for the run [`after_handover`] started, if any.
pub fn run_lines(run: &Option<Result<(String, u32)>>) -> Vec<String> {
    match run {
        None => Vec::new(),
        Some(Ok((h, pid))) => vec![format!(
            "✓ {h} running in the background (worker {pid}); follow with `zforge run status {h}`, \
             or `zforge run wait {h} --timeout 86400` to block until it ends"
        )],
        Some(Err(e)) => vec![format!("✗ run not started: {e:#}")],
    }
}

/// Lines telling the user what [`after_accept`] did.
pub fn lines(f: &Follow) -> Vec<String> {
    match f {
        Follow::Nothing => Vec::new(),
        Follow::NotReady(problems) => {
            let mut out = vec!["not handed over yet — readiness:".to_string()];
            out.extend(problems.iter().map(|p| format!("  - {p}")));
            out
        }
        Follow::HandedOver { manifest, run } => {
            let mut out = vec![handover_line(manifest)];
            out.extend(run_lines(run));
            out
        }
    }
}
