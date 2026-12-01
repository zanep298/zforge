//! Structural checks for intake Markdown (D2). They confirm what a machine
//! can — IDs, references, required sections, task frontmatter — and say
//! nothing about whether the content is right; that is the review's job.
//!
//! Conventions:
//! - a requirement is defined in `01-outcome.md` as a list item or heading
//!   starting with its ID: `- REQ-001: …`;
//! - an acceptance criterion is defined in a task's "Acceptance and
//!   verification" section: `- AC-01: …`;
//! - an open question is an unchecked item `- [ ]` under "Open questions";
//! - section titles are English; the Vietnamese ones earlier intakes used
//!   are still recognised ([`Heading`]);
//! - HTML comments are guidance and are ignored.

use regex::Regex;
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::OnceLock;

pub const OUTCOME: &str = "01-outcome.md";
pub const SOLUTION: &str = "03-solution.md";
pub const BREAKDOWN: &str = "04-breakdown.md";
pub const CHANGES_PREFIX: &str = "changes/";

/// A `## ` section zforge looks for. Templates write `name`; `legacy` is
/// the Vietnamese title intakes used before, still read so that existing
/// intakes — and the snapshots handovers pinned — keep working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heading {
    pub name: &'static str,
    pub legacy: &'static str,
}

impl Heading {
    pub(crate) const fn new(name: &'static str, legacy: &'static str) -> Self {
        Self { name, legacy }
    }

    /// Whether a section title is this heading (case-insensitive).
    pub fn matches(&self, title: &str) -> bool {
        let t = title.trim().to_lowercase();
        t == self.name.to_lowercase() || t == self.legacy.to_lowercase()
    }
}

impl std::fmt::Display for Heading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

pub const OPEN_QUESTIONS: Heading = Heading::new("Open questions", "Câu hỏi còn mở");
pub const INTEGRATION: Heading = Heading::new("Integration verification", "Kiểm chứng tích hợp");
pub const ACCEPTANCE: Heading =
    Heading::new("Acceptance and verification", "Acceptance và kiểm chứng");
pub const BINDING_DECISIONS: Heading = Heading::new("Binding decisions", "Quyết định bắt buộc");
/// 03-solution's structure of the code to come — files, responsibilities,
/// public signatures, step order — which binds every task like a decision.
pub const SKELETON: Heading = Heading::new("Skeleton", "Khung code");

/// Sections a change request carries (workflow §8).
pub const CHANGE_SECTIONS: [Heading; 5] = [
    Heading::new("Contract in force", "Hợp đồng đang áp dụng"),
    Heading::new("Evidence", "Bằng chứng"),
    Heading::new("Proposal", "Đề xuất"),
    Heading::new("Impact", "Tác động"),
    Heading::new("Decision needed", "Cần quyết định"),
];

/// Sections every leaf task contract has (workflow §5.6, example §11).
pub const TASK_SECTIONS: [Heading; 8] = [
    Heading::new("Goal", "Mục tiêu"),
    Heading::new("Input", "Input"),
    Heading::new("Output", "Output"),
    Heading::new("Constraints", "Ràng buộc"),
    Heading::new("Autonomy", "Tự chủ"),
    ACCEPTANCE,
    Heading::new("Delivery", "Bàn giao"),
    Heading::new("Amend the contract when", "Cần amendment khi"),
];

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Issue {
    pub file: String,
    pub severity: Severity,
    pub message: String,
}

impl Issue {
    fn error(file: &str, message: impl Into<String>) -> Self {
        Self {
            file: file.to_string(),
            severity: Severity::Error,
            message: message.into(),
        }
    }
    pub(crate) fn warning(file: &str, message: impl Into<String>) -> Self {
        Self {
            file: file.to_string(),
            severity: Severity::Warning,
            message: message.into(),
        }
    }
}

