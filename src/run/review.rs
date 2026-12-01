//! Reviewing a run's passing work (workflow §7: implement → test → fix →
//! review), when `execution.review` is on.
//!
//! After the suite passes and no protected test changed, a second agent
//! call — the `review` phase, `review-agent` when the worktree has it —
//! reads the change against the contract and ends with `VERDICT: APPROVE`
//! or `VERDICT: CHANGES`. Only an approval lets the run be verified. Asking
//! for changes, giving no verdict, failing, or changing a file (a reviewer
//! may only read) all count as not approved: the findings go back to the
//! coding agent through a `verify_failed`, within the run's iterations.
//! A missing review is missing evidence, never a pass.

use super::execute::{call_agent, Call};
use super::record::{DecisionCheck, DecisionStatus, RunEvent};
use anyhow::Result;
use chrono::Utc;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// At most this many findings are kept from one review.
const MAX_FINDINGS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub approved: bool,
    pub findings: Vec<String>,
    /// The reviewer's answer for each binding decision it named (`- D-1:
    /// kept — path:line`), in the order written.
    pub decisions: Vec<DecisionCheck>,
}

impl Verdict {
    fn refused(finding: impl Into<String>) -> Self {
        Self {
            approved: false,
            findings: vec![finding.into()],
            decisions: Vec::new(),
        }
    }
}

/// Review the work in `call.work_dir`, which the tests passed as
/// `candidate`, recording `review_started` and `reviewed`. `required` are
/// the binding decisions the task cites: an approval counts only when it
/// answers for each of them ([`judge`]).
pub(super) fn review(call: &Call, candidate: &str, required: &BTreeSet<String>) -> Result<Verdict> {
    call.run.append(&RunEvent::ReviewStarted {
        at: Utc::now(),
        allotted_usd: None,
    })?;
    eprintln!("{}: reviewing the passing work", call.run.id);
    let called = call_agent(call)?;
    let (out, cost) = (&called.out, called.cost_usd);
    let mut verdict = if out.timed_out {
        Verdict::refused(format!("the review timed out after {}s", call.timeout_secs))
    } else if out.exit_code != 0 {
        Verdict::refused(called.exit_reason("the review agent"))
    } else {
        judge(parse(&answer(&out.stdout)), required)
    };
    let now = crate::evidence::fingerprint(call.work_dir);
    if now.hash() != Some(candidate) {
        verdict = Verdict::refused(
            "the reviewer changed files in the worktree; its review does not count",
        );
    }
    call.run.append(&RunEvent::Reviewed {
        at: Utc::now(),
        approved: verdict.approved,
        allotted_usd: None,
        cost_usd: cost,
        findings: verdict.findings.clone(),
        decisions: verdict.decisions.clone(),
    })?;
    Ok(verdict)
}

/// What the agent answered: the `result` of a `stream-json` run, or the
/// whole output when it is not one.
pub fn answer(stdout: &str) -> String {
    stdout
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .find(|v| v["type"] == "result")
        .and_then(|v| v["result"].as_str().map(String::from))
        .unwrap_or_else(|| stdout.to_string())
}

/// The line a reviewer puts above what must change.
const MUST_CHANGE: &str = "MUST CHANGE";

/// `line` is the `MUST CHANGE:` line, however it is dressed (`## Must
/// change`, `**MUST CHANGE:**`).
fn is_must_change(line: &str) -> bool {
    line.trim_matches(|c: char| c == '#' || c == '*' || c == ':' || c.is_whitespace())
        .eq_ignore_ascii_case(MUST_CHANGE)
}

/// A `- ` line answering for one binding decision: `D-1: kept —
/// src/a.rs:10`, `**D-2**: not touched`, `D-3 — VIOLATED: …`.
fn decision(item: &str) -> Option<DecisionCheck> {
    static R: OnceLock<Regex> = OnceLock::new();
    let re = R.get_or_init(|| {
        Regex::new(
            r"(?i)^\**(D-\d+)\**\s*[:—–-]\s*\**(kept|violated|not[ -]touched)\b\**[\s:—–-]*(.*)$",
        )
        .expect("static regex")
    });
    let c = re.captures(item.trim())?;
    let status = match c[2].to_ascii_lowercase().as_str() {
        "kept" => DecisionStatus::Kept,
        "violated" => DecisionStatus::Violated,
        _ => DecisionStatus::NotTouched,
    };
    Some(DecisionCheck {
        id: c[1].to_ascii_uppercase(),
        status,
        note: c[3].trim().to_string(),
    })
}

