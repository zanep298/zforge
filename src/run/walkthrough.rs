//! `zforge run walkthrough <HANDOVER>`: what a handover built, explained.
//!
//! A verified integration proves the code right; it does not make the user
//! understand it. Once the integration is verified, one read-only agent
//! call — the `review` phase's model, in a throwaway detached worktree at
//! the integration's output — walks the change in execution order, grouped
//! by requirement and binding decision rather than by file, and cites
//! `path:line` for what it says. zforge opens every citation in the output
//! commit: one that names no such file or line is listed as unconfirmed,
//! so the walkthrough cannot rest on code that is not there.
//!
//! The result is a generated view (`<integration run>/walkthrough.md`),
//! like `result.md`: no decision, no state, and no event in the run's log.

use super::contract::{load_handover, Handover};
use super::feature::{self, Progress};
use super::record::Run;
use super::{git, worktree};
use crate::config::Config;
use crate::intake::STAGES;
use crate::orchestrator::{headless_args, model_args, spawn};
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const TEMPLATE: &str = include_str!("../../templates/walkthrough.tmpl");
pub const FILE: &str = "walkthrough.md";
const RUNNER: &str = "claude";
/// The walkthrough's agent reads; it never edits. The worktree is thrown
/// away either way, and a call that left it changed does not count.
const DISALLOWED_TOOLS: &str = "Edit,Write,NotebookEdit";
/// Words the walkthrough may take: something to read in one sitting.
const WORDS: usize = 900;
/// Lines of `git diff --stat` shown in the prompt.
const STAT_LINES: usize = 80;

#[derive(Debug)]
pub struct Walkthrough {
    /// `<INTAKE>/HANDOVER-nnn`.
    pub handover: String,
    /// The integration run whose output it explains.
    pub run: String,
    pub path: PathBuf,
    /// The file's text.
    pub text: String,
    pub cost_usd: Option<f64>,
    /// Citations that name no file or line of the output.
    pub unconfirmed: Vec<String>,
}

/// One `path:line` or `path:line-line` in a text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Citation {
    pub path: String,
    pub from: usize,
    pub to: usize,
}

impl std::fmt::Display for Citation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.from == self.to {
            true => write!(f, "{}:{}", self.path, self.from),
            false => write!(f, "{}:{}-{}", self.path, self.from, self.to),
        }
    }
}

/// Every distinct citation in `text`: a path with a file extension, a
/// colon and a line or a line range. URLs and times (`12:30`) are not.
pub fn citations(text: &str) -> Vec<Citation> {
    static R: OnceLock<Regex> = OnceLock::new();
    let re = R.get_or_init(|| {
        Regex::new(r"([A-Za-z0-9_@+][A-Za-z0-9_@+./-]*\.[A-Za-z0-9_]+):(\d+)(?:\s*[-–]\s*(\d+))?")
            .expect("static regex")
    });
    let mut out = BTreeSet::new();
    for c in re.captures_iter(text) {
        let whole = c.get(0).expect("match");
        // `https://host.tld:8080` is no citation.
        if text[..whole.start()].ends_with("//") {
            continue;
        }
        let Ok(from) = c[2].parse::<usize>() else {
            continue;
        };
        let to = c
            .get(3)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(from);
        out.insert(Citation {
            path: c[1].trim_start_matches("./").to_string(),
            from,
            to,
        });
    }
    out.into_iter().collect()
}

/// The citations of `text` that do not hold: `lines_of(path)` is the
/// number of lines the file has in the output, `None` when it has no such
/// file.
pub fn unconfirmed(text: &str, mut lines_of: impl FnMut(&str) -> Option<usize>) -> Vec<String> {
    citations(text)
        .into_iter()
        .filter_map(|c| match lines_of(&c.path) {
            None => Some(format!("{c} — no such file in the output")),
            Some(n) if c.from == 0 || c.to < c.from || c.to > n => {
                Some(format!("{c} — the file has {n} line(s)"))
            }
            Some(_) => None,
        })
        .collect()
}

