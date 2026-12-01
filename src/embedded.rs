//! Embedded zforge templates baked into the binary via `include_str!`.
//!
//! Single source of truth for agent definitions, generic skill bundles, and
//! per-language skill bundles. Consumed by:
//! - `cli::init` — writes files to `.zforge/` or `~/.zforge/`
//! - `cli::install` — writes files to global `~/.zforge/` store

pub const AGENTS: &[(&str, &str)] = &[
    (
        "code-agent.md",
        include_str!("../templates/agents/code-agent.md"),
    ),
    (
        "review-agent.md",
        include_str!("../templates/agents/review-agent.md"),
    ),
];

pub const SKILLS: &[(&str, &str)] = &[
    (
        "write-tests-first.md",
        include_str!("../templates/skills/write-tests-first.md"),
    ),
    (
        "implement-minimal-patch.md",
        include_str!("../templates/skills/implement-minimal-patch.md"),
    ),
    (
        "design-for-reuse.md",
        include_str!("../templates/skills/design-for-reuse.md"),
    ),
    (
        "review-patch.md",
        include_str!("../templates/skills/review-patch.md"),
    ),
    ("debug.md", include_str!("../templates/skills/debug.md")),
    ("intake.md", include_str!("../templates/skills/intake.md")),
    (
        "intake-writing.md",
        include_str!("../templates/skills/intake-writing.md"),
    ),
    (
        "intake-change.md",
        include_str!("../templates/skills/intake-change.md"),
    ),
    ("onboard.md", include_str!("../templates/skills/onboard.md")),
    (
        "security-review.md",
        include_str!("../templates/skills/security-review.md"),
    ),
    (
        "performance-optimize.md",
        include_str!("../templates/skills/performance-optimize.md"),
    ),
    (
        "backend/api-contracts.md",
        include_str!("../templates/skills/backend/api-contracts.md"),
    ),
    (
        "backend/database-migrations.md",
        include_str!("../templates/skills/backend/database-migrations.md"),
    ),
    (
        "backend/observability.md",
        include_str!("../templates/skills/backend/observability.md"),
    ),
    (
        "backend/background-jobs.md",
        include_str!("../templates/skills/backend/background-jobs.md"),
    ),
    (
        "frontend/react-patterns.md",
        include_str!("../templates/skills/frontend/react-patterns.md"),
    ),
    (
        "frontend/frontend-testing.md",
        include_str!("../templates/skills/frontend/frontend-testing.md"),
    ),
    (
        "frontend/accessibility.md",
        include_str!("../templates/skills/frontend/accessibility.md"),
    ),
    (
        "frontend/figma-to-ui.md",
        include_str!("../templates/skills/frontend/figma-to-ui.md"),
    ),
    (
        "frontend/state-data-fetching.md",
        include_str!("../templates/skills/frontend/state-data-fetching.md"),
    ),
];

/// All per-language skill bundles. Used by `zforge install` to populate the
/// global skills store with every language at once.
pub fn all_lang_skills() -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    for lang in &[
        "rust",
        "go",
        "typescript",
        "python",
        "ios",
        "android",
        "flutter",
    ] {
        out.extend(lang_skill_templates(lang));
    }
    out
}

