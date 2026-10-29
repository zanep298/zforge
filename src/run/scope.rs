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
//! is not the run's: it is tolerated like a known failure. A failure the
//! baseline cannot name (a build error, unreadable output) is never
//! tolerated.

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

/// The failures of a test run as [`Failure`]s: for Go read from `raw` —
/// each `--- FAIL:` line belongs to the package whose `FAIL` line follows,
/// and a package failing without one (a build error) is its own failure,
/// named as the runner names it — for other languages `names` unqualified.
pub fn failures(language: &str, raw: &str, names: &[String]) -> BTreeSet<Failure> {
    if !is_go(language) {
        return names.iter().map(|n| (String::new(), n.clone())).collect();
    }
    let mut out = BTreeSet::new();
    let mut pending: Vec<String> = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("--- FAIL: ") {
            pending.push(rest.split_whitespace().next().unwrap_or(rest).to_string());
        } else if let Some(rest) = t.strip_prefix("FAIL\t") {
            let named = rest.split('\t').next().unwrap_or(rest).trim();
            let pkg = named.split(" [").next().unwrap_or(named).to_string();
            if pending.is_empty() {
                out.insert((pkg.clone(), named.to_string()));
            }
            for n in pending.drain(..) {
                out.insert((pkg.clone(), n));
            }
        } else if t.starts_with("ok ") || t.starts_with("ok\t") || t.starts_with("?   \t") {
            pending.clear();
        }
    }
    // Names the output gave no package for still count.
    for n in pending {
        out.insert((String::new(), n));
    }
    out
}

/// The test names of `now` all of whose failures also happened in
/// `before`: what the baseline tolerates.
pub fn tolerated(now: &BTreeSet<Failure>, before: &BTreeSet<Failure>) -> Vec<String> {
    let mut names: BTreeMap<&str, bool> = BTreeMap::new();
    for f in now {
        let ok = before.contains(f);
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
}

/// The command to run on the baseline for `now`: for Go, `./...` of the
/// test command replaced by just the packages failing now — the rest
/// cannot tolerate anything; otherwise `command` as it is.
fn baseline_command(config: &Config, command: &str, now: &BTreeSet<Failure>) -> String {
    let pkgs: BTreeSet<&str> = now.iter().map(|f| f.0.as_str()).collect();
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
    now: &BTreeSet<Failure>,
) -> Result<BTreeSet<Failure>> {
    let command = baseline_command(config, command, now);
    let cache = baseline_dir(project_root).join(format!(
        "{commit}-v2-{}.json",
        &crate::intake::hash::sha256(&command)[..16]
    ));
    if let Some(b) = std::fs::read(&cache)
        .ok()
        .and_then(|b| serde_json::from_slice::<Baseline>(&b).ok())
    {
        return Ok(b.failed.into_iter().collect());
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
    let failed = if result.passed {
        BTreeSet::new()
    } else {
        failures(
            &config.project.language,
            &result.raw_output,
            &result.failed_names,
        )
    };
    let b = Baseline {
        failed: failed.iter().cloned().collect(),
    };
    std::fs::create_dir_all(baseline_dir(project_root))?;
    crate::fs::write_atomic(&cache, &serde_json::to_vec(&b)?)?;
    Ok(failed)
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
        let before = BTreeSet::from([
            pair("example.com/a", "TestNew"),
            pair("example.com/d", "example.com/d [build failed]"),
        ]);
        assert_eq!(tolerated(&f, &before), ["example.com/d [build failed]"]);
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
        let now = BTreeSet::from([
            ("example.com/a".to_string(), "TestX".to_string()),
            ("example.com/c".to_string(), "TestY".to_string()),
        ]);
        assert_eq!(
            baseline_command(&config, "go test -count=1 x y z", &now),
            "go test -count=1 example.com/a example.com/c"
        );
        let unknown = BTreeSet::from([(String::new(), "TestX".to_string())]);
        assert_eq!(baseline_command(&config, "scoped", &unknown), "scoped");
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
