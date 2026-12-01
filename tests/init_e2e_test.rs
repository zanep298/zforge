#![cfg(unix)]
//! `zforge init` end to end, per client and mode (FIX-012 … FIX-017).
//!
//! Before these, nothing exercised `init` as a whole: it installs tools over
//! the network and writes to global client config, so every init bug in the
//! backlog shipped unnoticed. Here the real binary runs with every config
//! location redirected into a temp dir, and with `PATH` holding only stubs
//! for claude / codex / opencode / rtk / codegraph that record their argv.
//! That checks what init *asks each tool to do*.
//!
//! Whether the real clients then *load* that configuration is a separate
//! question; it is covered by `real_clients_load_the_codegraph_registration`
//! (ignored by default, needs the real CLIs installed).

use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const CLIENTS: [&str; 3] = ["claude", "codex", "opencode"];

struct Env {
    root: tempfile::TempDir,
    project: PathBuf,
    stub_dir: PathBuf,
    log: PathBuf,
}

impl Env {
    /// `on_path`: which client stubs to install (rtk and codegraph always).
    fn new(on_path: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let project = r.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        // A Rust project, so language skills are part of the references.
        std::fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        for d in ["home", "zf", "codex", "xdg", "claude"] {
            std::fs::create_dir_all(r.join(d)).unwrap();
        }
        let stub_dir = r.join("bin");
        std::fs::create_dir_all(&stub_dir).unwrap();
        let log = r.join("stub.log");
        let env = Self {
            root,
            project,
            stub_dir,
            log,
        };
        for name in on_path.iter().chain(&["rtk", "codegraph"]) {
            env.install_stub(name);
        }
        env
    }

