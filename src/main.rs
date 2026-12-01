use anyhow::Result;
use clap::{Parser, Subcommand};
use std::process::ExitCode;
use zforge::cli::outcome::OperationOutcome;
use zforge::{cli, mcp};

const LONG_ABOUT: &str = "\
Reviewed intake to verified code: humans accept the contract, agents build and verify it
in git worktrees.

Flow:
  zforge init                        scaffold .zforge/ and the Claude Code setup
  zforge onboard                     probe the project; review its knowledge files
  zforge intake new <ID>             outcome, behavior, solution, breakdown, tasks
  zforge intake review <ID> --all    send the files for review
  zforge intake accept|revise ...    only the user decides: at a terminal, or by typing
                                     /accept or /revise in Claude Code
  zforge readiness <ID>              check the accepted revisions can be handed over
  zforge handover <ID>               the user hands the contract over (or /handover)
  zforge run <HANDOVER>              each task in its own worktree, verified by the
                                     project's test command, then the integration check
  zforge status                      where each intake stands and the next step";

#[derive(Parser)]
#[command(
    name = "zforge",
    version,
    about = "Reviewed intake to verified code: humans accept the contract, agents build \
             and verify it in git worktrees",
    long_about = LONG_ABOUT
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum HookCmd {
    /// Claude Code's `UserPromptSubmit` hook: records `/accept`, `/revise`
    /// and `/handover` typed by the user; reads the hook's JSON on stdin.
    Prompt,
}