/// What other files define, for checking references.
#[derive(Debug, Default, Clone)]
pub struct Known {
    pub requirements: BTreeSet<String>,
    pub tasks: BTreeSet<String>,
    /// Item IDs (`DOM-`, `CONV-`, `RULE-`) the project's accepted knowledge
    /// states right now (ONBOARD REQ-007, TASK-009). Empty for a project
    /// that never onboarded, or whose knowledge cannot be read — a stage
    /// citing an ID then always gets the warning, which is correct: there
    /// is nothing accepted to cite.
    pub knowledge_ids: BTreeSet<String>,
    /// The intake uses the small profile ([`is_small`]): 02-behavior and
    /// 03-solution may be a single table, without a summary or open
    /// questions of their own.
    pub small: bool,
    /// The intake uses the tiny profile ([`is_tiny`]): one task only.
    pub tiny: bool,
}

/// Stages a small intake keeps short (`zforge intake new --small`).
pub const SMALL_STAGES: [&str; 2] = ["02-behavior.md", "03-solution.md"];

/// `profile:` values of 01-outcome's frontmatter.
pub const PROFILE_SMALL: &str = "small";
pub const PROFILE_TINY: &str = "tiny";
pub const PROFILE_FIXUP: &str = "fixup";

/// The `profile:` 01-outcome's frontmatter names, lowercased — `None` for
/// the full profile.
pub fn profile(outcome: &str) -> Option<String> {
    let (Some(fm), _) = split_frontmatter(outcome) else {
        return None;
    };
    serde_yaml::from_str::<serde_yaml::Value>(fm)
        .ok()?
        .get("profile")?
        .as_str()
        .map(|p| p.trim().to_lowercase())
}

/// Whether `01-outcome.md`'s text marks the intake small: frontmatter
/// `profile: small`, `profile: tiny` (`zforge intake new --tiny`, whose
/// 02/03/04 point at its one task) or `profile: fixup` (`zforge intake
/// amend --fixup`, whose 02/03 say only what changes from the intake it
/// amends). The marker lives in the accepted outcome, so the user accepts
/// the profile with it.
pub fn is_small(outcome: &str) -> bool {
    profile(outcome)
        .is_some_and(|p| [PROFILE_SMALL, PROFILE_TINY, PROFILE_FIXUP].contains(&p.as_str()))
}

/// `tasks:` in 01-outcome's frontmatter that keeps the task files and the
/// breakdown with the user.
pub const TASKS_USER: &str = "user";

/// Whether the runs own the intake's breakdown and task files — the
/// default; `tasks: user` in 01-outcome's frontmatter keeps them with the
/// user. The user settles 01-outcome, 02-behavior and 03-solution; the
/// breakdown and each task are pinned by the handover as they are, never
/// reviewed or accepted, and a run may adjust its task and add tasks
/// (`run::added`) to reach the accepted stages.
pub fn agent_owns_tasks(outcome: &str) -> bool {
    let (Some(fm), _) = split_frontmatter(outcome) else {
        return true;
    };
    serde_yaml::from_str::<serde_yaml::Value>(fm)
        .ok()
        .and_then(|v| v.get("tasks")?.as_str().map(|t| t.trim().to_lowercase()))
        .as_deref()
        != Some(TASKS_USER)
}

/// The files the runs own when [`agent_owns_tasks`]: the breakdown and the
/// task files.
pub fn run_owned(file: &str) -> bool {
    file == BREAKDOWN || file.starts_with("tasks/")
}

/// Whether `01-outcome.md`'s text marks the intake tiny: one task.
pub fn is_tiny(outcome: &str) -> bool {
    profile(outcome).as_deref() == Some(PROFILE_TINY)
}

/// Leaf task frontmatter.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TaskMeta {
    pub id: String,
    pub parent: String,
    pub requirements: Vec<String>,
    pub depends_on: Vec<String>,
    /// Protected test files the contract lets the task change (globs).
    pub tests_may_change: Vec<String>,
    /// Whether this task's passing work is reviewed by a second agent,
    /// overriding `execution.review`; `None` follows the project.
    pub review: Option<bool>,
}

