//! Not in the TS: the model and effort a session is launched with (`deckhand new --model/--effort`, a plan's
//! `model`/`effort`): the checks on them and each agent's flags for them.
//!
//! Which launches pass them follows what each agent keeps when it resumes a conversation (checked against Claude Code
//! 2.1.347, Codex 0.177.4 and 0.179.0, Pi 1.10.0 and Antigravity 1.5.31): Claude and Pi keep the model they were saved
//! on, Antigravity falls back to its configured default, and so did Codex before [`CODEX_KEEPS_SETTINGS_VERSION`];
//! Claude's `--effort` does not persist, Pi and a new Codex keep their level, and Antigravity's effort is part of its
//! model selection. A new conversation or a fork passes both. Codex has no effort flag: its effort goes in the profile
//! Deckhand writes for the session (`deckhand_sys::codex_profile`), at the launches [`codex_effort`] says.

use deckhand_protocol::data::ProgramKey;

use crate::agent_versions::compare_versions;
use crate::agents::{LaunchPlan, agent_spec};

/// The longest model name accepted, in bytes.
pub const MAX_MODEL_LEN: usize = 128;

const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const PI_THINKING: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
const CODEX_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultra"];
const AGY_EFFORTS: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];

/// The first Codex checked to resume a conversation on its own model and effort. Given either at a resume, it takes
/// the other from `config.toml` and undoes a `/model` switch, so it is given neither.
pub const CODEX_KEEPS_SETTINGS_VERSION: &str = "0.179.0";

/// Whether a Codex of `version` keeps a conversation's model and effort when it resumes it (unknown: no).
pub fn codex_keeps_settings(version: Option<&str>) -> bool {
    version.is_some_and(|version| compare_versions(version, CODEX_KEEPS_SETTINGS_VERSION) >= 0)
}

/// The effort levels an agent takes (Codex: those of its model catalog; a model may take fewer).
pub fn effort_levels(program: ProgramKey) -> &'static [&'static str] {
    match program {
        ProgramKey::Claude => CLAUDE_EFFORTS,
        ProgramKey::Pi => PI_THINKING,
        ProgramKey::Agy => AGY_EFFORTS,
        ProgramKey::Codex => CODEX_EFFORTS,
    }
}

/// Why `model` can't be passed to an agent as one argument: it becomes argv, so a value that reads as a flag or holds
/// whitespace or control characters is refused.
fn model_problem(model: &str) -> Option<String> {
    if model.is_empty() {
        return Some("The model is empty".to_owned());
    }
    if model.len() > MAX_MODEL_LEN {
        return Some(format!("The model is longer than {MAX_MODEL_LEN} characters"));
    }
    if model.starts_with('-') {
        return Some(format!("The model cannot start with -: {model}"));
    }
    if model.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("The model cannot contain spaces or control characters".to_owned());
    }
    None
}

/// `agent`, then its launch model and effort when given: `claude (opus, high)`.
pub fn agent_with_model(agent: &str, model: Option<&str>, effort: Option<&str>) -> String {
    match model_label(model, effort) {
        Some(label) => format!("{agent} ({label})"),
        None => agent.to_owned(),
    }
}

/// Checks a session's launch model and effort for `program`; the error says what to change.
pub fn check_model(program: ProgramKey, model: Option<&str>, effort: Option<&str>) -> Result<(), String> {
    if let Some(problem) = model.and_then(model_problem) {
        return Err(problem);
    }
    let Some(effort) = effort else {
        return Ok(());
    };
    let label = agent_spec(program).label;
    let levels = effort_levels(program);
    if !levels.contains(&effort) {
        return Err(format!("Unknown effort {effort} for {label} ({})", levels.join(", ")));
    }
    match (program, model) {
        (ProgramKey::Pi, Some(model))
            if model
                .rsplit_once(':')
                .is_some_and(|(_, level)| PI_THINKING.contains(&level)) =>
        {
            Err(format!(
                "The model {model} already sets the thinking level; leave the effort out, or the :<level> off the model"
            ))
        }
        (ProgramKey::Agy, Some(model))
            if model
                .rsplit_once('-')
                .is_some_and(|(_, level)| AGY_EFFORTS.contains(&level)) =>
        {
            Err(format!(
                "The model {model} already sets the effort; give its base name with the effort (gemini-4-neon \
                 with low), or leave the effort out"
            ))
        }
        _ => Ok(()),
    }
}