    fn install_stub(&self, name: &str) {
        let path = self.stub_dir.join(name);
        // Records argv; answers --version; `codegraph init` creates the
        // index dir the way the real tool does.
        let body = format!(
            r#"#!/bin/sh
echo "{name} $*" >> "{log}"
[ "$1" = "--version" ] && {{ echo "{name} stub 0.0.0"; exit 0; }}
[ "{name}" = "codegraph" ] && [ "$1" = "init" ] && mkdir -p .codegraph
exit 0
"#,
            log = self.log.display()
        );
        std::fs::write(&path, body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zforge"));
        cmd.args(args)
            .current_dir(&self.project)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", self.stub_dir.display()))
            .env("HOME", self.dir("home"))
            .env("ZFORGE_HOME", self.dir("zf"))
            .env("CODEX_HOME", self.dir("codex"))
            .env("XDG_CONFIG_HOME", self.dir("xdg"))
            .env("CLAUDE_CONFIG_DIR", self.dir("claude"));
        cmd
    }

    fn zforge(&self, args: &[&str]) -> Output {
        self.command(args)
            .stdin(Stdio::null())
            .output()
            .expect("run zforge")
    }

    /// `zforge args` with `input` on stdin (e.g. init's "Update it?").
    fn zforge_with_input(&self, args: &[&str], input: &str) -> Output {
        use std::io::Write;
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run zforge");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().expect("wait for zforge")
    }

    fn init(&self, extra: &[&str]) -> Output {
        let mut args = vec!["init", "--no-install", "--force"];
        args.extend_from_slice(extra);
        let out = self.zforge(&args);
        assert!(
            out.status.success(),
            "init {extra:?} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.project.join(rel))
            .unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }

    fn config(&self) -> serde_yaml::Value {
        serde_yaml::from_str(&self.read(".zforge/config.yaml")).unwrap()
    }

    /// The project path as tools receive it (`--path`).
    fn root_arg(&self) -> String {
        self.project.canonicalize().unwrap().display().to_string()
    }
}

fn agent_flag(client: &str) -> Vec<&str> {
    vec!["--agent", client]
}

// ─── FIX-013: every skill reference resolves ────────────────────────────────

/// Skill files named in backticks in a generated instruction file.
fn skill_refs(text: &str) -> Vec<String> {
    Regex::new(r"`([^`\s]*skills/[^`\s]+\.md)`")
        .unwrap()
        .captures_iter(text)
        .map(|c| c[1].to_string())
        .collect()
}

fn assert_all_skill_refs_resolve(env: &Env, file: &str) {
    let text = env.read(file);
    let refs = skill_refs(&text);
    assert!(
        refs.len() >= 15,
        "{file}: expected skill table, found {refs:?}"
    );
    let missing: Vec<&String> = refs
        .iter()
        .filter(|r| {
            let p = Path::new(r.as_str());
            let resolved = if p.is_absolute() {
                p.to_path_buf()
            } else {
                env.project.join(p)
            };
            !resolved.is_file()
        })
        .collect();
    assert!(
        missing.is_empty(),
        "{file}: {} of {} skill references do not exist: {missing:?}",
        missing.len(),
        refs.len()
    );
}

// The backlog repro: shared mode left 20/20 references dangling.
// (CLAUDE.md now names native skills instead — see the IMP-004 tests.)
#[test]
fn shared_mode_skill_references_all_resolve() {
    let env = Env::new(&CLIENTS);
    env.init(&["--agent", "all"]);
    assert_all_skill_refs_resolve(&env, "AGENTS.md");
    // Shared mode points at the store actually in use ($ZFORGE_HOME).
    assert!(env
        .read("AGENTS.md")
        .contains(&env.dir("zf").display().to_string()));
}

#[test]
fn local_mode_skill_references_all_resolve() {
    let env = Env::new(&CLIENTS);
    env.init(&["--agent", "all", "--local"]);
    assert_all_skill_refs_resolve(&env, "AGENTS.md");
}

// ─── IMP-004: native Claude skills ───────────────────────────────────────────

fn native_skill_names(env: &Env) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(env.project.join(".claude/skills"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn frontmatter(text: &str) -> serde_yaml::Value {
    let fm = text
        .strip_prefix("---\n")
        .and_then(|r| r.split("\n---\n").next())
        .unwrap();
    serde_yaml::from_str(fm).unwrap()
}

#[test]
fn claude_init_installs_native_skills_in_both_modes() {
    for local in [false, true] {
        let env = Env::new(&CLIENTS);
        let mut args = vec!["--agent", "claude"];
        if local {
            args.push("--local");
        }
        env.init(&args);
        let names = native_skill_names(&env);
        assert!(
            names.contains(&"zforge-review-patch".to_string()),
            "{names:?}"
        );
        assert!(
            names.contains(&"zforge-rust-patterns".to_string()),
            "language skills: {names:?}"
        );
        assert!(
            !names.iter().any(|n| n.contains("python")),
            "only this project's language"
        );
        for n in &names {
            let fm = frontmatter(&env.read(&format!(".claude/skills/{n}/SKILL.md")));
            assert_eq!(fm["name"].as_str(), Some(n.as_str()));
            assert!(!fm["description"].as_str().unwrap_or("").is_empty(), "{n}");
            assert_eq!(fm["metadata"]["generated-by"].as_str(), Some("zforge"));
        }
        // CLAUDE.md names every one of them.
        let claude_md = env.read("CLAUDE.md");
        for n in &names {
            assert!(
                claude_md.contains(&format!("`{n}`")),
                "CLAUDE.md misses {n}"
            );
        }
    }
}

/// The phase checklists are preloaded into the phase agents.
#[test]
fn phase_agents_preload_their_skills() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("claude"));
    let code = frontmatter(&env.read(".claude/agents/code-agent.md"));
    let skills: Vec<&str> = code["skills"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        skills,
        vec![
            "zforge-write-tests-first",
            "zforge-implement-minimal-patch",
            "zforge-design-for-reuse",
            "zforge-rust-patterns",
            "zforge-rust-testing"
        ]
    );
    for s in skills {
        assert!(env
            .project
            .join(format!(".claude/skills/{s}/SKILL.md"))
            .is_file());
    }
    let review = frontmatter(&env.read(".claude/agents/review-agent.md"));
    assert_eq!(review["skills"][0].as_str(), Some("zforge-review-patch"));
}

/// Stale zforge skills go; the user's own skills stay — including one whose
/// name happens to start with `zforge-`: only a skill zforge generated
/// (`metadata.generated-by: zforge`) is ever removed.
#[test]
fn refresh_removes_stale_zforge_skills_only() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("claude"));
    let skills = env.project.join(".claude/skills");
    std::fs::create_dir_all(skills.join("zforge-retired")).unwrap();
    std::fs::write(
        skills.join("zforge-retired/SKILL.md"),
        "---\nname: zforge-retired\ndescription: old\nmetadata:\n  generated-by: zforge\n---\n\nold\n",
    )
    .unwrap();
    std::fs::create_dir_all(skills.join("my-own")).unwrap();
    std::fs::write(skills.join("my-own/SKILL.md"), "mine").unwrap();
    std::fs::create_dir_all(skills.join("zforge-my-notes")).unwrap();
    std::fs::write(
        skills.join("zforge-my-notes/SKILL.md"),
        "---\nname: zforge-my-notes\ndescription: my notes on zforge\n---\n\nmine\n",
    )
    .unwrap();