fn re(pattern: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("static regex"))
}

fn req_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(r"\bREQ-\d{3,}\b", &R)
}

fn req_def() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(r"^\s*(?:#{1,6}\s+|[-*]\s+)(?:\*\*)?(REQ-\d{3,})\b", &R)
}

fn ac_def() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(r"^\s*[-*]\s+(?:\*\*)?(AC-\d{2,})\b", &R)
}

fn task_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(r"\bTASK-\d{3,}\b", &R)
}

/// Requirement IDs named in `text`.
pub fn requirement_refs(text: &str) -> BTreeSet<String> {
    req_ref()
        .find_iter(text)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// Task IDs named in `text`.
pub fn task_refs(text: &str) -> BTreeSet<String> {
    task_ref()
        .find_iter(text)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// A citation of a knowledge item (`DOM-004`, `CONV-002`, `RULE-001`,
/// `DIR-001`, …).
fn knowledge_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(r"\b(?:DOM|CONV|RULE|DIR)-\d+\b", &R)
}

/// Text with HTML comments removed.
pub fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// (frontmatter, body) of a Markdown file.
pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let normalized = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"));
    let Some(rest) = normalized else {
        return (None, text);
    };
    match rest.find("\n---") {
        Some(end) => {
            let after = &rest[end + 4..];
            let body = after.split_once('\n').map_or("", |(_, b)| b);
            (Some(&rest[..end]), body)
        }
        None => (None, text),
    }
}

/// Body lines of each `## ` section, by title. A `## ` line inside a fenced
/// code block is an example, not a heading.
pub fn sections(body: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if let (false, Some(title)) = (in_fence, line.strip_prefix("## ")) {
            out.push((title.trim().to_string(), Vec::new()));
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(line.to_string());
        }
    }
    out
}

/// Body lines of the section `heading`, under either of its titles.
pub fn section(secs: &[(String, Vec<String>)], heading: Heading) -> Option<&[String]> {
    secs.iter()
        .find(|(t, _)| heading.matches(t))
        .map(|(_, l)| l.as_slice())
}

fn has_content(lines: &[String]) -> bool {
    lines.iter().any(|l| !l.trim().is_empty())
}

/// Requirements defined in `01-outcome.md` text, in order (duplicates kept).
pub fn defined_requirements(outcome: &str) -> Vec<String> {
    strip_comments(outcome)
        .lines()
        .filter_map(|l| req_def().captures(l).map(|c| c[1].to_string()))
        .collect()
}

/// Unchecked `- [ ]` items under "Câu hỏi còn mở".
pub fn open_questions(text: &str) -> Vec<String> {
    let (_, body) = split_frontmatter(text);
    let clean = strip_comments(body);
    let secs = sections(&clean);
    section(&secs, OPEN_QUESTIONS)
        .unwrap_or_default()
        .iter()
        .filter_map(|l| {
            let t = l.trim_start();
            t.strip_prefix("- [ ]")
                .or_else(|| t.strip_prefix("* [ ]"))
                .map(|q| q.trim().to_string())
        })
        .collect()
}

/// Acceptance criteria defined in a task, in order.
pub fn acceptance_criteria(task_text: &str) -> Vec<String> {
    let (_, body) = split_frontmatter(task_text);
    let clean = strip_comments(body);
    let secs = sections(&clean);
    section(&secs, ACCEPTANCE)
        .unwrap_or_default()
        .iter()
        .filter_map(|l| ac_def().captures(l).map(|c| c[1].to_string()))
        .collect()
}

