//! What a run's verification runs, and which of its failures were there
//! before the run's change.
//!
//! `project.test_scope: affected` (the default) narrows the test command
//! to the code the change can reach. For Go, the packages holding a file
//! changed since the run's start and every package whose build or tests
//! import one of them (`go list -test -deps`) replace `./...` in the test
//! command. A change to `go.mod`, `go.sum` or `go.work`, a command without
//! `./...`, a `go list` that fails, or nothing affected runs the whole
//! command; other languages always do.
//!
//! `execution.baseline_compare` (on by default): when the verification
//! fails with named failures, the same command runs once on the run's
//! start commit in a throwaway detached worktree, cached by commit and
//! command under `.zforge/runs/.baseline/`. A failure that also fails there
//! is not the run's: it is tolerated like a known failure — for Go only
//! when the same test failed in the same package with the same signature
//! (its first assertion line, [`observe`]). A failure the baseline cannot
//! name (unreadable output) is never tolerated, and neither is a package
//! whose tests never ran (a build or setup failure, a TestMain exit —
//! [`is_package_failure`]): failing before the change too does not show
//! its tests pass (V153-002).

use super::git;
use crate::config::{Config, TestScope};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Longest `go list` may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(300);
/// Files whose change can affect every Go package.
const GO_MODULE_FILES: &[&str] = &["go.mod", "go.sum", "go.work", "go.work.sum"];

/// The command a verification runs, and why it is narrower when it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verify {
    pub command: String,
    /// Packages the command was narrowed to; empty when it runs whole.
    pub packages: Vec<String>,
}

/// The verification command for `work_dir`, changed since `start`.
pub fn verify_command(config: &Config, work_dir: &Path, start: &str) -> Verify {
    let whole = Verify {
        command: config.project.test_command.clone(),
        packages: Vec::new(),
    };
    if config.project.test_scope == TestScope::Full || !is_go(&config.project.language) {
        return whole;
    }
    let cmd = &config.project.test_command;
    if !cmd.contains("./...") {
        return whole;
    }
    match go_affected(work_dir, start) {
        Ok(Some(pkgs)) if !pkgs.is_empty() => Verify {
            command: cmd.replacen("./...", &pkgs.join(" "), 1),
            packages: pkgs,
        },
        Ok(_) => whole,
        Err(e) => {
            eprintln!("warning: running the whole test command: {e:#}");
            whole
        }
    }
}

fn is_go(language: &str) -> bool {
    matches!(language, "go" | "golang")
}

/// Files changed in `work_dir` since `start`, committed or not, relative
/// to `work_dir`.
fn changed_files(work_dir: &Path, start: &str) -> Result<Vec<String>> {
    let mut files: BTreeSet<String> =
        git::ok(work_dir, &["diff", "--name-only", "--relative", start])?
            .lines()
            .map(String::from)
            .collect();
    files.extend(
        git::ok(work_dir, &["ls-files", "--others", "--exclude-standard"])?
            .lines()
            .map(String::from),
    );
    Ok(files.into_iter().filter(|f| !f.is_empty()).collect())
}

/// The Go packages the change since `start` can affect, sorted; `None`
/// when the whole module can be (a module file changed).
fn go_affected(work_dir: &Path, start: &str) -> Result<Option<Vec<String>>> {
    let changed = changed_files(work_dir, start)?;
    if changed.iter().any(|f| {
        let name = f.rsplit('/').next().unwrap_or(f);
        GO_MODULE_FILES.contains(&name)
    }) {
        return Ok(None);
    }
    let graph = go_graph(work_dir)?;
    Ok(Some(affected(&graph, &changed)))
}

/// One package of `go list -test`: its directory relative to the module
/// root and every package its build and tests depend on.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Package {
    dir: String,
    deps: BTreeSet<String>,
}