#[derive(Subcommand, Debug)]
enum KnowledgeCmd {
    /// Regenerate `commitments.md` (in `knowledge.dir`) and
    /// `.zforge/knowledge/commitments.json` from the accepted revisions of
    /// every intake, and `INDEX.md` (in `knowledge.dir`) from the accepted
    /// project knowledge.
    Index {
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    /// Print accepted knowledge items in full — by ID, by module (a
    /// `## ` section or a cited path prefix) or by text — instead of
    /// reading whole files. Filters given together must all match.
    Get {
        /// Item IDs, e.g. DOM-004 RULE-001.
        ids: Vec<String>,
        /// A domain section name, or a path the items cite.
        #[arg(long)]
        module: Option<String>,
        /// Case-insensitive text in the item.
        #[arg(long)]
        grep: Option<String>,
        /// Also search the reference docs (`knowledge.extra`) for --grep.
        #[arg(long)]
        extra: bool,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum Commands {
    /// Scaffold .zforge/ + agent-specific files. Default agent: claude.
    /// Uses the global ~/.zforge/ store by default; pass --local to copy
    /// every template, agent definition, and skill into the project.
    Init {
        /// Which AI coding agent to scaffold for: claude (default), codex, opencode, all
        /// — or, with --fork, the name of a client forked from one of them.
        #[arg(long, default_value = "claude")]
        agent: String,
        /// `--agent` names a client forked from this one (only `opencode`):
        /// it gets AGENTS.md (naming zforge's shell commands) and the phase
        /// agents in `.<agent>/agents/`. Remembered, so later commands need
        /// only `--agent <name>`. No MCP server is registered (`zforge mcp
        /// register --agent <name>` does that, in
        /// `~/.config/<agent>/<agent>.json`), and runs still call the
        /// project's runner.
        #[arg(long, value_name = "BASE")]
        fork: Option<String>,
        /// Refresh generated files (agent definitions, CLAUDE.md/AGENTS.md
        /// zforge wrote, settings merged). Of .zforge/config.yaml only the
        /// zforge-managed keys change (zforge.version, runner.default,
        /// paths), as on every init; its values and models.yaml are kept.
        #[arg(long)]
        force: bool,
        /// Copy templates, agents, and skills into the project instead of
        /// sharing the global ~/.zforge/ store. Useful for forks that need
        /// per-project customization of every file.
        #[arg(long)]
        local: bool,
        /// Skip auto-registration of this project in ~/.zforge/registry.yaml.
        #[arg(long)]
        no_register: bool,
        /// Override the registered project name (default: sanitized basename of cwd).
        #[arg(long)]
        name: Option<String>,
        /// Set this project as the current_project after registering.
        #[arg(long)]
        switch: bool,
        /// Default runner: claude, codex or opencode. Default: the only client set up, or with --agent all
        /// the first of claude → codex → opencode found on PATH.
        #[arg(long)]
        default_runner: Option<String>,
        /// Do not install missing tools (rtk, codegraph, caveman). Tools
        /// already installed are still configured.
        #[arg(long)]
        no_install: bool,
        /// Keep what init writes out of git through the repository's
        /// .git/info/exclude (never committed, no tracked file touched).
        /// Later inits refresh the list; delete its block to stop.
        #[arg(long)]
        git_exclude: bool,
    },
    /// Populate the global ~/.zforge/ store with embedded agents and skills,
    /// or bring it to this version (any `zforge init` does too): files you
    /// edited are kept and reported. Use --force to replace them as well.
    Install {
        /// Replace edited agents and skills too, archiving a copy of each
        /// in ~/.zforge/archive/<time>/.
        #[arg(long)]
        force: bool,
    },
    /// Download the latest zforge release from GitHub and replace this
    /// binary in place. Installed with Homebrew? Use `brew upgrade zforge`.
    Update,
    /// Where the project stands: `init:` (the zforge that set it up vs this
    /// binary), onboarding, and per intake its files, handovers, runs and
    /// the next step.
    Status {
        /// Machine-readable report.
        #[arg(long)]
        json: bool,
        /// Every project in ~/.zforge/registry.yaml.
        #[arg(long)]
        global: bool,
        /// With --global: how long to wait for all projects together.
        #[arg(long, default_value_t = 5000)]
        timeout_ms: u64,
    },
    /// Move this project from the removed task pipeline to v1.5: its tasks,
    /// memory and old agents go to `.zforge/v1-archive/`, config and models
    /// lose the v1 keys, agents and instruction files are regenerated. Shows
    /// the plan and asks first.
    Migrate {
        /// Show what would change and stop.
        #[arg(long)]
        dry_run: bool,
        /// Do not ask for confirmation.
        #[arg(long)]
        yes: bool,
    },
    /// MCP server: stdio JSON-RPC (no subcommand) or manage Claude Code registration.
    Mcp {
        #[command(subcommand)]
        action: Option<McpAction>,
    },
    /// Manage the global project registry at ~/.zforge/registry.yaml.
    Project {
        #[command(subcommand)]
        cmd: crate::cli::project::ProjectCmd,
    },
    /// Check what the Claude Code setup actually does: CLI, runner, agents,
    /// skills, MCP servers (connected?), hooks (do they run?) and runs left
    /// behind. Exits 1 when a required check fails.
    Doctor {
        /// Machine-readable report.
        #[arg(long)]
        json: bool,
    },
    /// Create an intake, send its files for review, record the user's
    /// decisions. `accept` / `revise` need an interactive terminal (in
    /// Claude Code the user types `/accept` or `/revise`).
    Intake {
        #[command(subcommand)]
        cmd: crate::cli::intake::IntakeCmd,
    },
    /// Build a handover — every task in its own worktree, then the
    /// integration check: `zforge run <HANDOVER> [--task <TASK> |
    /// --integration] [--async]` — or operate runs (`status`, `list`, `log`,
    /// `wait`, `cancel`, `retry`, `clean`, `compare`, `prune-branches`).
    Run(crate::cli::run::RunArgs),
    /// Which model runs each phase (`code`, `review`), per client: show,
    /// `set`, `unset`. Unset phases use zforge's default tier (Claude:
    /// sonnet for code, opus for review) or the client's own default.
    Models(crate::cli::models::ModelsArgs),
    /// INTERNAL: Claude Code hooks, registered by `zforge init`.
    #[command(hide = true)]
    Hook {
        #[command(subcommand)]
        cmd: HookCmd,
    },
    /// INTERNAL: background run worker — started by `zforge run --async`,
    /// for one run or (`--handover`) a whole handover.
    #[command(hide = true)]
    RunWorker {
        #[arg(required_unless_present = "handover")]
        run_id: Option<String>,
        #[arg(long, conflicts_with = "run_id")]
        handover: Option<String>,
    },
    /// Check whether an intake's accepted revisions are ready to hand over:
    /// every file accepted, structure and references clean, open questions
    /// closed, requirements covered, nothing stale, test command, budget and
    /// runner set. Writes `readiness.md`; exits 1 when not ready.
    Readiness {
        /// The intake ID, e.g. FEAT-001.
        id: String,
        /// Check only these tasks (default: all).
        #[arg(long = "task", value_name = "TASK")]
        tasks: Vec<String>,
        /// Machine-readable report.
        #[arg(long)]
        json: bool,
    },
    /// Hand the accepted contract over as a manifest that pins every
    /// accepted revision. Needs an interactive terminal (in Claude Code the
    /// user types `/handover`).
    Handover {
        /// The intake ID, e.g. FEAT-001.
        id: String,
        /// Limit the handover to these tasks (default: all).
        #[arg(long = "task", value_name = "TASK")]
        tasks: Vec<String>,
    },
    /// Query and index the project's accepted knowledge (domain, conventions,
    /// rules) and the commitments made by accepted intakes.
    Knowledge {
        #[command(subcommand)]
        cmd: KnowledgeCmd,
    },
    /// Probe the project (no model) and review the project's own knowledge
    /// (domain, conventions, rules) the same way an intake file is. Bare
    /// `zforge onboard` probes and records `baseline.md`. `accept`,
    /// `revise` and `baseline` need an interactive terminal (in Claude Code
    /// the user types `/accept knowledge` or `/revise knowledge` instead).
    Onboard {
        #[command(subcommand)]
        cmd: Option<crate::cli::onboard::OnboardCmd>,
    },
    /// Shared questions for stakeholders (`.zforge/questions/<NAME>.md`),
    /// cited from intake files as `Q:<NAME>/Q-<n>`. Not reviewed: record
    /// answers in the file as they arrive; readiness refuses while a cited
    /// question is open.
    Questions {
        #[command(subcommand)]
        cmd: crate::cli::questions::QuestionsCmd,
    },
}

#[derive(Subcommand)]
enum McpAction {
    /// Register zforge as an MCP server with one or more AI coding agents.
    Register {
        /// Target agent: all (default), claude, codex, opencode — or a fork's name.
        #[arg(long, default_value = "all")]
        agent: String,
        /// `--agent` names a client forked from this one (only `opencode`);
        /// not needed once `zforge init --agent <name> --fork <base>` ran.
        #[arg(long, value_name = "BASE")]
        fork: Option<String>,
        /// Re-register if already present.
        #[arg(long)]
        force: bool,
    },
}

/// Exit-code contract:
///
/// | code | meaning                                                     |
/// |------|-------------------------------------------------------------|
/// | 0    | the operation ran and succeeded                              |
/// | 1    | the operation ran and produced a negative result, OR zforge could not run it |
/// | 2    | a precondition gate refused the request; nothing ran         |
/// | 124  | the operation exceeded its time budget                       |
/// | 130  | the operation was cancelled                                  |
///
/// Commands that can only succeed or error return `()`, which converts to
/// [`OperationOutcome::Success`]. A command with a real verdict — `doctor` —
/// returns it so it survives to the exit code instead of being flattened
/// into 0; `run` maps its own verdicts to exit codes.
fn main() -> ExitCode {
    match dispatch() {
        Ok(outcome) => {
            if let Some(reason) = outcome.reason() {
                eprintln!("{}: {reason}", outcome.label());
            }
            outcome.exit_code()
        }
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::from(zforge::cli::outcome::EXIT_FAILED)
        }
    }
}

fn dispatch() -> Result<OperationOutcome> {
    let cli = Cli::parse();

    // Commands whose result is a verdict, not just success-or-error, are
    // handled here. Everything else can only succeed or fail to run, so it
    // goes through `dispatch_unit` and maps to `Success`.
    match cli.command {
        Commands::Doctor { json } => cli::doctor::run(json),
        other => dispatch_unit(other).map(Into::into),
    }
}

fn dispatch_unit(command: Commands) -> Result<()> {
    match command {
        Commands::Init {
            agent,
            force,
            local,
            no_register,
            name,
            switch,
            default_runner,
            no_install,
            git_exclude,
            fork,
        } => {
            let fork = cli::fork::resolve(&agent, fork.as_deref())?;
            let agent = match &fork {
                // Ignored when a fork is set up.
                Some(_) => cli::mcp_register::Agent::OpenCode,
                None => cli::mcp_register::Agent::parse(&agent)?,
            };
            cli::init::run(cli::init::InitOptions {
                agent,
                force,
                local,
                no_register,
                name,
                switch,
                default_runner,
                install_missing: !no_install,
                git_exclude,
                fork,
            })
        }
        Commands::Install { force } => cli::install::run(force),
        Commands::Update => cli::update::run(),
        Commands::Mcp { action } => match action {
            None => mcp::run(),
            Some(McpAction::Register { agent, force, fork }) => {
                if let Some(fork) = cli::fork::resolve(&agent, fork.as_deref())? {
                    return cli::mcp_register::run_fork(&fork, force);
                }
                let target = cli::mcp_register::Agent::parse(&agent)?;
                cli::mcp_register::run(target, force)
            }
        },
        Commands::Project { cmd } => cli::project::run(cmd),
        Commands::Migrate { dry_run, yes } => cli::migrate::run(dry_run, yes),
        Commands::Status {
            json,
            global,
            timeout_ms,
        } => {
            if global {
                cli::status::run_global(timeout_ms, json)
            } else {
                cli::status::run(json)
            }
        }
        Commands::Intake { cmd } => cli::intake::run(cmd),
        Commands::Run(args) => cli::run::run(args),
        Commands::Models(args) => cli::models::run(args),
        Commands::Hook {
            cmd: HookCmd::Prompt,
        } => cli::hook::prompt(),
        Commands::RunWorker { run_id, handover } => match (run_id, handover) {
            (Some(run_id), _) => cli::run::worker(&run_id),
            (None, Some(handover)) => cli::run::feature_worker(&handover),
            (None, None) => unreachable!("clap requires one"),
        },
        Commands::Knowledge {
            cmd: KnowledgeCmd::Index { json },
        } => cli::intake::knowledge_index(json),
        Commands::Knowledge {
            cmd:
                KnowledgeCmd::Get {
                    ids,
                    module,
                    grep,
                    extra,
                    json,
                },
        } => cli::knowledge::get(ids, module, grep, extra, json),
        Commands::Readiness { id, tasks, json } => cli::intake::readiness(&id, &tasks, json),
        Commands::Handover { id, tasks } => cli::intake::handover(&id, &tasks),
        Commands::Onboard { cmd } => cli::onboard::run(cmd),
        Commands::Questions { cmd } => cli::questions::run(cmd),
        // Handled by `dispatch` because it carries a verdict.
        Commands::Doctor { .. } => {
            unreachable!("outcome-bearing commands are dispatched before dispatch_unit")
        }
    }
}