    env.init(&agent_flag("claude"));

    assert!(!skills.join("zforge-retired").exists());
    assert_eq!(
        std::fs::read_to_string(skills.join("my-own/SKILL.md")).unwrap(),
        "mine"
    );
    assert!(
        skills.join("zforge-my-notes/SKILL.md").exists(),
        "a user skill named zforge-* must not be deleted"
    );
}

/// Codex / OpenCode setups do not get Claude skills.
#[test]
fn native_skills_are_claude_only() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("codex"));
    assert!(!env.project.join(".claude/skills").exists());
}

#[test]
fn shared_config_paths_point_at_the_store_in_use() {
    let env = Env::new(&["codex"]);
    env.init(&agent_flag("codex"));
    let cfg = env.config();
    let skills = cfg["paths"]["skills"].as_str().unwrap();
    assert_eq!(
        Path::new(skills),
        env.dir("zf").join("skills"),
        "config must name $ZFORGE_HOME, not a hardcoded ~/.zforge"
    );
}

// ─── FIX-015: default runner ─────────────────────────────────────────────────

fn runner(env: &Env) -> String {
    env.config()["runner"]["default"]
        .as_str()
        .unwrap()
        .to_string()
}

fn registered_agents(env: &Env) -> Vec<String> {
    let reg: serde_yaml::Value = serde_yaml::from_str(
        &std::fs::read_to_string(env.dir("zf").join("registry.yaml")).unwrap(),
    )
    .unwrap();
    let mut names: Vec<String> = reg["agents"]
        .as_mapping()
        .unwrap()
        .keys()
        .map(|k| k.as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn single_client_init_makes_it_the_default_runner_and_the_only_registered_agent() {
    for client in CLIENTS {
        let env = Env::new(&CLIENTS);
        env.init(&agent_flag(client));
        assert_eq!(runner(&env), client, "init --agent {client}");
        assert_eq!(
            registered_agents(&env),
            vec![client.to_string()],
            "init --agent {client} must not seed other agents (claude was always added)"
        );
    }
}

#[test]
fn all_picks_the_first_installed_client_in_order() {
    let env = Env::new(&CLIENTS);
    env.init(&["--agent", "all"]);
    assert_eq!(runner(&env), "claude");

    let env = Env::new(&["codex", "opencode"]);
    env.init(&["--agent", "all"]);
    assert_eq!(runner(&env), "codex", "claude is not installed");

    let env = Env::new(&["opencode"]);
    env.init(&["--agent", "all"]);
    assert_eq!(runner(&env), "opencode");
}

#[test]
fn default_runner_flag_overrides_and_is_validated() {
    let env = Env::new(&CLIENTS);
    env.init(&["--agent", "all", "--default-runner", "opencode"]);
    assert_eq!(runner(&env), "opencode");

    let out = env.zforge(&[
        "init",
        "--no-install",
        "--force",
        "--agent",
        "codex",
        "--default-runner",
        "claude",
    ]);
    assert!(!out.status.success(), "claude was not set up");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--agent claude"));
}

// ─── FIX-016: rtk for the right client ───────────────────────────────────────

fn rtk_calls(env: &Env) -> Vec<String> {
    env.log_lines()
        .into_iter()
        .filter(|l| l.starts_with("rtk init"))
        .collect()
}

#[test]
fn rtk_is_set_up_for_each_scaffolded_client() {
    let cases: [(&str, &[&str]); 4] = [
        ("claude", &["rtk init -g"]),
        ("codex", &["rtk init -g --codex"]),
        ("opencode", &["rtk init -g --opencode"]),
        ("all", &["rtk init -g --opencode", "rtk init -g --codex"]),
    ];
    for (agent, expected) in cases {
        let env = Env::new(&CLIENTS);
        env.init(&["--agent", agent]);
        assert_eq!(rtk_calls(&env), expected.to_vec(), "--agent {agent}");
    }
}

// ─── FIX-012: CodeGraph registered natively per client ──────────────────────

fn claude_codegraph_add(env: &Env) -> Vec<String> {
    env.log_lines()
        .into_iter()
        .filter(|l| l.starts_with("claude mcp add"))
        .collect()
}

#[test]
fn codegraph_is_registered_for_every_client_in_both_modes() {
    for local in [false, true] {
        let env = Env::new(&CLIENTS);
        let mut args = vec!["--agent", "all"];
        if local {
            args.push("--local");
        }
        // Init twice: the second run must replace, not duplicate.
        env.init(&args);
        env.init(&args);
        let root = env.root_arg();

        // Claude: project-scoped via the CLI, pinned to this project.
        let adds = claude_codegraph_add(&env);
        assert_eq!(adds.len(), 2, "one add per init: {adds:?}");
        assert!(
            adds.iter().all(|a| a
                == &format!(
                    "claude mcp add --scope local codegraph -- codegraph serve --mcp --path {root}"
                )),
            "{adds:?}"
        );

        // Codex: project config, exactly one server block.
        let codex = env.read(".codex/config.toml");
        assert_eq!(
            codex.matches("[mcp_servers.codegraph]").count(),
            1,
            "{codex}"
        );
        assert!(
            codex.contains(&format!("\"--path\", \"{root}\"")),
            "{codex}"
        );

        // OpenCode: project config.
        let oc: Value = serde_json::from_str(&env.read("opencode.json")).unwrap();
        assert_eq!(
            oc["mcp"]["codegraph"]["command"],
            serde_json::json!(["codegraph", "serve", "--mcp", "--path", root])
        );

        // Claude's .mcp.json is no longer used for it.
        assert!(!env.project.join(".mcp.json").exists());
    }
}

#[test]
fn codegraph_is_only_registered_for_scaffolded_clients() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("opencode"));
    assert!(env.project.join("opencode.json").exists());
    assert!(!env.project.join(".codex/config.toml").exists());
    assert!(claude_codegraph_add(&env).is_empty());
}