/// `go list -test -deps`-style graph of the module's packages, keyed by
/// import path; test variants are folded into their package.
fn go_graph(work_dir: &Path) -> Result<BTreeMap<String, Package>> {
    let mut cmd = Command::new("go");
    cmd.args([
        "list",
        "-test",
        "-e",
        "-f",
        "{{.ImportPath}}\t{{.Dir}}\t{{join .Deps \" \"}}",
        "./...",
    ])
    .current_dir(work_dir);
    let out = crate::process::run_bounded(cmd, None, LIST_TIMEOUT).context("run `go list`")?;
    if out.timed_out || out.exit_code() != 0 {
        anyhow::bail!(
            "`go list` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let root = std::fs::canonicalize(work_dir).unwrap_or_else(|_| work_dir.to_path_buf());
    Ok(parse_graph(&String::from_utf8_lossy(&out.stdout), &root))
}

/// The package a `go list -test` import path belongs to: `p [p.test]`,
/// `p.test` and `p_test [p.test]` are all `p`.
fn base_package(import: &str) -> &str {
    let import = import.split(" [").next().unwrap_or(import);
    let import = import.strip_suffix(".test").unwrap_or(import);
    import.strip_suffix("_test").unwrap_or(import)
}

fn parse_graph(text: &str, root: &Path) -> BTreeMap<String, Package> {
    let mut graph: BTreeMap<String, Package> = BTreeMap::new();
    for line in text.lines() {
        let mut cols = line.split('\t');
        let (Some(import), Some(dir)) = (cols.next(), cols.next()) else {
            continue;
        };
        let deps = cols.next().unwrap_or("");
        let pkg = graph.entry(base_package(import).to_string()).or_default();
        if pkg.dir.is_empty() && !dir.is_empty() {
            let dir = Path::new(dir);
            let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
            pkg.dir = canon
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        pkg.deps
            .extend(deps.split_whitespace().map(|d| base_package(d).to_string()));
    }
    graph
}

/// Packages holding a `changed` file (or under whose directory it sits,
/// for embedded files) and the packages depending on them.
fn affected(graph: &BTreeMap<String, Package>, changed: &[String]) -> Vec<String> {
    let by_dir: BTreeMap<&str, &str> = graph
        .iter()
        .map(|(import, p)| (p.dir.as_str(), import.as_str()))
        .collect();
    let mut touched: BTreeSet<&str> = BTreeSet::new();
    for file in changed {
        // The nearest package directory at or above the file: `go:embed`
        // reaches files below a package's directory.
        let mut dir = PathBuf::from(file);
        while dir.pop() {
            if let Some(import) = by_dir.get(dir.to_string_lossy().as_ref()) {
                touched.insert(import);
                break;
            }
        }
    }
    let mut out: BTreeSet<String> = touched.iter().map(|s| s.to_string()).collect();
    for (import, p) in graph {
        if p.deps.iter().any(|d| touched.contains(d.as_str())) {
            out.insert(import.clone());
        }
    }
    out.into_iter().collect()
}

/// One failing test and the package it failed in (Go); the package is
/// empty where the output does not say. Two packages often hold a test of
/// the same name (`TestNew`): only the pair says it is the same failure.
pub type Failure = (String, String);

/// What failed in one run of the test command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observed {
    pub failed: BTreeSet<Failure>,
    /// Go: each failing test's signature — its first assertion line
    /// (`<file>.go:<n>: <message>`) without the line number, with
    /// testify's `Error:` line when the message is on it. Absent where the
    /// output shows none.
    pub signatures: BTreeMap<Failure, String>,
}

impl Observed {
    /// The packages whose tests never ran ([`is_package_failure`]).
    pub fn package_failures(&self) -> impl Iterator<Item = &Failure> {
        self.failed.iter().filter(|f| is_package_failure(f))
    }
}

/// A failure of a whole package rather than of a test: a build or setup
/// failure, a TestMain exit. The runner names it `<pkg>` or
/// `<pkg> [<what> failed]`. Its tests never ran, so nothing about them is
/// known — never a failure the baseline can tolerate.
pub fn is_package_failure(f: &Failure) -> bool {
    !f.0.is_empty() && (f.1 == f.0 || f.1.starts_with(&format!("{} [", f.0)))
}

/// The failures of a test run as [`Failure`]s: for Go read from `raw` —
/// each `--- FAIL:` line belongs to the package whose `FAIL` line follows,
/// and a package failing without one (a build error) is its own failure,
/// named as the runner names it — for other languages `names` unqualified.
pub fn failures(language: &str, raw: &str, names: &[String]) -> BTreeSet<Failure> {
    observe(language, raw, names).failed
}

/// [`failures`] with each Go failure's signature.
pub fn observe(language: &str, raw: &str, names: &[String]) -> Observed {
    if !is_go(language) {
        return Observed {
            failed: names.iter().map(|n| (String::new(), n.clone())).collect(),
            signatures: BTreeMap::new(),
        };
    }
    let mut out = Observed::default();
    // Failing tests waiting for their package's `FAIL` line, each with the
    // signature read after its `--- FAIL:` line (plain `go test`).
    let mut pending: Vec<(String, Option<String>)> = Vec::new();
    // `go test -v` prints a test's messages under its `=== RUN` line,
    // before its `--- FAIL:` line.
    let mut running: Option<String> = None;
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    // Where the next message line goes, and whether it still wants
    // testify's `Error:` line.
    let mut after_fail: Option<usize> = None;
    let mut open: Option<Target> = None;
    for line in raw.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("--- FAIL: ") {
            pending.push((
                rest.split_whitespace().next().unwrap_or(rest).to_string(),
                None,
            ));
            after_fail = Some(pending.len() - 1);
            open = None;
        } else if t.starts_with("--- ") {
            after_fail = None;
            open = None;
        } else if let Some(rest) = t.strip_prefix("=== ") {
            after_fail = None;
            open = None;
            let mut words = rest.split_whitespace();
            if let (Some("RUN" | "CONT" | "NAME"), Some(name)) = (words.next(), words.next()) {
                running = Some(name.to_string());
            }
        } else if let Some(rest) = t.strip_prefix("FAIL\t") {
            let named = rest.split('\t').next().unwrap_or(rest).trim();
            let pkg = named.split(" [").next().unwrap_or(named).to_string();
            if pending.is_empty() {
                out.failed.insert((pkg.clone(), named.to_string()));
            }
            for (n, sig) in pending.drain(..) {
                let f = (pkg.clone(), n);
                if let Some(sig) = sig.or_else(|| seen.get(&f.1).cloned()) {
                    out.signatures.insert(f.clone(), sig);
                }
                out.failed.insert(f);
            }
            seen.clear();
            (running, after_fail, open) = (None, None, None);
        } else if t.starts_with("ok ") || t.starts_with("ok\t") || t.starts_with("?   \t") {
            pending.clear();
            seen.clear();
            (running, after_fail, open) = (None, None, None);
        } else if let Some(rest) = open.as_ref().and_then(|_| t.strip_prefix("Error:")) {
            let rest = normalize(rest.trim());
            match open.take() {
                Some(Target::Pending(i)) => {
                    if let Some(s) = pending[i].1.as_mut() {
                        s.push(' ');
                        s.push_str(&rest);
                    }
                }
                Some(Target::Seen(n)) => {
                    if let Some(s) = seen.get_mut(&n) {
                        s.push(' ');
                        s.push_str(&rest);
                    }
                }
                None => {}
            }
        } else if let Some((sig, empty)) = signature(t) {
            if let Some(i) = after_fail.filter(|&i| pending[i].1.is_none()) {
                pending[i].1 = Some(sig);
                open = empty.then_some(Target::Pending(i));
            } else if let Some(n) = running.as_ref().filter(|n| !seen.contains_key(*n)) {
                seen.insert(n.clone(), sig);
                open = empty.then(|| Target::Seen(n.clone()));
            }
        }
    }
    // Names the output gave no package for still count.
    for (n, _) in pending {
        out.failed.insert((String::new(), n));
    }
    out
}

/// Where a testify `Error:` line completes a signature.
enum Target {
    Pending(usize),
    Seen(String),
}

/// A Go test message line `<file>.go:<n>: <message>` as a signature —
/// `<file>.go: <message>` — and whether its message is empty (testify puts
/// it on a later `Error:` line).
fn signature(line: &str) -> Option<(String, bool)> {
    let at = line.find(".go:")?;
    let file = &line[..at + 3];
    if file.contains(char::is_whitespace) {
        return None;
    }
    let rest = &line[at + 4..];
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let message = rest[digits..].strip_prefix(':')?;
    if digits == 0 {
        return None;
    }
    let message = normalize(message.trim());
    let empty = message.is_empty();
    Some((format!("{file}: {message}"), empty))
}

/// A message with what differs from run to run for the same failure —
/// pointer addresses — taken out.
fn normalize(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find("0x") {
        out.push_str(&rest[..at]);
        let hex = rest[at + 2..]
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(rest.len() - at - 2);
        out.push_str(if hex > 0 { "0x…" } else { "0x" });
        rest = &rest[at + 2 + hex..];
    }
    out.push_str(rest);
    out
}

/// The test names of `now` all of whose failures also happened in
/// `before`, the same way where both show how: what the baseline
/// tolerates. A package whose tests never ran is never among them.
pub fn tolerated(now: &Observed, before: &Observed) -> Vec<String> {
    let mut names: BTreeMap<&str, bool> = BTreeMap::new();
    for f in &now.failed {
        let same = match (now.signatures.get(f), before.signatures.get(f)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        let ok = !is_package_failure(f) && before.failed.contains(f) && same;
        names
            .entry(f.1.as_str())
            .and_modify(|all| *all &= ok)
            .or_insert(ok);
    }
    names
        .into_iter()
        .filter(|(_, ok)| *ok)
        .map(|(n, _)| n.to_string())
        .collect()
}

/// What the test command did on a run's start commit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Baseline {
    pub failed: Vec<Failure>,
    #[serde(default)]
    pub signatures: Vec<(Failure, String)>,
}

/// The command to run on the baseline for `now`: for Go, `./...` of the
/// test command replaced by just the packages failing now — the rest
/// cannot tolerate anything; otherwise `command` as it is.
fn baseline_command(config: &Config, command: &str, now: &Observed) -> String {
    let pkgs: BTreeSet<&str> = now.failed.iter().map(|f| f.0.as_str()).collect();
    let test = &config.project.test_command;
    if is_go(&config.project.language) && test.contains("./...") && !pkgs.contains("") {
        let list: Vec<&str> = pkgs.into_iter().collect();
        return test.replacen("./...", &list.join(" "), 1);
    }
    command.to_string()
}

/// The failures (`failures`) of the test command on `commit`, run for what
/// fails now (`now`, from `command`) — from the cache, or by running it in
/// a throwaway detached worktree of `project_root`.
pub fn baseline_failures(
    project_root: &Path,
    run_id: &str,
    commit: &str,
    command: &str,
    config: &Config,
    now: &Observed,
) -> Result<Observed> {
    let command = baseline_command(config, command, now);
    let cache = baseline_dir(project_root).join(format!(
        "{commit}-v3-{}.json",
        &crate::intake::hash::sha256(&command)[..16]
    ));
    if let Some(b) = std::fs::read(&cache)
        .ok()
        .and_then(|b| serde_json::from_slice::<Baseline>(&b).ok())
    {
        return Ok(Observed {
            failed: b.failed.into_iter().collect(),
            signatures: b.signatures.into_iter().collect(),
        });
    }
    let dir = super::worktree::path_for(project_root, &format!("base-{run_id}"));
    let dir_s = dir.to_string_lossy().into_owned();
    {
        let _lock = super::worktree::worktree_lock();
        if dir.exists() {
            let _ = git::run(project_root, &["worktree", "remove", "--force", &dir_s]);
        }
        git::ok(
            project_root,
            &["worktree", "add", "--detach", &dir_s, commit],
        )
        .with_context(|| format!("check out {commit} to run the baseline"))?;
    }
    let result = crate::runner::run_with_language(
        &command,
        &dir,
        config.execution.test_timeout_secs,
        &config.project.language,
    );
    {
        let _lock = super::worktree::worktree_lock();
        let _ = git::run(project_root, &["worktree", "remove", "--force", &dir_s]);
        let _ = git::run(project_root, &["worktree", "prune"]);
    }
    let result = result?;
    if result.timed_out {
        anyhow::bail!("the baseline run timed out");
    }
    let observed = if result.passed {
        Observed::default()
    } else {
        observe(
            &config.project.language,
            &result.raw_output,
            &result.failed_names,
        )
    };
    let b = Baseline {
        failed: observed.failed.iter().cloned().collect(),
        signatures: observed
            .signatures
            .iter()
            .map(|(f, s)| (f.clone(), s.clone()))
            .collect(),
    };
    std::fs::create_dir_all(baseline_dir(project_root))?;
    crate::fs::write_atomic(&cache, &serde_json::to_vec(&b)?)?;
    Ok(observed)
}

/// How a failing test run is judged against its start commit and the
/// pinned known-failure list (V153-002) — the same for a task run and an
/// integration run's test command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judged {
    /// The names [`super::known_failures::evaluate`] may excuse: the pinned
    /// list, less the package failures it may not excuse, plus the tests
    /// failing the same way on the start commit.
    pub known: Vec<String>,
    /// Tests excused because they fail the same way on the start commit.
    pub baseline_tolerated: Vec<String>,
    /// Package failures the pinned list excuses: their tests never ran, so
    /// they are not checked — which is not passed.
    pub not_checked: Vec<String>,
    /// Why a package failure still counts, for the agent and the record.
    pub note: Option<String>,
}

