//! Tasks a run adds to its handover. When the runs own the tasks
//! (`lint::agent_owns_tasks`), an agent that finds work the accepted stages
//! need and no task covers writes it as a task file under its run's
//! `new-tasks/` instead of doing it. Once that run is verified, the feature
//! loop collects them ([`collect`]): each is linted against the pinned
//! stages, numbered after every task the intake has, written to the
//! intake's `tasks/`, snapshotted and recorded `pinned` by the run, and
//! appended to `.records/handovers/<HANDOVER>.added.jsonl` — which
//! `contract::load_handover` reads, so the handover's tasks grow without
//! its manifest changing. At most `execution.max_added_tasks` per handover.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::contract::Handover;
use super::record::Run;
use crate::intake::record::{self, Decision, DecisionKind};
use crate::intake::{lint, Intake};

/// Where a run's agent writes the tasks it adds.
pub fn dir(run: &Run) -> PathBuf {
    run.dir.join("new-tasks")
}

/// One task a run added to a handover.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Added {
    pub task: String,
    pub revision: u32,
    pub sha256: String,
    pub by_run: String,
    /// The task the adding run worked on.
    pub from_task: String,
    pub at: DateTime<Utc>,
}

fn log_path(intake: &Intake, handover: &str) -> PathBuf {
    intake
        .records_dir()
        .join("handovers")
        .join(format!("{handover}.added.jsonl"))
}

/// The tasks added to `handover` (its bare id), oldest first.
pub fn list(intake: &Intake, handover: &str) -> Result<Vec<Added>> {
    let path = log_path(intake, handover);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for (n, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(line) {
            Ok(a) => out.push(a),
            // A torn last line: the append never finished.
            Err(_) if n + 1 == lines.len() && !text.ends_with('\n') => {}
            Err(e) => bail!("{}:{}: {e}", path.display(), n + 1),
        }
    }
    Ok(out)
}

/// The prompt section telling the agent it may add tasks: empty when the
/// user owns the tasks or `left` is 0.
pub fn brief(owned: bool, task: &str, dir: &Path, left: usize) -> String {
    if !owned || left == 0 {
        return String::new();
    }
    format!(
        "## Work no task covers\n\n\
         If the accepted stages need work that neither this task nor any other task of the \
         breakdown covers, do not do it here: write it as a task file under `{dir}/` (any name \
         ending in `.md`), with the frontmatter `requirements:` (the accepted REQ IDs it \
         serves) and `depends_on:` (the tasks whose output it builds on — usually {task}), and \
         the same sections as the task contract below. zforge numbers it and adds it to this \
         handover once this task is verified; at most {left} more for this handover. Say so in \
         your summary.\n\n",
        dir = dir.display()
    )
}

/// After a run ended: collect the tasks it added when it is a verified
/// task run, and say what was added or refused. Never fails the run.
/// True when the handover gained a task.
pub fn after_run(project_root: &Path, run: &Run, state: &super::record::RunState) -> bool {
    if state.status != super::record::RunStatus::Verified {
        return false;
    }
    let collected = (|| -> Result<Collected> {
        let meta = run.meta()?;
        if meta.kind != super::record::RunKind::Task {
            return Ok(Collected::default());
        }
        let config = super::execute::load_config(project_root)?;
        let h = super::contract::load_handover(
            project_root,
            &format!("{}/{}", meta.intake, meta.handover),
        )?;
        collect(
            project_root,
            &h,
            run,
            &meta.task,
            config.execution.max_added_tasks,
        )
    })();
    match collected {
        Ok(c) => {
            for a in &c.added {
                eprintln!("+ {} added by {} ({})", a.task, a.by_run, a.from_task);
            }
            for (file, why) in &c.refused {
                eprintln!("✗ task {file} from {} not added: {why}", run.id);
            }
            !c.added.is_empty()
        }
        Err(e) => {
            eprintln!("✗ tasks added by {}: {e:#}", run.id);
            false
        }
    }
}

/// What [`collect`] did with the files a run left.
#[derive(Debug, Default)]
pub struct Collected {
    pub added: Vec<Added>,
    /// File name and why it was not added.
    pub refused: Vec<(String, String)>,
}