/// The accepted stages the user decided (01–03), as pinned.
fn stage_context(h: &Handover) -> String {
    STAGES
        .iter()
        .take(3)
        .filter_map(|s| h.files.iter().find(|f| f.file == *s))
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

fn prompt(h: &Handover, base: &str, output: &str, stat: &str) -> String {
    let lines: Vec<&str> = stat.lines().collect();
    let stat = match lines.len() > STAT_LINES {
        // The summary line is last; keep it.
        true => format!(
            "{}\n… and {} more\n{}",
            lines[..STAT_LINES - 1].join("\n"),
            lines.len() - STAT_LINES,
            lines[lines.len() - 1]
        ),
        false => lines.join("\n"),
    };
    TEMPLATE
        .replace("{{intake_id}}", &h.intake)
        .replace("{{handover_id}}", &h.manifest.id)
        .replace("{{base}}", base)
        .replace("{{output}}", output)
        .replace("{{stat}}", &stat)
        .replace("{{words}}", &WORDS.to_string())
        .replace("{{stage_context}}", &stage_context(h))
}

/// Explain what handover `handover_id` built. Refuses until its
/// integration is verified: only then is there one output to explain.
pub fn walkthrough(project_root: &Path, config: &Config, handover_id: &str) -> Result<Walkthrough> {
    let h = load_handover(project_root, handover_id)?;
    let name = format!("{}/{}", h.intake, h.manifest.id);
    let state = feature::load(project_root, handover_id)?;
    let Progress::Verified {
        run: run_id,
        commit: Some(output),
        ..
    } = state.integration
    else {
        bail!(
            "{name}: the integration is {}, not verified — there is no output to explain yet \
             (`zforge run status {name}`)",
            state.integration.label()
        );
    };
    let run = Run::open(project_root, &run_id)?;
    let base = run.meta()?.baseline_commit;
    // What the change is, seen from the project's place in the repository.
    let stat = git::ok(
        project_root,
        &[
            "diff",
            "--stat",
            "--relative",
            &base,
            &output,
            "--",
            ".",
            ":(exclude).zforge",
        ],
    )
    .with_context(|| format!("diff {base}..{output}"))?;
    if stat.trim().is_empty() {
        bail!("{name}: the integration's output changes no file since {base}");
    }
    let text = prompt(&h, &base, &output, &stat);

    let registry = crate::registry::io::load()?;
    let mut spec = registry
        .resolved_agent(RUNNER, project_root)
        .ok_or_else(|| anyhow!("runner `{RUNNER}` is not in the registry; run `zforge init`"))?;
    let mut args = headless_args::headless_args_for_agent(RUNNER);
    args.append(&mut spec.args);
    args.push("--disallowedTools".into());
    args.push(DISALLOWED_TOOLS.into());
    let models = crate::config::load_models_from_root(project_root);
    if let Some(model) = crate::fs::reader::agent_model_for_phase_with_models(
        &config.agents_dir(),
        RUNNER,
        "review",
        models.as_ref(),
    ) {
        args.extend(model_args::model_args_for_agent(RUNNER, &model));
    }
    spec.args = args;

    // A detached checkout of the output: the user's checkout is not
    // touched, and nothing the call does survives it.
    let dir = worktree::path_for(project_root, &format!("walkthrough-{run_id}"));
    let dir_s = dir.to_string_lossy().into_owned();
    worktree::ensure_ignored(project_root)?;
    if dir.exists() {
        let _ = git::run(project_root, &["worktree", "remove", "--force", &dir_s]);
    }
    git::ok(
        project_root,
        &["worktree", "add", "--detach", &dir_s, &output],
    )
    .with_context(|| format!("check out {output} for the walkthrough"))?;
    let prefix = git::ok(project_root, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let work_dir = dir.join(prefix.trim());

    eprintln!("{name}: walking through the output of {run_id}");
    let called = (|| -> Result<(spawn::SpawnOutcome, bool)> {
        let out =
            spawn::spawn_agent_in(&spec, &text, config.execution.agent_timeout_secs, &work_dir)
                .context("spawn the walkthrough agent")?;
        Ok((out, git::is_clean(&dir).unwrap_or(false)))
    })();
    let _ = git::run(project_root, &["worktree", "remove", "--force", &dir_s]);
    let _ = git::run(project_root, &["worktree", "prune"]);
    let (out, clean) = called?;

    if out.timed_out {
        bail!(
            "the walkthrough timed out after {}s (execution.agent_timeout_secs)",
            config.execution.agent_timeout_secs
        );
    }
    let result = crate::knowledge::draft::extract_result(&out.stdout);
    if out.exit_code != 0 || result.is_error {
        bail!(
            "the walkthrough agent failed (exit {}){}",
            out.exit_code,
            result.message.map(|m| format!(": {m}")).unwrap_or_default()
        );
    }
    if !clean {
        bail!("the walkthrough agent changed files in its checkout; its answer does not count");
    }
    let answer = result.text.trim();
    if answer.is_empty() {
        bail!("the walkthrough agent gave no answer");
    }

    // Every citation is opened in the output commit, from the project's
    // place in the repository.
    let unconfirmed = unconfirmed(answer, |path| {
        let out = git::run(project_root, &["show", &format!("{output}:./{path}")]).ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).lines().count())
    });
    if citations(answer).is_empty() {
        bail!("the walkthrough cites no `path:line`; nothing in it can be checked");
    }

    let mut text = format!(
        "<!-- Generated by `zforge run walkthrough {name}` from the output of {run_id} \
         ({output}), changes since {base}. A reading aid, not a record. -->\n\n{answer}\n"
    );
    if !unconfirmed.is_empty() {
        text.push_str(
            "\n## Citations zforge could not confirm\n\nThese do not exist in the output; do \
             not rely on the sentences that cite them.\n\n",
        );
        for u in &unconfirmed {
            text.push_str(&format!("- `{u}`\n"));
        }
    }
    let path = run.dir.join(FILE);
    crate::fs::write_atomic(&path, text.as_bytes())?;
    Ok(Walkthrough {
        handover: name,
        run: run_id,
        path,
        text,
        cost_usd: result.cost_usd,
        unconfirmed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citations_are_paths_with_a_line_or_a_range() {
        let text = "Flow: `handler.go:41` Claim → `internal/promo/service.go:58-70` Claim.\n\
                    See ./src/a.rs:3, again handler.go:41, at 12:30, https://x.io:8080/a and \
                    D-1: kept. `Makefile:3` has no extension.";
        let got: Vec<String> = citations(text).iter().map(|c| c.to_string()).collect();
        assert_eq!(
            got,
            [
                "handler.go:41",
                "internal/promo/service.go:58-70",
                "src/a.rs:3"
            ]
        );
    }

    #[test]
    fn a_citation_holds_only_inside_an_existing_file() {
        let lines = |path: &str| match path {
            "a.go" => Some(10),
            _ => None,
        };
        assert!(unconfirmed("a.go:1 and a.go:4-10", lines).is_empty());
        assert_eq!(
            unconfirmed("a.go:11, a.go:9-12, a.go:0, b.go:1", lines),
            [
                "a.go:0 — the file has 10 line(s)",
                "a.go:9-12 — the file has 10 line(s)",
                "a.go:11 — the file has 10 line(s)",
                "b.go:1 — no such file in the output",
            ]
        );
    }

    #[test]
    fn the_prompt_asks_for_execution_order_and_checkable_citations() {
        for rule in [
            "Do not\nchange any file",
            "execution order",
            "path:line",
            "## Outside the design",
            "## Check yourself",
            "{{stage_context}}",
        ] {
            assert!(TEMPLATE.contains(rule), "{rule}");
        }
    }
}