/// Judge `result` of `verify` on a tree started at `start`, `pinned` the
/// handover's known-failure list. A package whose tests never ran
/// ([`is_package_failure`]) is never excused by the start commit; the
/// pinned list excuses it only when the command was not narrowed to the
/// change's reach (`verify.packages` empty) — then it is not checked. In
/// the reach it always counts.
pub fn judge(
    project_root: &Path,
    run_id: &str,
    start: &str,
    config: &Config,
    pinned: &[String],
    verify: &Verify,
    result: &crate::runner::TestResult,
) -> Judged {
    let mut j = Judged {
        known: pinned.to_vec(),
        ..Judged::default()
    };
    if result.passed || result.timed_out || result.failed_names.is_empty() {
        return j;
    }
    let now = observe(
        &config.project.language,
        &result.raw_output,
        &result.failed_names,
    );
    let narrowed = !verify.packages.is_empty();
    let mut counted: Vec<String> = Vec::new();
    for f in now.package_failures() {
        if !narrowed && pinned.contains(&f.1) {
            j.not_checked.push(f.1.clone());
        } else {
            j.known.retain(|k| k != &f.1);
            counted.push(f.1.clone());
        }
    }
    let tests_failed = now.failed.iter().any(|f| !is_package_failure(f));
    if config.execution.baseline_compare && tests_failed {
        match baseline_failures(project_root, run_id, start, &verify.command, config, &now) {
            Ok(before) => {
                let new: Vec<String> = tolerated(&now, &before)
                    .into_iter()
                    .filter(|t| !j.known.contains(t))
                    .collect();
                if !new.is_empty() {
                    eprintln!(
                        "{run_id}: {} failure(s) also fail the same way before this change; not counted",
                        new.len()
                    );
                }
                j.baseline_tolerated = new.clone();
                j.known.extend(new);
            }
            Err(e) => eprintln!("warning: no baseline to compare with: {e:#}"),
        }
    }
    if !counted.is_empty() {
        j.note = Some(if narrowed {
            format!(
                "(the tests of {} never ran — a build or setup failure — in code this change \
                 reaches; failing before the change too does not excuse it)",
                counted.join(", ")
            )
        } else {
            format!(
                "(the tests of {} never ran — a build or setup failure; failing before the \
                 change too does not excuse it. If it is the environment's, record it at a \
                 terminal with `zforge onboard baseline --known` and hand over again)",
                counted.join(", ")
            )
        });
    }
    j
}