/// Add the tasks verified `run` (of `task` in `h`) left under [`dir`].
/// Idempotent: a run whose tasks were already collected adds nothing.
pub fn collect(
    project_root: &Path,
    h: &Handover,
    run: &Run,
    task: &str,
    max: usize,
) -> Result<Collected> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir(run)) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
            .collect(),
        Err(_) => return Ok(Collected::default()),
    };
    if files.is_empty() {
        return Ok(Collected::default());
    }
    files.sort();
    let intake = Intake::open(project_root, &h.intake)?;
    // The user may be reviewing: wait for the intake rather than lose the
    // tasks, which nothing would collect again.
    let mut tries = 0;
    let _lock = loop {
        match crate::intake::review::lock(&intake) {
            Ok(l) => break l,
            Err(_) if tries < 60 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(e) => return Err(e),
        }
    };
    let handover = &h.manifest.id;
    let earlier = list(&intake, handover)?;
    let mut out = Collected::default();
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if earlier.iter().any(|a| a.by_run == run.id) {
        return Ok(out);
    }
    let outcome = h
        .files
        .iter()
        .find(|f| f.file == lint::OUTCOME)
        .map_or("", |f| f.text.as_str());
    if !lint::agent_owns_tasks(outcome) {
        for f in &files {
            out.refused.push((
                name(f),
                "the user owns this intake's tasks (`tasks: user`)".into(),
            ));
        }
        return Ok(out);
    }
    let mut tasks: Vec<String> = h.manifest.tasks.clone();
    tasks.extend(earlier.iter().map(|a| a.task.clone()));
    let mut count = earlier.len();
    for f in files {
        if count >= max {
            out.refused.push((
                name(&f),
                format!("{handover} already has {max} added tasks (execution.max_added_tasks)"),
            ));
            continue;
        }
        let text = std::fs::read_to_string(&f).with_context(|| format!("read {}", f.display()))?;
        let id = next_id(&intake, &tasks);
        match add_one(&intake, h, &text, &id, &tasks) {
            Ok(text) => {
                let rel = format!("tasks/{id}.md");
                crate::fs::write_atomic(&intake.dir.join(&rel), text.as_bytes())?;
                let sha256 = crate::intake::hash::sha256(&text);
                record::write_snapshot(&intake, &rel, 1, &text)?;
                record::append(
                    &intake,
                    &Decision {
                        at: Utc::now(),
                        file: rel,
                        revision: 1,
                        sha256: sha256.clone(),
                        decision: DecisionKind::Pinned,
                        channel: record::CHANNEL_RUN.into(),
                        by: None,
                        session: None,
                        note: format!("added by {} ({task}) to {handover}", run.id),
                    },
                )?;
                let added = Added {
                    task: id.clone(),
                    revision: 1,
                    sha256,
                    by_run: run.id.clone(),
                    from_task: task.to_string(),
                    at: Utc::now(),
                };
                crate::fs::writer::append_record_line(
                    &log_path(&intake, handover),
                    &serde_json::to_string(&added)?,
                )?;
                tasks.push(id);
                count += 1;
                out.added.push(added);
            }
            Err(e) => out.refused.push((name(&f), format!("{e:#}"))),
        }
    }
    Ok(out)
}

/// The next `TASK-nnn` after every task the intake has a file or a record
/// of, and every task in `tasks`.
fn next_id(intake: &Intake, tasks: &[String]) -> String {
    let num = |t: &str| t.strip_prefix("TASK-")?.parse::<u32>().ok();
    let mut max = tasks.iter().filter_map(|t| num(t)).max().unwrap_or(0);
    for dir in [
        intake.dir.join("tasks"),
        intake.records_dir().join("revisions/tasks"),
    ] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if let Some(v) = num(n.trim_end_matches(".md")) {
                    max = max.max(v);
                }
            }
        }
    }
    format!("TASK-{:03}", max + 1)
}

/// `text` as task `id` of the intake — frontmatter `id` and `parent` set,
/// the agent's own id replaced — once it lints clean against the pinned
/// stages, serves an accepted requirement and depends only on `tasks`.
fn add_one(
    intake: &Intake,
    h: &Handover,
    text: &str,
    id: &str,
    tasks: &[String],
) -> Result<String> {
    let (Some(fm), body) = lint::split_frontmatter(text) else {
        bail!("no frontmatter (`requirements:`, `depends_on:`)");
    };
    let own = fm
        .lines()
        .find_map(|l| l.trim().strip_prefix("id:"))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let mut lines: Vec<String> = fm
        .lines()
        .filter(|l| {
            let l = l.trim_start();
            !l.starts_with("id:") && !l.starts_with("parent:")
        })
        .map(String::from)
        .collect();
    lines.insert(0, format!("parent: {}", intake.id));
    lines.insert(0, format!("id: {id}"));
    let body = match &own {
        Some(o) if o != id => body.replace(o.as_str(), id),
        _ => body.to_string(),
    };
    let text = format!("---\n{}\n---\n{body}", lines.join("\n"));
    let meta = lint::parse_task_meta(&text).map_err(|e| anyhow::anyhow!("{e}"))?;
    if meta.requirements.is_empty() {
        bail!("serves no requirement (`requirements:` is empty)");
    }
    let outcome = h
        .files
        .iter()
        .find(|f| f.file == lint::OUTCOME)
        .map_or("", |f| f.text.as_str());
    let reqs = lint::defined_requirements(outcome);
    if let Some(r) = meta.requirements.iter().find(|r| !reqs.contains(r)) {
        bail!("{r} is not an accepted requirement of {}", intake.id);
    }
    if let Some(d) = meta.depends_on.iter().find(|d| !tasks.contains(d)) {
        bail!("depends on {d}, which is not in {}", h.manifest.id);
    }
    let known = lint::Known {
        requirements: reqs.into_iter().collect(),
        tasks: tasks
            .iter()
            .cloned()
            .chain(std::iter::once(id.to_string()))
            .collect(),
        ..lint::Known::default()
    };
    let rel = format!("tasks/{id}.md");
    let errors: Vec<String> = lint::lint(&rel, &text, &intake.id, &known)
        .into_iter()
        .filter(|i| i.severity == lint::Severity::Error)
        .map(|i| i.message)
        .collect();
    if !errors.is_empty() {
        bail!("{}", errors.join("; "));
    }
    Ok(text)
}