#[test]
fn existing_project_client_config_is_merged_not_replaced() {
    let env = Env::new(&CLIENTS);
    std::fs::write(
        env.project.join("opencode.json"),
        r#"{"theme":"dark","mcp":{"mine":{"type":"local","command":["x"]}}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(env.project.join(".codex")).unwrap();
    std::fs::write(
        env.project.join(".codex/config.toml"),
        "model = \"o3\"\n\n[mcp_servers.mine]\ncommand = \"x\"\n",
    )
    .unwrap();

    env.init(&["--agent", "all"]);

    let oc: Value = serde_json::from_str(&env.read("opencode.json")).unwrap();
    assert_eq!(oc["theme"], "dark");
    assert_eq!(oc["mcp"]["mine"]["command"][0], "x");
    assert!(oc["mcp"]["codegraph"].is_object());
    let codex = env.read(".codex/config.toml");
    assert!(codex.contains("model = \"o3\""));
    assert!(codex.contains("[mcp_servers.mine]"));
    assert!(codex.contains("[mcp_servers.codegraph]"));
}

#[test]
fn missing_codegraph_is_reported_not_registered() {
    let env = Env::new(&CLIENTS);
    std::fs::remove_file(env.stub_dir.join("codegraph")).unwrap();
    let out = env.init(&["--agent", "all"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("codegraph not installed"));
    assert!(!env.project.join("opencode.json").exists());
    assert!(!env.project.join(".codex/config.toml").exists());
    assert!(claude_codegraph_add(&env).is_empty());
}

// ─── FIX-017: refresh keeps user configuration ──────────────────────────────

#[test]
fn refresh_keeps_custom_models_and_renders_them() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("claude"));

    let models = env.project.join(".zforge/models.yaml");
    std::fs::write(&models, "claude:\n  review: my-custom-model\n").unwrap();

    env.init(&agent_flag("claude")); // --force refresh

    assert_eq!(
        std::fs::read_to_string(&models).unwrap(),
        "claude:\n  review: my-custom-model\n",
        "models.yaml must survive init --force"
    );
    assert!(
        env.read(".claude/agents/review-agent.md")
            .contains("my-custom-model"),
        "the refreshed agent definition must use the custom model"
    );
}

