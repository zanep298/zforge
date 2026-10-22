//! Git as runs use it.
//!
//! Every call strips the caller's repository-binding variables (as the
//! evidence fingerprint does), so a git hook's `GIT_DIR` cannot point a run
//! at another repository. Commits zforge makes on a run's branch — the
//! output it seals, the work it saves before removing a worktree — carry a
//! fixed identity and otherwise follow the repository's own configuration,
//! hooks included. A hook that rejects such a commit fails the step; one
//! that rewrites files is caught by whoever checks the result (`output`
//! compares the sealed tree with the tested candidate).

use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(dir);
    for var in crate::evidence::candidate::REPO_LOCAL_GIT_ENV {
        cmd.env_remove(var);
    }
    cmd
}

/// Run `git args` in `dir`.
pub fn run(dir: &Path, args: &[&str]) -> Result<Output> {
    command(dir, args).output().context("git is not available")
}

/// File contents at revisions, as `git show <rev>:<path>` gives them, read
/// through one long-lived `git cat-file --batch` and each `<rev>:<path>`
/// read once. Checking every knowledge citation spawned two `git show`s
/// per cite — thousands of processes, a minute or more, on a well-cited
/// project. Anything the batch cannot answer plainly (a path with a
/// newline, a non-blob, an ambiguous name, a batch that died) falls back
/// to `git show`, so the answers are the same either way.
pub struct Blobs {
    dir: PathBuf,
    batch: Option<Batch>,
    broken: bool,
    cache: HashMap<String, Option<String>>,
}

struct Batch {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        // Closing stdin ends `cat-file --batch`; then reap it.
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Blobs {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            batch: None,
            broken: false,
            cache: HashMap::new(),
        }
    }

    /// `git show <rev>:<path>`'s output, or `None` when the path does not
    /// exist at that revision.
    pub fn show(&mut self, rev: &str, path: &str) -> Option<String> {
        let spec = format!("{rev}:{path}");
        if let Some(hit) = self.cache.get(&spec) {
            return hit.clone();
        }
        let text = match self.batch_read(&spec) {
            Some(answer) => answer,
            None => self.show_one(&spec),
        };
        self.cache.insert(spec, text.clone());
        text
    }

    fn show_one(&self, spec: &str) -> Option<String> {
        let out = run(&self.dir, &["show", spec]).ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// `Some(answer)` when the batch answered it, `None` to fall back.
    fn batch_read(&mut self, spec: &str) -> Option<Option<String>> {
        if self.broken || spec.contains('\n') {
            return None;
        }
        let answer = self.batch_query(spec);
        if answer.is_none() {
            // Out of step or gone: stop using it.
            self.broken = true;
            self.batch = None;
        }
        answer?
    }

    /// `None` when the batch failed; `Some(None)` to fall back for this
    /// spec alone; `Some(Some(answer))` when it answered.
    fn batch_query(&mut self, spec: &str) -> Option<Option<Option<String>>> {
        if self.batch.is_none() {
            let mut child = command(&self.dir, &["cat-file", "--batch"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdin = child.stdin.take()?;
            let stdout = BufReader::new(child.stdout.take()?);
            self.batch = Some(Batch {
                child,
                stdin: Some(stdin),
                stdout,
            });
        }
        let b = self.batch.as_mut()?;
        let stdin = b.stdin.as_mut()?;
        writeln!(stdin, "{spec}").ok()?;
        stdin.flush().ok()?;

        let mut header = String::new();
        if b.stdout.read_line(&mut header).ok()? == 0 {
            return None;
        }
        let header = header.trim_end_matches('\n');
        if header.ends_with(" missing") {
            return Some(Some(None));
        }
        // `<sha> <type> <size>`; anything else (e.g. `<spec> ambiguous`)
        // has no body to read.
        let mut parts = header.rsplitn(3, ' ');
        let (Some(size), Some(kind)) = (parts.next(), parts.next()) else {
            return Some(None);
        };
        let Ok(size) = size.parse::<usize>() else {
            return Some(None);
        };
        let mut body = vec![0; size + 1];
        b.stdout.read_exact(&mut body).ok()?;
        body.pop();
        if kind != "blob" {
            return Some(None);
        }
        Some(Some(Some(String::from_utf8_lossy(&body).into_owned())))
    }
}

/// Run `git args` in `dir`; its trimmed stdout, or an error with stderr.
pub fn ok(dir: &Path, args: &[&str]) -> Result<String> {
    let out = run(dir, args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        // A rejecting hook may report on either stream.
        let why = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        bail!("`git {}` failed: {why}", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether `commit` is in local branch `branch` now (`git merge-base
/// --is-ancestor`). A squash or rebase merge copies the content, not the
/// commit, so it does not count; neither does anything git cannot answer.
pub fn in_branch(dir: &Path, commit: &str, branch: &str) -> bool {
    run(
        dir,
        &[
            "merge-base",
            "--is-ancestor",
            commit,
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok_and(|o| o.status.success())
}

pub fn head(dir: &Path) -> Result<String> {
    ok(dir, &["rev-parse", "HEAD"])
}

/// No staged, unstaged or untracked (non-ignored) changes.
pub fn is_clean(dir: &Path) -> Result<bool> {
    Ok(ok(dir, &["status", "--porcelain"])?.is_empty())
}

/// Commit everything uncommitted in `dir` as zforge. The new commit, or
/// `None` when there was nothing to commit.
pub fn commit_all(dir: &Path, message: &str) -> Result<Option<String>> {
    if is_clean(dir)? {
        return Ok(None);
    }
    ok(dir, &["add", "-A"])?;
    ok(
        dir,
        &[
            "-c",
            "user.name=zforge",
            "-c",
            "user.email=zforge@localhost",
            "commit",
            "--quiet",
            "-m",
            message,
        ],
    )?;
    head(dir).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = run(dir, args).unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn blobs_answer_as_git_show_does() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        git(dir, &["init", "-q"]);
        git(dir, &["config", "user.email", "t@t"]);
        git(dir, &["config", "user.name", "t"]);
        std::fs::create_dir(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("empty"), "").unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "c"]);
        let first = ok(dir, &["rev-parse", "HEAD"]).unwrap();
        std::fs::write(dir.join("src/a.txt"), "three\n").unwrap();
        git(dir, &["commit", "-q", "-am", "c2"]);

        let mut b = Blobs::new(dir);
        assert_eq!(b.show(&first, "src/a.txt").as_deref(), Some("one\ntwo\n"));
        assert_eq!(b.show("HEAD", "src/a.txt").as_deref(), Some("three\n"));
        assert_eq!(b.show("HEAD", "empty").as_deref(), Some(""));
        assert_eq!(b.show("HEAD", "missing.txt"), None);
        assert_eq!(b.show("no-such-rev", "src/a.txt"), None);
        // A tree is not a blob: answered by `git show`, like before.
        let tree = b.show("HEAD", "src").unwrap();
        assert!(tree.contains("a.txt"), "{tree}");
        // Still in step after the fallbacks, and cached answers repeat.
        assert_eq!(b.show(&first, "src/a.txt").as_deref(), Some("one\ntwo\n"));
        assert_eq!(b.show("HEAD", "src/a.txt").as_deref(), Some("three\n"));
        assert!(!b.broken);
    }
}