pub fn parse_task_meta(text: &str) -> Result<TaskMeta, String> {
    let (fm, _) = split_frontmatter(text);
    let fm = fm.ok_or("missing frontmatter (id, parent, requirements, depends_on)")?;
    let v: serde_yaml::Value =
        serde_yaml::from_str(fm).map_err(|e| format!("frontmatter is not valid YAML: {e}"))?;
    let string = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let list = |k: &str| -> Result<Vec<String>, String> {
        match v.get(k) {
            None | Some(serde_yaml::Value::Null) => Ok(Vec::new()),
            Some(serde_yaml::Value::Sequence(items)) => items
                .iter()
                .map(|i| {
                    i.as_str()
                        .map(str::to_string)
                        .ok_or(format!("`{k}` must list strings"))
                })
                .collect(),
            Some(_) => Err(format!("`{k}` must be a list")),
        }
    };
    let review = match v.get("review") {
        None | Some(serde_yaml::Value::Null) => None,
        Some(serde_yaml::Value::Bool(b)) => Some(*b),
        Some(_) => return Err("`review` must be true or false".into()),
    };
    Ok(TaskMeta {
        id: string("id"),
        parent: string("parent"),
        requirements: list("requirements")?,
        depends_on: list("depends_on")?,
        tests_may_change: list("tests_may_change")?,
        review,
    })
}

/// Structural issues in one file. `rel` is its intake-relative path.
pub fn lint(rel: &str, text: &str, intake_id: &str, known: &Known) -> Vec<Issue> {
    let mut issues = Vec::new();
    let (_, body) = split_frontmatter(text);
    let clean = strip_comments(body);

    if clean
        .lines()
        .all(|l| l.trim().is_empty() || l.starts_with('#'))
    {
        issues.push(Issue::error(rel, "has no content yet (only headings)"));
    }

    if rel == OUTCOME {
        let defs = defined_requirements(text);
        if defs.is_empty() {
            issues.push(Issue::error(rel, "defines no requirement (`- REQ-001: …`)"));
        }
        let mut seen = BTreeSet::new();
        for d in &defs {
            if !seen.insert(d) {
                issues.push(Issue::error(rel, format!("{d} is defined more than once")));
            }
        }
    } else {
        let unknown: BTreeSet<&str> = req_ref()
            .find_iter(&clean)
            .map(|m| m.as_str())
            .filter(|r| !known.requirements.contains(*r))
            .collect();
        for r in unknown {
            issues.push(Issue::error(
                rel,
                format!("refers to {r}, which 01-outcome.md does not define"),
            ));
        }
    }

    // A stage or task citing a knowledge item ID that is not (or no longer)
    // in the accepted knowledge — a warning, not an error: the citation
    // itself is still meaningful once the knowledge catches up, and a
    // project that never onboarded should not have every intake refused
    // (ONBOARD REQ-007, TASK-009, AC-01).
    let uncited: BTreeSet<&str> = knowledge_ref()
        .find_iter(&clean)
        .map(|m| m.as_str())
        .filter(|id| !known.knowledge_ids.contains(*id))
        .collect();
    for id in uncited {
        issues.push(Issue::warning(
            rel,
            format!("cites {id}, which is not in the project's accepted knowledge"),
        ));
    }

    if rel == BREAKDOWN {
        let secs = sections(&clean);
        if !section(&secs, INTEGRATION).is_some_and(has_content) {
            issues.push(Issue::warning(
                rel,
                format!("section \"{INTEGRATION}\" is empty: say how the whole is verified"),
            ));
        }
        let missing: BTreeSet<&str> = task_ref()
            .find_iter(&clean)
            .map(|m| m.as_str())
            .filter(|t| !known.tasks.contains(*t))
            .collect();
        for t in missing {
            issues.push(Issue::warning(
                rel,
                format!("mentions {t}, which has no file in tasks/"),
            ));
        }
    }

    if rel.starts_with(CHANGES_PREFIX) {
        let secs = sections(&clean);
        for title in CHANGE_SECTIONS {
            match section(&secs, title) {
                None => issues.push(Issue::error(rel, format!("missing section \"{title}\""))),
                Some(lines) if !has_content(lines) => {
                    issues.push(Issue::error(rel, format!("section \"{title}\" is empty")))
                }
                Some(_) => {}
            }
        }
        return issues;
    }

    if let Some(stem) = rel
        .strip_prefix("tasks/")
        .and_then(|n| n.strip_suffix(".md"))
    {
        lint_task(rel, stem, text, &clean, intake_id, known, &mut issues);
        if known.tiny && known.tasks.len() > 1 {
            issues.push(Issue::error(
                rel,
                format!(
                    "a tiny intake has one task, and this one has {}; change `profile:` to \
                     `small` in 01-outcome and give 02/03/04 text of their own",
                    known.tasks.len()
                ),
            ));
        }
    }

    let relaxed = known.small && SMALL_STAGES.contains(&rel);
    if !relaxed && section(&sections(&clean), OPEN_QUESTIONS).is_none() {
        issues.push(Issue::warning(
            rel,
            format!("has no \"{OPEN_QUESTIONS}\" section"),
        ));
    }
    issues
}

