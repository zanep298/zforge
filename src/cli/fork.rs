//! A client forked from one zforge knows, under another name
//! (`zforge init --agent mycode --fork opencode`).
//!
//! Such a client reads the same files in the same formats as the client it
//! was forked from, at paths that carry its own name: `.mycode/agents/`,
//! `~/.config/mycode/mycode.json`. Which base a name stands for is
//! recorded in the registry (`forks`), so later commands — `init --force`,
//! `mcp register`, a re-render after `models set` — need only the name.
//!
//! Only setup is covered, for intake work: `init` writes `AGENTS.md` and
//! the phase agents. It registers no MCP server — a fork may reserve MCP
//! for its administrator, and then ignores and warns about an `mcp`
//! section in the user's config — so `AGENTS.md` names the shell commands,
//! and `zforge mcp register --agent <name>` is the user's own step. Runs
//! still call `claude`.

use crate::registry::{io, lock};
use anyhow::{bail, Result};
use std::path::PathBuf;

/// Clients a fork may be based on.
pub const BASES: [&str; 1] = ["opencode"];
/// Names that are clients (or `all`) already.
const TAKEN: [&str; 5] = ["all", "claude", "claude-code", "codex", "opencode"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fork {
    /// The fork's own name, as its paths carry it (`mycode`).
    pub name: String,
    /// The client it reads like (`opencode`).
    pub base: String,
}

impl Fork {
    /// A fork named `name` of `base`, both checked.
    pub fn new(name: &str, base: &str) -> Result<Self> {
        let name = name.to_ascii_lowercase();
        let base = base.to_ascii_lowercase();
        if !BASES.contains(&base.as_str()) {
            bail!(
                "--fork {base}: zforge can set up a fork of {} only",
                BASES.join(", ")
            );
        }
        if TAKEN.contains(&name.as_str()) {
            bail!("`{name}` is a client zforge already knows; --fork goes with another name");
        }
        let ok = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !ok {
            bail!("`{name}` is not a client name: use letters, digits, `-` and `_`");
        }
        Ok(Self { name, base })
    }

    /// The project directory the client reads (`.mycode`).
    pub fn project_dir(&self) -> String {
        format!(".{}", self.name)
    }

    /// Where the phase agents go, relative to the project.
    pub fn agents_dir(&self) -> String {
        format!("{}/agents", self.project_dir())
    }

    /// The user's config file: `$XDG_CONFIG_HOME/<name>/<name>.json`, else
    /// under `~/.config`.
    pub fn global_config(&self) -> Option<PathBuf> {
        let dir = match std::env::var("XDG_CONFIG_HOME") {
            Ok(xdg) if !xdg.is_empty() => PathBuf::from(xdg),
            _ => dirs::home_dir()?.join(".config"),
        };
        Some(dir.join(&self.name).join(format!("{}.json", self.name)))
    }
}

/// The fork `agent` names: `base` given (`--fork`) makes it one; without
/// it, a name the registry remembers. `None` for a client zforge knows by
/// itself, and for a name nobody knows — the caller reports that one.
pub fn resolve(agent: &str, base: Option<&str>) -> Result<Option<Fork>> {
    if let Some(base) = base {
        return Fork::new(agent, base).map(Some);
    }
    let name = agent.to_ascii_lowercase();
    if TAKEN.contains(&name.as_str()) {
        return Ok(None);
    }
    Ok(known().into_iter().find(|f| f.name == name))
}

/// Every fork the registry remembers. An unreadable registry knows none.
pub fn known() -> Vec<Fork> {
    io::load()
        .map(|r| {
            r.forks
                .into_iter()
                .filter_map(|(name, base)| Fork::new(&name, &base).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Record `fork` in the registry; `true` when it was not there as is.
pub fn remember(fork: &Fork) -> Result<bool> {
    lock::with_lock(|| {
        let mut registry = io::load()?;
        if registry.forks.get(&fork.name) == Some(&fork.base) {
            return Ok(false);
        }
        registry.forks.insert(fork.name.clone(), fork.base.clone());
        io::save_atomic(&registry)?;
        Ok(true)
    })
}

/// What to say when `agent` is neither a client nor a remembered fork.
pub fn unknown(agent: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "unknown agent `{agent}` — expected one of: all, claude, codex, opencode; for a client \
         forked from opencode under another name, add `--fork opencode`"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_carries_its_name_in_every_path() {
        let f = Fork::new("MyCode", "opencode").unwrap();
        assert_eq!(f.name, "mycode");
        assert_eq!(f.agents_dir(), ".mycode/agents");
        let global = f.global_config().unwrap();
        assert!(global.ends_with("mycode/mycode.json"), "{global:?}");
    }

    #[test]
    fn only_a_new_name_of_a_known_base_is_a_fork() {
        assert!(Fork::new("mycode", "codex").is_err());
        assert!(Fork::new("opencode", "opencode").is_err());
        assert!(Fork::new("claude", "opencode").is_err());
        assert!(Fork::new("../x", "opencode").is_err());
        assert!(Fork::new("", "opencode").is_err());
        assert!(resolve("claude", None).unwrap().is_none());
        assert!(resolve("claude", Some("opencode")).is_err());
        assert_eq!(
            resolve("mycode", Some("opencode")).unwrap(),
            Some(Fork::new("mycode", "opencode").unwrap())
        );
    }
}