/// Per-language skill bundles. Returns `(filename, contents)` for the given
/// language. Unknown languages return an empty vec.
pub fn lang_skill_templates(language: &str) -> Vec<(String, &'static str)> {
    match language {
        "rust" => vec![
            (
                "rust-patterns.md".into(),
                include_str!("../templates/skills/lang/rust-patterns.md"),
            ),
            (
                "rust-testing.md".into(),
                include_str!("../templates/skills/lang/rust-testing.md"),
            ),
        ],
        "go" => vec![
            (
                "go-patterns.md".into(),
                include_str!("../templates/skills/lang/go-patterns.md"),
            ),
            (
                "go-testing.md".into(),
                include_str!("../templates/skills/lang/go-testing.md"),
            ),
            (
                "go-memory.md".into(),
                include_str!("../templates/skills/lang/go-memory.md"),
            ),
        ],
        "typescript" => vec![
            (
                "typescript-patterns.md".into(),
                include_str!("../templates/skills/lang/typescript-patterns.md"),
            ),
            (
                "typescript-testing.md".into(),
                include_str!("../templates/skills/lang/typescript-testing.md"),
            ),
        ],
        "python" => vec![
            (
                "python-patterns.md".into(),
                include_str!("../templates/skills/lang/python-patterns.md"),
            ),
            (
                "python-testing.md".into(),
                include_str!("../templates/skills/lang/python-testing.md"),
            ),
        ],
        "ios" => vec![
            (
                "ios-patterns.md".into(),
                include_str!("../templates/skills/lang/ios-patterns.md"),
            ),
            (
                "ios-testing.md".into(),
                include_str!("../templates/skills/lang/ios-testing.md"),
            ),
            (
                "ios-ui-patterns.md".into(),
                include_str!("../templates/skills/lang/ios-ui-patterns.md"),
            ),
            (
                "ios-snapshot-accessibility.md".into(),
                include_str!("../templates/skills/lang/ios-snapshot-accessibility.md"),
            ),
        ],
        "android" => vec![
            (
                "android-patterns.md".into(),
                include_str!("../templates/skills/lang/android-patterns.md"),
            ),
            (
                "android-testing.md".into(),
                include_str!("../templates/skills/lang/android-testing.md"),
            ),
            (
                "android-compose-ui.md".into(),
                include_str!("../templates/skills/lang/android-compose-ui.md"),
            ),
            (
                "android-instrumented-testing.md".into(),
                include_str!("../templates/skills/lang/android-instrumented-testing.md"),
            ),
        ],
        "flutter" => vec![
            (
                "flutter-patterns.md".into(),
                include_str!("../templates/skills/lang/flutter-patterns.md"),
            ),
            (
                "flutter-testing.md".into(),
                include_str!("../templates/skills/lang/flutter-testing.md"),
            ),
            (
                "flutter-ui-patterns.md".into(),
                include_str!("../templates/skills/lang/flutter-ui-patterns.md"),
            ),
        ],
        _ => vec![],
    }
}

/// Every file the global store holds, by path under the store root:
/// agent definitions, base skills and every language's skills.
pub fn store_files() -> Vec<(String, &'static str)> {
    AGENTS
        .iter()
        .map(|(n, b)| (format!("agents/{n}"), *b))
        .chain(SKILLS.iter().map(|(n, b)| (format!("skills/{n}"), *b)))
        .chain(
            all_lang_skills()
                .into_iter()
                .map(|(n, b)| (format!("skills/{n}"), b)),
        )
        .collect()
}