/// `.claude/settings.json` is shared with the user: a refresh adds
/// zforge's permissions to it instead of replacing it.
#[test]
fn refresh_keeps_user_claude_settings() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("claude"));

    let settings = env.project.join(".claude/settings.json");
    std::fs::write(
        &settings,
        r#"{
  "permissions": {
    "allow": ["Bash(make *)", "mcp__codegraph__query"],
    "deny": ["Bash(rm -rf *)"]
  },
  "hooks": {"Stop": [{"command": "make lint"}]}
}
"#,
    )
    .unwrap();

    env.init(&agent_flag("claude")); // --force refresh

    let out: serde_json::Value = serde_json::from_str(&env.read(".claude/settings.json")).unwrap();
    let allow = out["permissions"]["allow"].as_array().unwrap();
    assert_eq!(allow[0], "Bash(make *)", "user permission kept");
    assert!(allow.contains(&serde_json::json!("mcp__codegraph__codegraph_search")));
    assert!(!allow.contains(&serde_json::json!("mcp__codegraph__query")));
    assert_eq!(out["permissions"]["deny"][0], "Bash(rm -rf *)");
    assert_eq!(out["hooks"]["Stop"][0]["command"], "make lint");
}

#[test]
fn refresh_keeps_user_config_and_updates_runner() {
    let env = Env::new(&CLIENTS);
    env.init(&agent_flag("claude"));
    let cfg = env
        .read(".zforge/config.yaml")
        .replace("name: \"\"", "name: \"kept\"");
    std::fs::write(env.project.join(".zforge/config.yaml"), cfg).unwrap();

    env.init(&["--agent", "all", "--default-runner", "codex"]);
    let cfg = env.config();
    assert_eq!(cfg["project"]["name"], "kept");
    assert_eq!(cfg["runner"]["default"], "codex");
}

// ─── Real clients (opt-in) ──────────────────────────────────────────────────