fn baseline_dir(project_root: &Path) -> PathBuf {
    super::runs_dir(project_root).join(".baseline")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> BTreeMap<String, Package> {
        let root = Path::new("/m");
        parse_graph(
            "ex.com/m/a\t/m/a\tfmt\n\
             ex.com/m/a [ex.com/m/a.test]\t/m/a\tfmt testing\n\
             ex.com/m/b\t/m/b\tex.com/m/a fmt\n\
             ex.com/m/c_test [ex.com/m/c.test]\t/m/c\tex.com/m/a ex.com/m/b testing\n\
             ex.com/m/c.test\t\tex.com/m/c_test\n\
             ex.com/m/d\t/m/d\tfmt\n\
             ex.com/m\t/m\tfmt\n",
            root,
        )
    }

    #[test]
    fn a_failure_is_its_package_and_its_name() {
        let raw = "--- FAIL: TestNew (0.00s)\nFAIL\nFAIL\texample.com/a\t0.1s\n\
                   ok  \texample.com/b\t0.1s\n\
                   --- FAIL: TestNew (0.00s)\n    --- FAIL: TestNew/case (0.00s)\nFAIL\texample.com/c\t0.1s\n\
                   FAIL\texample.com/d [build failed]\n";
        let f = failures("go", raw, &[]);
        let pair = |p: &str, n: &str| (p.to_string(), n.to_string());
        assert_eq!(
            f,
            BTreeSet::from([
                pair("example.com/a", "TestNew"),
                pair("example.com/c", "TestNew"),
                pair("example.com/c", "TestNew/case"),
                pair("example.com/d", "example.com/d [build failed]"),
            ])
        );
        // TestNew failed in a before, but in c it is new: not tolerated.
        // d did not build before either, but its tests never ran: a build
        // failure is never the baseline's (V153-002).
        let before = BTreeSet::from([
            pair("example.com/a", "TestNew"),
            pair("example.com/d", "example.com/d [build failed]"),
        ]);
        let now = observe("go", raw, &[]);
        let before = Observed {
            failed: before,
            signatures: BTreeMap::new(),
        };
        assert!(tolerated(&now, &before).is_empty());
        let old = observe(
            "go",
            "--- FAIL: TestNew (0.00s)\nFAIL\texample.com/c\t0.1s\n",
            &[],
        );
        let only_old = observe(
            "go",
            "--- FAIL: TestNew (0.00s)\nFAIL\texample.com/a\t0.1s\n",
            &[],
        );
        assert_eq!(tolerated(&only_old, &before), ["TestNew"]);
        assert!(tolerated(&old, &before).is_empty());
        assert_eq!(
            failures("rust", "", &["t1".into()]),
            BTreeSet::from([pair("", "t1")])
        );
    }

    #[test]
    fn the_baseline_runs_only_the_failing_packages() {
        let config: Config = serde_yaml::from_str(
            "project:\n  name: p\n  language: go\n  test_command: \"go test -count=1 ./...\"\n",
        )
        .unwrap();
        let now = Observed {
            failed: BTreeSet::from([
                ("example.com/a".to_string(), "TestX".to_string()),
                ("example.com/c".to_string(), "TestY".to_string()),
            ]),
            signatures: BTreeMap::new(),
        };
        assert_eq!(
            baseline_command(&config, "go test -count=1 x y z", &now),
            "go test -count=1 example.com/a example.com/c"
        );
        let unknown = Observed {
            failed: BTreeSet::from([(String::new(), "TestX".to_string())]),
            signatures: BTreeMap::new(),
        };
        assert_eq!(baseline_command(&config, "scoped", &unknown), "scoped");
    }

    fn pair(p: &str, n: &str) -> Failure {
        (p.to_string(), n.to_string())
    }

    #[test]
    fn a_package_whose_tests_never_ran_is_a_package_failure() {
        assert!(is_package_failure(&pair(
            "ex.com/d",
            "ex.com/d [setup failed]"
        )));
        assert!(is_package_failure(&pair(
            "ex.com/d",
            "ex.com/d [build failed]"
        )));
        // A TestMain exit names the package alone.
        assert!(is_package_failure(&pair("ex.com/d", "ex.com/d")));
        assert!(!is_package_failure(&pair("ex.com/d", "TestD")));
        assert!(!is_package_failure(&pair("", "TestD")));
    }

    /// E-002: the same 41 `[setup failed]` packages on both sides were
    /// tolerated; now none is.
    #[test]
    fn a_setup_failure_on_the_baseline_too_is_never_tolerated() {
        let raw = "# ex.com/m/a\nsetup failed: cannot find module\n\
                   FAIL\tex.com/m/a [setup failed]\n\
                   --- FAIL: TestOld (0.00s)\n    old_test.go:9: want 1\nFAIL\nFAIL\tex.com/m/b\t0.1s\n";
        let now = observe("go", raw, &[]);
        let before = now.clone();
        assert_eq!(now.package_failures().count(), 1);
        assert_eq!(tolerated(&now, &before), ["TestOld"]);
    }

    #[test]
    fn a_failure_is_signed_by_its_first_assertion_line() {
        let plain = "--- FAIL: TestA (0.00s)\n    a_test.go:12: got 0x1f2e, want nil\n    a_test.go:13: second\n\
                     --- FAIL: TestB (0.00s)\n    --- FAIL: TestB/case (0.00s)\n        b_test.go:7: boom\n\
                     FAIL\nFAIL\tex.com/p\t0.1s\n";
        let o = observe("go", plain, &[]);
        assert_eq!(
            o.signatures[&pair("ex.com/p", "TestA")],
            "a_test.go: got 0x…, want nil"
        );
        assert_eq!(
            o.signatures[&pair("ex.com/p", "TestB/case")],
            "b_test.go: boom"
        );
        // The parent prints nothing of its own.
        assert!(!o.signatures.contains_key(&pair("ex.com/p", "TestB")));

        // `go test -v` prints the message before the `--- FAIL:` line.
        let verbose =
            "=== RUN   TestA\n    a_test.go:40: got 0x9, want nil\n--- FAIL: TestA (0.00s)\n\
                       === RUN   TestC\n--- PASS: TestC (0.00s)\nFAIL\nFAIL\tex.com/p\t0.1s\n";
        let v = observe("go", verbose, &[]);
        assert_eq!(
            v.signatures[&pair("ex.com/p", "TestA")],
            "a_test.go: got 0x…, want nil"
        );

        // testify puts the message on its `Error:` line.
        let testify =
            "--- FAIL: TestT (0.00s)\n    t_test.go:5: \n        \tError Trace:\t/x/t_test.go:5\n\
                       \tError:      \tNot equal: 1 != 2\nFAIL\nFAIL\tex.com/p\t0.1s\n";
        let t = observe("go", testify, &[]);
        assert_eq!(
            t.signatures[&pair("ex.com/p", "TestT")],
            "t_test.go:  Not equal: 1 != 2"
        );
    }

    #[test]
    fn the_same_test_failing_another_way_is_not_tolerated() {
        let at = |msg: &str| {
            observe(
                "go",
                &format!(
                    "--- FAIL: TestA (0.00s)\n    a_test.go:3: {msg}\nFAIL\nFAIL\tex.com/p\t0.1s\n"
                ),
                &[],
            )
        };
        assert_eq!(tolerated(&at("want 1"), &at("want 1")), ["TestA"]);
        assert!(tolerated(&at("nil pointer"), &at("want 1")).is_empty());
        // Line numbers move with the code; that is the same failure.
        let moved = observe(
            "go",
            "--- FAIL: TestA (0.00s)\n    a_test.go:30: want 1\nFAIL\nFAIL\tex.com/p\t0.1s\n",
            &[],
        );
        assert_eq!(tolerated(&moved, &at("want 1")), ["TestA"]);
        // No signature on one side: the pair decides, as before.
        let bare = observe(
            "go",
            "--- FAIL: TestA (0.00s)\nFAIL\nFAIL\tex.com/p\t0.1s\n",
            &[],
        );
        assert_eq!(tolerated(&at("x"), &bare), ["TestA"]);
    }

    /// A package whose tests never ran: in the change's reach it always
    /// counts; outside a narrowed command the pinned list may leave it
    /// not checked; unlisted it counts, with how to record it.
    #[test]
    fn a_package_failure_is_excused_only_by_the_pinned_list_and_only_unnarrowed() {
        let config: Config = serde_yaml::from_str(
            "project:\n  name: p\n  language: go\n  test_command: \"go test ./...\"\n\
             execution:\n  baseline_compare: false\n",
        )
        .unwrap();
        let raw = "FAIL\tex.com/m/a [setup failed]\nok  \tex.com/m/b\t0.1s\nFAIL\n";
        let result = crate::runner::parse_test_output(raw, "go");
        let name = "ex.com/m/a [setup failed]".to_string();
        let pinned = vec![name.clone()];
        let at = |packages: Vec<String>, pinned: &[String]| {
            let verify = Verify {
                command: "go test ./...".into(),
                packages,
            };
            judge(
                Path::new("/nowhere"),
                "RUN-1",
                "HEAD",
                &config,
                pinned,
                &verify,
                &result,
            )
        };

        let narrowed = at(vec!["ex.com/m/a".into()], &pinned);
        assert!(narrowed.known.is_empty());
        assert!(narrowed.not_checked.is_empty());
        assert!(narrowed
            .note
            .unwrap()
            .contains("in code this change reaches"));

        let whole = at(Vec::new(), &pinned);
        assert_eq!(whole.not_checked, std::slice::from_ref(&name));
        assert_eq!(whole.known, std::slice::from_ref(&name));
        assert!(whole.note.is_none());

        let unlisted = at(Vec::new(), &[]);
        assert!(unlisted.not_checked.is_empty());
        assert!(unlisted
            .note
            .unwrap()
            .contains("zforge onboard baseline --known"));
    }

    #[test]
    fn test_variants_fold_into_their_package() {
        let g = graph();
        assert_eq!(g["ex.com/m/a"].dir, "a");
        assert!(g["ex.com/m/a"].deps.contains("testing"));
        assert!(g["ex.com/m/c"].deps.contains("ex.com/m/b"));
        assert_eq!(g["ex.com/m"].dir, "");
    }

    #[test]
    fn a_change_reaches_its_package_and_the_packages_that_import_it() {
        let g = graph();
        assert_eq!(
            affected(&g, &["a/x.go".into()]),
            ["ex.com/m/a", "ex.com/m/b", "ex.com/m/c"]
        );
        assert_eq!(
            affected(&g, &["b/sub/schema.sql".into()]),
            ["ex.com/m/b", "ex.com/m/c"]
        );
        assert_eq!(affected(&g, &["d/d_test.go".into()]), ["ex.com/m/d"]);
        assert_eq!(affected(&g, &["main.go".into()]), ["ex.com/m"]);
        // Only the module root's package can embed it.
        assert_eq!(affected(&g, &["docs/x.md".into()]), ["ex.com/m"]);
        let mut no_root = g.clone();
        no_root.remove("ex.com/m");
        assert!(affected(&no_root, &["docs/x.md".into()]).is_empty());
    }

    /// A real module: a change to `a` reaches `b`, which imports it, not
    /// `c`; a `go.mod` change reaches everything. Skipped without `go`.
    #[test]
    fn go_list_finds_the_importers_of_a_changed_package() {
        if Command::new("go").arg("version").output().is_err() {
            eprintln!("skipped: no go on PATH");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |p: &str, t: &str| {
            let path = root.join(p);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, t).unwrap();
        };
        write("go.mod", "module ex.com/m\n\ngo 1.21\n");
        write("a/a.go", "package a\n\nfunc A() int { return 1 }\n");
        write(
            "b/b.go",
            "package b\n\nimport \"ex.com/m/a\"\n\nfunc B() int { return a.A() }\n",
        );
        write("c/c.go", "package c\n\nfunc C() int { return 3 }\n");
        let git = |args: &[&str]| {
            assert!(Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap()
                .status
                .success())
        };
        git(&["init", "-q", "."]);
        git(&["add", "-A"]);
        git(&[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "m",
        ]);
        let start = git::head(root).unwrap();

        write("a/a.go", "package a\n\nfunc A() int { return 2 }\n");
        assert_eq!(
            go_affected(root, &start).unwrap(),
            Some(vec!["ex.com/m/a".to_string(), "ex.com/m/b".to_string()])
        );
        write("go.mod", "module ex.com/m\n\ngo 1.22\n");
        assert_eq!(go_affected(root, &start).unwrap(), None);
    }
}