/// The flags launching `plan` passes for a session's model and effort (none for a value that fails
/// [`check_model`], such as a hand-edited record). A resume passes only what the agent would otherwise lose, which for
/// Codex depends on its `version`. Codex's effort is no flag: see [`codex_effort`].
pub fn model_args(
    program: ProgramKey,
    plan: &LaunchPlan,
    model: Option<&str>,
    effort: Option<&str>,
    version: Option<&str>,
) -> Vec<String> {
    let resume = matches!(plan, LaunchPlan::Resume { .. });
    let model = model
        .filter(|model| model_problem(model).is_none())
        .filter(|_| match program {
            ProgramKey::Agy => true,
            ProgramKey::Codex => !resume || !codex_keeps_settings(version),
            ProgramKey::Claude | ProgramKey::Pi => !resume,
        });
    let effort = effort
        .filter(|effort| check_model(program, model, Some(effort)).is_ok())
        .filter(|_| !resume || matches!(program, ProgramKey::Claude | ProgramKey::Agy));
    let (model_flag, effort_flag) = match program {
        ProgramKey::Claude => ("--model", Some("--effort")),
        ProgramKey::Codex => ("-m", None),
        ProgramKey::Pi => ("--model", Some("--thinking")),
        ProgramKey::Agy => ("--model", Some("--effort")),
    };
    let mut args = Vec::new();
    if let Some(model) = model {
        args.extend([model_flag.to_owned(), model.to_owned()]);
    }
    if let (Some(flag), Some(effort)) = (effort_flag, effort) {
        args.extend([flag.to_owned(), effort.to_owned()]);
    }
    args
}

/// The effort launching `plan` gives a Codex of `version`, for the session's profile.
pub fn codex_effort<'a>(plan: &LaunchPlan, effort: Option<&'a str>, version: Option<&str>) -> Option<&'a str> {
    let resume = matches!(plan, LaunchPlan::Resume { .. });
    effort
        .filter(|effort| CODEX_EFFORTS.contains(effort))
        .filter(|_| !resume || !codex_keeps_settings(version))
}