/// The global store (`~/.zforge`, or `$ZFORGE_HOME`). Same resolution as
/// the registry, so a custom `ZFORGE_HOME` moves templates, agents and
/// skills together with `registry.yaml` instead of splitting them.
pub fn global_store_dir() -> Option<std::path::PathBuf> {
    crate::registry::paths::registry_dir().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The global store keeps skills verbatim — nothing renders them — and
    /// runs and non-Claude clients read them from there. A `{{…}}` left in
    /// one would reach the agent as is.
    #[test]
    fn skills_hold_no_template_placeholders() {
        let all = SKILLS
            .iter()
            .map(|(n, b)| (n.to_string(), *b))
            .chain(all_lang_skills());
        for (name, body) in all {
            assert!(!body.contains("{{"), "{name} has a placeholder");
        }
    }

    #[test]
    fn no_embedded_template_is_empty() {
        for (name, body) in AGENTS.iter().chain(SKILLS) {
            assert!(
                !body.trim().is_empty(),
                "embedded template {name:?} is empty"
            );
        }
    }

    #[test]
    fn one_agent_file_per_run_phase() {
        let names: Vec<&str> = AGENTS.iter().map(|(n, _)| *n).collect();
        let expected: Vec<String> = crate::config::PHASES
            .iter()
            .map(|p| format!("{p}-agent.md"))
            .collect();
        assert_eq!(names, expected);
    }

    fn agent(name: &str) -> &'static str {
        AGENTS.iter().find(|(n, _)| *n == name).unwrap().1
    }

    /// The agents repeat the run prompts' standing rules, so they hold when
    /// an agent is used without a run's prompt. Both sides must say the
    /// same: the change request's sections, the test rules, the answer.
    #[test]
    fn agents_and_run_prompts_state_the_same_rules() {
        let code = agent("code-agent.md");
        // The test rule is filled in by `run::contract`.
        let contract = include_str!("../templates/contract.tmpl")
            .replace("{{test_rule}}\n", crate::run::contract::test_rule());
        for h in crate::intake::lint::CHANGE_SECTIONS {
            assert!(code.contains(h.name), "code-agent lacks {h}");
            assert!(contract.contains(h.name), "contract.tmpl lacks {h}");
        }
        for rule in [
            "makes its expectation",
            "no change request for that",
            "push",
            "Binding decisions",
            "Skeleton",
            "nearest existing code",
        ] {
            assert!(code.contains(rule) && contract.contains(rule), "{rule}");
        }

        let review = agent("review-agent.md");
        let prompt = include_str!("../templates/review_contract.tmpl");
        for rule in [
            "VERDICT: APPROVE",
            "VERDICT: CHANGES",
            "MUST CHANGE:",
            "Binding decisions",
            "Skeleton",
            "DECISIONS:",
            "not touched",
            "nearest existing code",
        ] {
            assert!(review.contains(rule) && prompt.contains(rule), "{rule}");
        }
        // The checklist the reviewer preloads says the same, and so do the
        // code phase's checklists.
        let review_skill = include_str!("../templates/skills/review-patch.md");
        for rule in [
            "VERDICT: APPROVE",
            "VERDICT: CHANGES",
            "MUST CHANGE:",
            "nearest existing code",
            "actually runs",
            "regenerated with the project's command",
        ] {
            assert!(review_skill.contains(rule), "review-patch lacks {rule}");
        }
        for rule in ["actually runs", "regenerated with the project's command"] {
            assert!(prompt.contains(rule), "review_contract.tmpl lacks {rule}");
        }
        let minimal = include_str!("../templates/skills/implement-minimal-patch.md");
        assert!(minimal.contains("nearest existing code"));
        // A direction outranks the code: coder, reviewer and the intake
        // skill are told the same.
        let intake = include_str!("../templates/skills/intake.md");
        assert!(contract.contains("`DIR-nnn`"));
        for text in [code, review, prompt, review_skill, minimal, intake] {
            assert!(text.contains("`DIR-nnn`"));
        }
        // Reuse before new code: coder and reviewer are told the same.
        let reuse = include_str!("../templates/skills/design-for-reuse.md");
        assert!(contract.contains("already does nearly the same"));
        for text in [code, review, prompt, review_skill, minimal, reuse] {
            assert!(text.contains("already does nearly the same"));
        }
        for rule in ["Generated files", "formatter and linter"] {
            assert!(code.contains(rule) && contract.contains(rule), "{rule}");
        }
    }

    /// Every general checklist yields to the project's conventions.
    #[test]
    fn general_checklists_yield_to_the_project() {
        for lang in [
            "rust",
            "go",
            "typescript",
            "python",
            "ios",
            "android",
            "flutter",
        ] {
            for (file, body) in lang_skill_templates(lang) {
                assert!(body.contains("General checklist."), "{file}");
            }
        }
    }

    /// The reviewer is read-only by configuration, not only by instruction.
    #[test]
    fn the_reviewer_cannot_edit() {
        let line = agent("review-agent.md")
            .lines()
            .find(|l| l.starts_with("disallowedTools:"))
            .expect("review-agent limits its tools");
        for tool in ["Edit", "Write", "NotebookEdit"] {
            assert!(line.contains(tool), "{line}");
        }
        assert!(!agent("code-agent.md").contains("disallowedTools"));
    }

    #[test]
    fn all_lang_skills_includes_every_language() {
        let langs: Vec<String> = all_lang_skills().into_iter().map(|(n, _)| n).collect();
        assert!(langs.iter().any(|n| n.starts_with("rust-")));
        assert!(langs.iter().any(|n| n.starts_with("flutter-")));
        assert!(langs.iter().any(|n| n.starts_with("ios-")));
    }
}