/// What a parsed verdict is worth against the binding decisions the task
/// cites (`required`). A decision answered `violated` is never approved,
/// and is a finding even when the reviewer left it out of `MUST CHANGE:`.
/// An approval that does not answer for a required decision does not
/// count: a missing answer is missing evidence, like a missing verdict.
pub fn judge(mut verdict: Verdict, required: &BTreeSet<String>) -> Verdict {
    let violated: Vec<String> = verdict
        .decisions
        .iter()
        .filter(|d| d.status == DecisionStatus::Violated)
        .filter(|d| !verdict.findings.iter().any(|f| f.contains(&d.id)))
        .map(|d| match d.note.is_empty() {
            true => format!("binding decision {} is violated", d.id),
            false => format!("binding decision {} is violated: {}", d.id, d.note),
        })
        .collect();
    let any_violated = verdict
        .decisions
        .iter()
        .any(|d| d.status == DecisionStatus::Violated);
    if any_violated {
        if verdict.approved {
            verdict.findings.clear();
        }
        verdict.approved = false;
        verdict.findings.extend(violated);
        return verdict;
    }
    if verdict.approved {
        let missing: Vec<&str> = required
            .iter()
            .filter(|id| !verdict.decisions.iter().any(|d| &d.id == *id))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            return Verdict {
                approved: false,
                findings: vec![format!(
                    "the review approved without saying whether binding decision(s) {} are kept; \
                     its approval does not count",
                    missing.join(", ")
                )],
                decisions: verdict.decisions,
            };
        }
    }
    verdict
}