fn lint_task(
    rel: &str,
    stem: &str,
    text: &str,
    clean_body: &str,
    intake_id: &str,
    known: &Known,
    issues: &mut Vec<Issue>,
) {
    match parse_task_meta(text) {
        Err(e) => issues.push(Issue::error(rel, e)),
        Ok(meta) => {
            if meta.id != stem {
                issues.push(Issue::error(
                    rel,
                    format!("frontmatter id {:?} does not match the file name", meta.id),
                ));
            }
            if meta.parent != intake_id {
                issues.push(Issue::error(
                    rel,
                    format!("frontmatter parent {:?} is not {intake_id}", meta.parent),
                ));
            }
            if meta.requirements.is_empty() {
                issues.push(Issue::error(
                    rel,
                    "links to no requirement: a task must serve an accepted REQ",
                ));
            }
            for r in meta
                .requirements
                .iter()
                .filter(|r| !known.requirements.contains(*r))
            {
                issues.push(Issue::error(
                    rel,
                    format!("requirement {r} is not defined in 01-outcome.md"),
                ));
            }
            for d in &meta.depends_on {
                if d == stem {
                    issues.push(Issue::error(rel, "depends on itself"));
                } else if !known.tasks.contains(d) {
                    issues.push(Issue::error(
                        rel,
                        format!("depends on {d}, which has no file in tasks/"),
                    ));
                }
            }
        }
    }
    let secs = sections(clean_body);
    for title in TASK_SECTIONS {
        match section(&secs, title) {
            None => issues.push(Issue::error(rel, format!("missing section \"{title}\""))),
            Some(lines) if !has_content(lines) => {
                issues.push(Issue::error(rel, format!("section \"{title}\" is empty")))
            }
            Some(_) => {}
        }
    }
    let acs = acceptance_criteria(text);
    if acs.is_empty() && section(&secs, ACCEPTANCE).is_some() {
        issues.push(Issue::error(
            rel,
            "defines no acceptance criterion (`- AC-01: …`)",
        ));
    }
    let mut seen = BTreeSet::new();
    for ac in &acs {
        if !seen.insert(ac) {
            issues.push(Issue::error(rel, format!("{ac} is defined more than once")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_agent_is_read_from_the_outcome_frontmatter() {
        assert!(agent_owns_tasks("# F\n"));
        assert!(agent_owns_tasks("---\ntasks: agent\n---\n# F\n"));
        assert!(!agent_owns_tasks("---\ntasks: User\n---\n# F\n"));
        assert!(run_owned("04-breakdown.md") && run_owned("tasks/TASK-001.md"));
        assert!(!run_owned("03-solution.md"));
        assert!(agent_owns_tasks(
            "---\nprofile: small\ntasks: Agent\n---\n# F\n"
        ));
        assert!(!agent_owns_tasks("---\ntasks: user\n---\n# F\n"));
        assert!(agent_owns_tasks("---\nprofile: small\n---\n# F\n"));
    }

    const OUTCOME_OK: &str = "# F — Outcome\n\n## Yêu cầu\n\n- REQ-001: lọc theo trạng thái\n- **REQ-002**: giữ thứ tự\n\n## Câu hỏi còn mở\n\n- [x] đã xong\n- [ ] còn phân quyền?\n";

    const TASK_OK: &str = "---\nid: TASK-001\nparent: F\nrequirements: [REQ-001]\ndepends_on: []\n---\n\n# TASK-001 — Lọc\n\n## Mục tiêu\nLọc.\n## Input\nAPI.\n## Output\nDanh sách.\n## Ràng buộc\nGiữ shape.\n## Tự chủ\nTự chọn hàm.\n## Acceptance và kiểm chứng\n- AC-01: open\n- AC-02: done\n## Bàn giao\nLocal.\n## Cần amendment khi\nĐổi shape.\n## Câu hỏi còn mở\n";

    fn known() -> Known {
        Known {
            requirements: ["REQ-001", "REQ-002"].map(String::from).into(),
            tasks: ["TASK-001"].map(String::from).into(),
            ..Known::default()
        }
    }

    fn errors(issues: &[Issue]) -> Vec<&str> {
        issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| i.message.as_str())
            .collect()
    }

    #[test]
    fn reads_requirements_questions_and_criteria() {
        assert_eq!(defined_requirements(OUTCOME_OK), ["REQ-001", "REQ-002"]);
        assert_eq!(open_questions(OUTCOME_OK), ["còn phân quyền?"]);
        assert_eq!(acceptance_criteria(TASK_OK), ["AC-01", "AC-02"]);
        assert_eq!(
            parse_task_meta(TASK_OK).unwrap(),
            TaskMeta {
                id: "TASK-001".into(),
                parent: "F".into(),
                requirements: vec!["REQ-001".into()],
                depends_on: vec![],
                tests_may_change: vec![],
                review: None,
            }
        );
    }

    /// `review:` overrides `execution.review` for one task; anything but a
    /// boolean is an error lint reports.
    #[test]
    fn a_task_may_switch_its_review_on_or_off() {
        let with = |v: &str| {
            TASK_OK.replace(
                "depends_on: []\n",
                &format!("depends_on: []\nreview: {v}\n"),
            )
        };
        assert_eq!(parse_task_meta(&with("true")).unwrap().review, Some(true));
        assert_eq!(parse_task_meta(&with("false")).unwrap().review, Some(false));
        assert_eq!(parse_task_meta(TASK_OK).unwrap().review, None);
        let e = lint("tasks/TASK-001.md", &with("yes please"), "F", &known());
        assert_eq!(errors(&e), ["`review` must be true or false"]);
        assert!(errors(&lint("tasks/TASK-001.md", &with("true"), "F", &known())).is_empty());
    }

    #[test]
    fn guidance_in_comments_is_not_content() {
        let t = crate::intake::templates::stage(OUTCOME, "F").unwrap();
        assert!(
            defined_requirements(&t).is_empty(),
            "the example REQ is in a comment"
        );
        let e = lint(OUTCOME, &t, "F", &Known::default());
        assert!(
            errors(&e).contains(&"has no content yet (only headings)"),
            "{e:?}"
        );
        assert!(errors(&e)
            .iter()
            .any(|m| m.starts_with("defines no requirement")));
    }

    #[test]
    fn a_complete_task_and_outcome_are_clean() {
        assert!(errors(&lint("tasks/TASK-001.md", TASK_OK, "F", &known())).is_empty());
        assert!(errors(&lint(OUTCOME, OUTCOME_OK, "F", &known())).is_empty());
    }

    #[test]
    fn task_contract_problems_are_errors() {
        let bad = TASK_OK
            .replace("id: TASK-001", "id: TASK-009")
            .replace("parent: F", "parent: G")
            .replace("[REQ-001]", "[REQ-777]")
            .replace("depends_on: []", "depends_on: [TASK-002]")
            .replace("## Tự chủ\nTự chọn hàm.\n", "")
            .replace("- AC-02: done", "- AC-01: again");
        let e = lint("tasks/TASK-001.md", &bad, "F", &known());
        let m = errors(&e);
        for want in [
            "frontmatter id \"TASK-009\" does not match the file name",
            "frontmatter parent \"G\" is not F",
            "requirement REQ-777 is not defined in 01-outcome.md",
            "depends on TASK-002, which has no file in tasks/",
            "missing section \"Autonomy\"",
            "AC-01 is defined more than once",
        ] {
            assert!(m.contains(&want), "missing {want:?} in {m:?}");
        }
    }

    /// A heading shown in a code block is an example: the real section
    /// after it still counts (found writing ONBOARD's 03-solution).
    #[test]
    fn a_heading_inside_a_code_block_is_not_a_section() {
        let text = "## Components\n```\n## Open questions\n- [ ] example\n```\n\
                    ## Open questions\n- [ ] real one\n";
        let secs = sections(text);
        assert_eq!(secs.len(), 2, "{secs:?}");
        assert_eq!(open_questions(text), ["real one"]);
    }

    /// Templates write English titles; the Vietnamese ones of earlier
    /// intakes still count, in any case.
    #[test]
    fn headings_match_their_english_and_legacy_titles() {
        assert!(OPEN_QUESTIONS.matches("Open questions"));
        assert!(OPEN_QUESTIONS.matches(" open Questions "));
        assert!(OPEN_QUESTIONS.matches("Câu hỏi còn mở"));
        assert!(!OPEN_QUESTIONS.matches("Questions"));
        let task = crate::intake::templates::task("F", "TASK-001");
        let secs = sections(&strip_comments(&task));
        for h in TASK_SECTIONS.iter().chain([&OPEN_QUESTIONS]) {
            assert!(section(&secs, *h).is_some(), "template lacks {h}");
        }
    }

    /// MOC-B TASK-006 AC-02.
    #[test]
    fn change_requests_need_the_sections_of_section_8() {
        let template = crate::intake::templates::change("F", "CHANGE-RUN-001");
        let e = lint("changes/CHANGE-RUN-001.md", &template, "F", &known());
        let m = errors(&e);
        assert!(m.contains(&"section \"Evidence\" is empty"), "{m:?}");
        assert_eq!(
            m.len(),
            CHANGE_SECTIONS.len() + 1,
            "every section, plus the empty file: {m:?}"
        );

        let filled = CHANGE_SECTIONS
            .iter()
            .map(|t| format!("## {t}\ncontent\n"))
            .collect::<String>();
        assert!(errors(&lint("changes/CHANGE-RUN-001.md", &filled, "F", &known())).is_empty());

        let missing = filled.replace("## Impact\ncontent\n", "");
        let issues = lint("changes/CHANGE-RUN-001.md", &missing, "F", &known());
        assert_eq!(errors(&issues), ["missing section \"Impact\""]);
    }

    #[test]
    fn stage_files_are_checked_against_known_ids() {
        let e = lint(
            OUTCOME,
            &format!("{OUTCOME_OK}- REQ-001: again\n"),
            "F",
            &known(),
        );
        assert!(errors(&e).contains(&"REQ-001 is defined more than once"));

        let behavior = "# B\n\n## Tình huống\nREQ-003 khi lọc\n\n## Câu hỏi còn mở\n";
        let e = lint("02-behavior.md", behavior, "F", &known());
        assert!(errors(&e).contains(&"refers to REQ-003, which 01-outcome.md does not define"));

        let breakdown = "# B\n\n## Task và dependency\nTASK-001, TASK-002\n\n## Kiểm chứng tích hợp\n\n## Câu hỏi còn mở\n";
        let e = lint(BREAKDOWN, breakdown, "F", &known());
        let warnings: Vec<&str> = e.iter().map(|i| i.message.as_str()).collect();
        assert!(warnings
            .iter()
            .any(|m| m.starts_with("section \"Integration verification\" is empty")));
        assert!(warnings.contains(&"mentions TASK-002, which has no file in tasks/"));
    }
}