/// Initializes with the *real* tools, then asks each real client whether it
/// sees the CodeGraph server. Needs claude, opencode and codegraph on PATH;
/// run with `cargo test --test init_e2e_test -- --ignored`. Codex is not
/// listed here: it only loads project config for trusted projects, which is
/// a user decision.
#[test]
#[ignore = "needs the real claude/opencode/codegraph CLIs"]
fn real_clients_load_the_codegraph_registration() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.js"), "function hello() { return 1 }\n").unwrap();
    let path = std::env::var("PATH").unwrap();
    std::fs::create_dir_all(root.path().join("home")).unwrap();
    let run = |bin: &str, args: &[&str]| -> String {
        let out = Command::new(bin)
            .args(args)
            .current_dir(&project)
            .env("PATH", &path)
            // Temp HOME: init also runs `rtk init -g`, which must not touch
            // the developer's real ~/.claude, ~/.codex or opencode config.
            .env("HOME", root.path().join("home"))
            .env("ZFORGE_HOME", root.path().join("zf"))
            .env("CODEX_HOME", root.path().join("codex"))
            .env("XDG_CONFIG_HOME", root.path().join("xdg"))
            .env("CLAUDE_CONFIG_DIR", root.path().join("claude"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };
    run(
        env!("CARGO_BIN_EXE_zforge"),
        &[
            "init",
            "--agent",
            "all",
            "--no-install",
            "--force",
            "--no-register",
        ],
    );
    let claude = run("claude", &["mcp", "list"]);
    assert!(
        claude.contains("codegraph") && claude.contains("Connected"),
        "{claude}"
    );
    let opencode = run("opencode", &["mcp", "list"]);
    assert!(
        opencode.contains("codegraph") && opencode.contains("connected"),
        "{opencode}"
    );
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

#[test]
fn git_exclude_keeps_everything_init_writes_out_of_git() {
    let env = Env::new(&CLIENTS);
    git(&env.project, &["init", "-q", "-b", "main"]);
    git(&env.project, &["add", "-A"]);
    git(&env.project, &["commit", "-qm", "base"]);
    // The user's own agent beside zforge's stays visible to git.
    std::fs::create_dir_all(env.project.join(".claude/agents")).unwrap();
    std::fs::write(env.project.join(".claude/agents/mine.md"), "mine").unwrap();

    let out = env.init(&["--agent", "all", "--git-exclude"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("excluded from git"));

    assert_eq!(
        git(
            &env.project,
            &["status", "--porcelain", "--untracked-files=all"]
        ),
        "?? .claude/agents/mine.md\n"
    );
    let exclude = env.read(".git/info/exclude");
    for line in [
        "/.zforge/",
        "/CLAUDE.md",
        "/AGENTS.md",
        "/.claude/skills/zforge-*/",
    ] {
        assert!(exclude.lines().any(|l| l == line), "{line} in:\n{exclude}");
    }

    // A later init without the flag refreshes the block, never drops it.
    std::fs::remove_file(env.project.join("AGENTS.md")).unwrap();
    env.init(&["--agent", "claude"]);
    let refreshed = env.read(".git/info/exclude");
    assert_eq!(
        refreshed.matches("zforge init --git-exclude <<<").count(),
        1
    );
    assert!(refreshed.lines().any(|l| l == "/.zforge/"));
}

/// After an upgrade, a plain `zforge init` (no `--force`) brings the global
/// store and the files it renders into the project to this version: what
/// an earlier zforge wrote and nobody changed is updated, an edit is kept
/// and reported (`crate::shipped`).
#[test]
fn plain_init_refreshes_what_an_older_zforge_wrote_and_keeps_edits() {
    fn sha(text: &str) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    /// Make `rel` under `root` look written by an older zforge: content
    /// `old`, recorded in the manifest at `manifest`.
    fn age(root: &Path, manifest: &Path, rel: &str, old: &str) {
        std::fs::write(root.join(rel), old).unwrap();
        let mut m: Value =
            serde_json::from_str(&std::fs::read_to_string(manifest).unwrap()).unwrap();
        m["version"] = "0.0.1".into();
        m["files"][rel] = sha(old).into();
        std::fs::write(manifest, serde_json::to_string(&m).unwrap()).unwrap();
    }

    let env = Env::new(&CLIENTS);
    env.init(&["--agent", "claude"]);
    let store = env.dir("zf");
    let store_manifest = store.join(".shipped.json");
    let project_manifest = env.project.join(".zforge/.shipped.json");
    assert!(store_manifest.exists() && project_manifest.exists());
    let fresh_intake = std::fs::read_to_string(store.join("skills/intake.md")).unwrap();
    let fresh_skill = env.read(".claude/skills/zforge-review-patch/SKILL.md");
    let fresh_agent = env.read(".claude/agents/code-agent.md");

    age(&store, &store_manifest, "skills/intake.md", "OLD INTAKE");
    age(
        &env.project,
        &project_manifest,
        ".claude/skills/zforge-review-patch/SKILL.md",
        "---\nname: zforge-review-patch\n---\nOLD",
    );
    age(
        &env.project,
        &project_manifest,
        ".claude/agents/code-agent.md",
        "OLD AGENT",
    );
    std::fs::write(
        env.project.join(".claude/agents/review-agent.md"),
        "MY REVIEWER",
    )
    .unwrap();

    let out = env.zforge_with_input(&["init", "--no-install", "--agent", "claude"], "y\n");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");

    assert_eq!(
        std::fs::read_to_string(store.join("skills/intake.md")).unwrap(),
        fresh_intake
    );
    assert!(stderr.contains("1 updated"), "{stderr}");
    assert_eq!(
        env.read(".claude/skills/zforge-review-patch/SKILL.md"),
        fresh_skill
    );
    assert_eq!(env.read(".claude/agents/code-agent.md"), fresh_agent);
    assert_eq!(env.read(".claude/agents/review-agent.md"), "MY REVIEWER");
    assert!(
        stdout.contains("kept .claude/agents/review-agent.md"),
        "{stdout}"
    );
    let m: Value =
        serde_json::from_str(&std::fs::read_to_string(&store_manifest).unwrap()).unwrap();
    assert_eq!(m["version"].as_str(), Some(env!("CARGO_PKG_VERSION")));
}

/// `--agent <name> --fork opencode`: a client forked from OpenCode under
/// another name gets OpenCode's files at paths carrying its own name, the
/// project's runner is left alone, and the name is remembered.
#[test]
fn a_fork_of_opencode_is_set_up_at_its_own_paths() {
    let env = Env::new(&["claude"]);
    env.init(&["--agent", "claude"]);
    env.init(&["--agent", "mycode", "--fork", "opencode"]);

    assert_eq!(runner(&env), "claude", "a fork runs no task");
    assert!(env.project.join("AGENTS.md").exists());
    assert!(env
        .read(".mycode/agents/code-agent.md")
        .contains("code-agent"));
    assert!(
        !env.read(".mycode/agents/review-agent.md")
            .contains("disallowedTools"),
        "a Claude-only key"
    );
    assert!(!env.project.join(".opencode").exists());
    assert!(!env.project.join("opencode.json").exists());

    // No MCP server: a fork may leave MCP to its administrator. AGENTS.md
    // names the shell commands instead.
    let global = env.dir("xdg").join("mycode/mycode.json");
    assert!(!global.exists());
    assert!(!env.project.join("mycode.json").exists());
    assert!(!env.dir("xdg").join("opencode").exists());
    let agents_md = env.read("AGENTS.md");
    assert!(!agents_md.contains("## MCP Tools"), "{agents_md}");
    assert!(agents_md.contains("## zforge Commands"), "{agents_md}");
    assert!(agents_md.contains("`zforge intake review <ID> --all"));
    assert!(agents_md.contains("## Permissions"), "the rest is kept");
    assert!(agents_md.contains("**Workflow manager:** zforge"));

    // Remembered: the name alone is enough afterwards — and registering
    // the MCP server is the user's own step.
    let registry = std::fs::read_to_string(env.dir("zf").join("registry.yaml")).unwrap();
    assert!(registry.contains("mycode: opencode"), "{registry}");
    env.init(&["--agent", "mycode"]);
    assert_eq!(runner(&env), "claude");
    assert!(!global.exists());
    let out = env.zforge(&["mcp", "register", "--agent", "mycode"]);
    assert!(out.status.success());
    let cfg: Value = serde_json::from_str(&std::fs::read_to_string(&global).unwrap()).unwrap();
    assert_eq!(
        cfg["mcp"]["zforge"]["command"],
        serde_json::json!(["zforge", "mcp"])
    );
    assert!(cfg.get("$schema").is_none(), "not OpenCode's schema");

    // A user's own keys in the fork's config survive a re-registration.
    std::fs::write(
        &global,
        r#"{"theme":"dark","mcp":{"other":{"type":"local"}}}"#,
    )
    .unwrap();
    let out = env.zforge(&["mcp", "register", "--agent", "mycode"]);
    assert!(out.status.success());
    let cfg: Value = serde_json::from_str(&std::fs::read_to_string(&global).unwrap()).unwrap();
    assert_eq!(cfg["theme"], "dark");
    assert_eq!(cfg["mcp"]["other"]["type"], "local");
    assert_eq!(cfg["mcp"]["zforge"]["enabled"], true);
}

#[test]
fn a_fork_needs_a_known_base_and_a_new_name() {
    let env = Env::new(&["claude"]);
    let fails = |args: &[&str], say: &str| {
        let mut all = vec!["init", "--no-install", "--force"];
        all.extend_from_slice(args);
        let out = env.zforge(&all);
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success(), "{args:?}");
        assert!(err.contains(say), "{args:?}: {err}");
    };
    fails(&["--agent", "mycode"], "--fork opencode");
    fails(&["--agent", "mycode", "--fork", "codex"], "opencode only");
    fails(
        &["--agent", "claude", "--fork", "opencode"],
        "already knows",
    );
    fails(
        &[
            "--agent",
            "mycode",
            "--fork",
            "opencode",
            "--default-runner",
            "mycode",
        ],
        "does not go with --fork",
    );
    assert!(!env.project.join(".zforge").exists(), "nothing was written");

    // A first init with a fork alone: runs are Claude's.
    env.init(&["--agent", "mycode", "--fork", "opencode"]);
    assert_eq!(runner(&env), "claude");
}