/// The verdict in an answer: its last `VERDICT:` line, with the `- `
/// findings before it — for `CHANGES`, only those under the last `MUST
/// CHANGE:` line when the answer has one, so what the reviewer found right
/// is not fed back as a failure. `- D-n: kept|not touched|violated` lines
/// anywhere before the verdict are its answers for the binding decisions,
/// not findings. No verdict is not an approval.
pub fn parse(answer: &str) -> Verdict {
    let lines: Vec<&str> = answer.lines().map(str::trim).collect();
    let Some(at) = lines
        .iter()
        .rposition(|l| l.to_ascii_uppercase().starts_with("VERDICT:"))
    else {
        return Verdict::refused("the review gave no verdict");
    };
    let word = lines[at]["VERDICT:".len()..].trim().to_ascii_uppercase();
    let from = match word.as_str() {
        "CHANGES" => lines[..at]
            .iter()
            .rposition(|l| is_must_change(l))
            .map_or(0, |i| i + 1),
        _ => 0,
    };
    let mut decisions: Vec<DecisionCheck> = Vec::new();
    for d in lines[..at]
        .iter()
        .filter_map(|l| l.strip_prefix("- "))
        .filter_map(decision)
    {
        // The last answer for a decision is the one that stands.
        decisions.retain(|e| e.id != d.id);
        decisions.push(d);
    }
    let findings: Vec<String> = lines[from..at]
        .iter()
        .filter_map(|l| l.strip_prefix("- "))
        .filter(|f| decision(f).is_none())
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .take(MAX_FINDINGS)
        .collect();
    let violated = decisions
        .iter()
        .any(|d| d.status == DecisionStatus::Violated);
    match word.as_str() {
        "APPROVE" => Verdict {
            approved: true,
            findings,
            decisions,
        },
        // A violated decision is itself what must change (`judge`).
        "CHANGES" if !findings.is_empty() || violated => Verdict {
            approved: false,
            findings,
            decisions,
        },
        "CHANGES" => Verdict::refused("the review asked for changes without naming any"),
        other => Verdict::refused(format!("the review gave an unknown verdict `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_keeps_its_notes() {
        let v = parse("Looks right.\n- src/a.rs: fine\n\nVERDICT: APPROVE\n");
        assert!(v.approved);
        assert_eq!(v.findings, ["src/a.rs: fine"]);
    }

    #[test]
    fn changes_carry_the_findings() {
        let v =
            parse("- src/a.rs: AC-02 has no test\n- src/b.rs: debug print left\nVERDICT: CHANGES");
        assert!(!v.approved);
        assert_eq!(
            v.findings,
            ["src/a.rs: AC-02 has no test", "src/b.rs: debug print left"]
        );
    }

    /// RUN-196: 13 `- ` lines, 2 of them to fix — only those go back.
    #[test]
    fn changes_carry_only_what_must_change() {
        let v = parse(
            "- **Routes:** wired as D-3 requires.\n- AC-04: `TestJoinConcurrent`.\n\n\
             MUST CHANGE:\n- docs/swagger: run `make gen-swagger`\n- openapi.yaml: add the paths\n\
             VERDICT: CHANGES",
        );
        assert!(!v.approved);
        assert_eq!(
            v.findings,
            [
                "docs/swagger: run `make gen-swagger`",
                "openapi.yaml: add the paths"
            ]
        );
        for heading in ["## Must change", "**MUST CHANGE:**", "must change:"] {
            let v = parse(&format!("- fine\n{heading}\n- a: fix\nVERDICT: CHANGES"));
            assert_eq!(v.findings, ["a: fix"], "{heading}");
        }
        // Nothing under it is still no finding, and an approval keeps its notes.
        assert_eq!(
            parse("- fine\nMUST CHANGE:\nVERDICT: CHANGES"),
            Verdict::refused("the review asked for changes without naming any")
        );
        assert_eq!(parse("- fine\nVERDICT: APPROVE").findings, ["fine"]);
    }

    #[test]
    fn no_verdict_or_an_empty_one_is_not_an_approval() {
        assert_eq!(
            parse("All good!"),
            Verdict::refused("the review gave no verdict")
        );
        assert_eq!(
            parse("VERDICT: CHANGES"),
            Verdict::refused("the review asked for changes without naming any")
        );
        assert!(!parse("VERDICT: maybe").approved);
        // The last verdict line decides.
        assert!(parse("VERDICT: APPROVE\n- a: wrong\nVERDICT: CHANGES").findings == ["a: wrong"]);
    }

    fn ids(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn decision_lines_are_answers_not_findings() {
        let v = parse(
            "DECISIONS:\n- D-1: kept — src/a.rs:17\n- **D-2**: not touched\n- D-3 — Kept: b.rs:9\n\
             - src/a.rs: fine\nVERDICT: APPROVE",
        );
        assert!(v.approved);
        assert_eq!(v.findings, ["src/a.rs: fine"]);
        let got: Vec<(&str, DecisionStatus, &str)> = v
            .decisions
            .iter()
            .map(|d| (d.id.as_str(), d.status, d.note.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("D-1", DecisionStatus::Kept, "src/a.rs:17"),
                ("D-2", DecisionStatus::NotTouched, ""),
                ("D-3", DecisionStatus::Kept, "b.rs:9"),
            ]
        );
        // A finding that only talks about a decision stays a finding.
        let v = parse("MUST CHANGE:\n- D-3: move the check into the transaction\nVERDICT: CHANGES");
        assert_eq!(v.findings, ["D-3: move the check into the transaction"]);
        assert!(v.decisions.is_empty());
    }

    #[test]
    fn an_approval_must_answer_for_every_cited_decision() {
        let answer = "- D-1: kept — src/a.rs:17\nVERDICT: APPROVE";
        assert!(judge(parse(answer), &ids(&["D-1"])).approved);
        assert!(judge(parse(answer), &ids(&[])).approved);
        let v = judge(parse(answer), &ids(&["D-1", "D-2"]));
        assert!(!v.approved);
        assert!(v.findings[0].contains("D-2"), "{:?}", v.findings);
        assert!(!v.findings[0].contains("D-1"), "{:?}", v.findings);
        assert_eq!(v.decisions.len(), 1, "what it did answer is kept");
    }

    #[test]
    fn a_violated_decision_is_never_approved() {
        let v = judge(
            parse(
                "- fine\n- D-3: violated — service.go:84 checks before BeginTx\nVERDICT: APPROVE",
            ),
            &ids(&["D-3"]),
        );
        assert!(!v.approved);
        assert_eq!(
            v.findings,
            ["binding decision D-3 is violated: service.go:84 checks before BeginTx"]
        );
        // Left out of MUST CHANGE, it is still fed back; named there, once.
        let v = judge(
            parse("- D-3: violated — late\nMUST CHANGE:\n- a.rs: fix\nVERDICT: CHANGES"),
            &ids(&[]),
        );
        assert_eq!(
            v.findings,
            ["a.rs: fix", "binding decision D-3 is violated: late"]
        );
        let v = judge(
            parse("- D-3: violated — late\nMUST CHANGE:\n- D-3: move it\nVERDICT: CHANGES"),
            &ids(&[]),
        );
        assert_eq!(v.findings, ["D-3: move it"]);
        let v = judge(parse("- D-3: violated\nVERDICT: CHANGES"), &ids(&[]));
        assert_eq!(v.findings, ["binding decision D-3 is violated"]);
    }

    #[test]
    fn the_answer_is_the_streams_result() {
        let stream = concat!(
            r#"{"type":"system","subtype":"init"}"#,
            "\n",
            r#"{"type":"result","subtype":"success","result":"- x: y\nVERDICT: CHANGES"}"#,
            "\n"
        );
        assert_eq!(answer(stream), "- x: y\nVERDICT: CHANGES");
        assert_eq!(
            answer("plain text\nVERDICT: APPROVE"),
            "plain text\nVERDICT: APPROVE"
        );
    }
}