/// How a session's launch model and effort read after its agent (`claude (opus, high)`) in `deckhand ls` and a
/// plan's tree; `None` when neither was given.
pub fn model_label(model: Option<&str>, effort: Option<&str>) -> Option<String> {
    match (model, effort) {
        (Some(model), Some(effort)) => Some(format!("{model}, {effort}")),
        (Some(model), None) => Some(model.to_owned()),
        (None, Some(effort)) => Some(format!("effort {effort}")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_protocol::data::{AgentSessionRef, AgentSessionRefKind};

    fn reference() -> AgentSessionRef {
        AgentSessionRef {
            provider: ProgramKey::Claude,
            kind: AgentSessionRefKind::Id,
            value: "id".to_owned(),
            extra: Default::default(),
        }
    }

    fn new() -> LaunchPlan {
        LaunchPlan::New {
            reference: None,
            name: "n".to_owned(),
        }
    }

    fn fork() -> LaunchPlan {
        LaunchPlan::Fork {
            parent: reference(),
            reference: None,
            name: "n".to_owned(),
        }
    }

    fn resume() -> LaunchPlan {
        LaunchPlan::Resume { reference: reference() }
    }

    fn args(program: ProgramKey, plan: &LaunchPlan, model: &str, effort: Option<&str>) -> Vec<String> {
        model_args(program, plan, Some(model), effort, Some("0.177.4"))
    }

    #[test]
    fn a_new_conversation_or_a_fork_passes_both_with_each_agents_flags() {
        for plan in [new(), fork()] {
            assert_eq!(
                args(ProgramKey::Claude, &plan, "opus", Some("high")),
                ["--model", "opus", "--effort", "high"]
            );
            assert_eq!(args(ProgramKey::Codex, &plan, "gpt-6-luna", None), ["-m", "gpt-6-luna"]);
            assert_eq!(
                args(ProgramKey::Pi, &plan, "openai/gpt-6-luna", Some("low")),
                ["--model", "openai/gpt-6-luna", "--thinking", "low"]
            );
            assert_eq!(
                args(ProgramKey::Agy, &plan, "gemini-4-neon", Some("low")),
                ["--model", "gemini-4-neon", "--effort", "low"]
            );
        }
    }

    #[test]
    fn a_resume_passes_only_what_the_agent_would_lose() {
        let plan = resume();
        // Claude keeps its model (a /model switch survives) but not its effort.
        assert_eq!(
            args(ProgramKey::Claude, &plan, "opus", Some("high")),
            ["--effort", "high"]
        );
        // Codex falls back to config.toml's model.
        assert_eq!(args(ProgramKey::Codex, &plan, "gpt-6-luna", None), ["-m", "gpt-6-luna"]);
        // Pi keeps both.
        assert!(args(ProgramKey::Pi, &plan, "openai/gpt-6-luna", Some("low")).is_empty());
        // Antigravity falls back to its default model, and its effort with it.
        assert_eq!(
            args(ProgramKey::Agy, &plan, "gemini-4-neon", Some("low")),
            ["--model", "gemini-4-neon", "--effort", "low"]
        );
    }

    #[test]
    fn a_codex_that_keeps_its_settings_is_given_neither_at_a_resume() {
        let model = |plan: &LaunchPlan, version| model_args(ProgramKey::Codex, plan, Some("gpt-6-luna"), None, version);
        for version in [Some("0.179.0"), Some("0.180.1")] {
            assert!(model(&resume(), version).is_empty());
            assert_eq!(codex_effort(&resume(), Some("low"), version), None);
            for plan in [new(), fork()] {
                assert_eq!(model(&plan, version), ["-m", "gpt-6-luna"]);
                assert_eq!(codex_effort(&plan, Some("low"), version), Some("low"));
            }
        }
        // An older one, or one of unknown version, would fall back to config.toml's.
        for version in [Some("0.178.9"), None] {
            assert_eq!(model(&resume(), version), ["-m", "gpt-6-luna"]);
            assert_eq!(codex_effort(&resume(), Some("low"), version), Some("low"));
        }
        // A hand-edited record's.
        assert_eq!(codex_effort(&new(), Some("no such"), None), None);
    }

    #[test]
    fn nothing_given_passes_nothing() {
        for program in [ProgramKey::Claude, ProgramKey::Codex, ProgramKey::Pi, ProgramKey::Agy] {
            assert!(model_args(program, &new(), None, None, None).is_empty());
        }
    }

    #[test]
    fn an_effort_alone_passes_only_the_effort() {
        assert_eq!(
            model_args(ProgramKey::Claude, &new(), None, Some("max"), None),
            ["--effort", "max"]
        );
    }

    #[test]
    fn a_model_that_would_read_as_a_flag_is_refused_and_never_passed() {
        for bad in [
            "",
            "-p",
            "--dangerously-skip-permissions",
            "opus high",
            "opus\n",
            "a\u{7}",
        ] {
            assert!(check_model(ProgramKey::Claude, Some(bad), None).is_err(), "{bad:?}");
            assert!(args(ProgramKey::Claude, &new(), bad, None).is_empty(), "{bad:?}");
        }
        let long = "m".repeat(MAX_MODEL_LEN + 1);
        assert!(check_model(ProgramKey::Claude, Some(&long), None).is_err());
        let longest = "m".repeat(MAX_MODEL_LEN);
        assert_eq!(check_model(ProgramKey::Claude, Some(&longest), None), Ok(()));
    }

    #[test]
    fn full_names_and_provider_paths_are_accepted() {
        assert_eq!(
            check_model(ProgramKey::Claude, Some("claude-opus-5-5"), Some("xhigh")),
            Ok(())
        );
        assert_eq!(check_model(ProgramKey::Claude, Some("opus[1m]"), None), Ok(()));
        assert_eq!(
            check_model(ProgramKey::Pi, Some("openai-codex/gpt-6-luna"), Some("off")),
            Ok(())
        );
        assert_eq!(
            check_model(ProgramKey::Pi, Some("openai-codex/gpt-6-luna:high"), None),
            Ok(())
        );
        assert_eq!(check_model(ProgramKey::Agy, Some("gemini-4-neon-high"), None), Ok(()));
        assert_eq!(
            check_model(ProgramKey::Agy, Some("gemini-pro-orchestrator-neon"), Some("low")),
            Ok(())
        );
    }

    #[test]
    fn effort_must_be_one_of_the_agents_levels() {
        assert_eq!(
            check_model(ProgramKey::Claude, None, Some("off")),
            Err("Unknown effort off for Claude (low, medium, high, xhigh, max)".to_owned())
        );
        assert_eq!(check_model(ProgramKey::Pi, None, Some("off")), Ok(()));
        assert_eq!(check_model(ProgramKey::Agy, None, Some("none")), Ok(()));
        assert_eq!(
            check_model(ProgramKey::Codex, Some("gpt-6-luna"), Some("ultra")),
            Ok(())
        );
        assert_eq!(
            check_model(ProgramKey::Codex, None, Some("off")),
            Err("Unknown effort off for Codex (low, medium, high, xhigh, max, ultra)".to_owned())
        );
    }

    #[test]
    fn a_model_that_already_sets_the_effort_refuses_another() {
        assert!(check_model(ProgramKey::Pi, Some("openai/gpt-6-luna:high"), Some("low")).is_err());
        // A colon that is part of the model's own name is no level.
        assert_eq!(
            check_model(ProgramKey::Pi, Some("ollama/llama3:8b"), Some("low")),
            Ok(())
        );
        assert_eq!(
            check_model(ProgramKey::Pi, Some("bedrock/anthropic.claude-v1:0"), Some("low")),
            Ok(())
        );
        // agy itself refuses `--model gemini-4-neon-high --effort low`.
        assert!(check_model(ProgramKey::Agy, Some("gemini-4-neon-high"), Some("low")).is_err());
        assert!(check_model(ProgramKey::Agy, Some("claude-opus-5-5-medium"), Some("high")).is_err());
    }

    #[test]
    fn the_label_reads_model_then_effort() {
        assert_eq!(model_label(Some("opus"), Some("high")).as_deref(), Some("opus, high"));
        assert_eq!(model_label(Some("opus"), None).as_deref(), Some("opus"));
        assert_eq!(model_label(None, Some("low")).as_deref(), Some("effort low"));
        assert_eq!(model_label(None, None), None);
    }
}
