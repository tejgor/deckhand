//! `deckhand models [--agent <agent>]` (not in the TS): the models each agent can be launched on with
//! `deckhand new --model` or a plan's `model`. Pi, Antigravity and Codex list theirs (`pi --list-models`, `agy models`,
//! `codex debug models`, with the efforts each takes); Claude Code has no listing command, so its documented aliases
//! stand in.
//!
//! It needs no daemon: it runs the agents' own commands (bounded) on this machine.

use std::path::PathBuf;
use std::time::Duration;

use deckhand_core::agent_model::effort_levels;
use deckhand_protocol::data::ProgramKey;
use deckhand_sys::agent_version_check::{RunOptions, find_on_path, run_bounded};
use serde::Serialize;
use serde_json::Value;

/// How long one agent's listing may take: `agy models` fetches its list over the network.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// Characters of a listing kept (Codex's catalog holds each model's instructions, about 1 MB in all).
const LIST_LIMIT: usize = 8 * 1024 * 1024;

/// Claude Code's documented model aliases (code.claude.com, model configuration); any full model name works too.
const CLAUDE_ALIASES: &[&str] = &[
    "default",
    "best",
    "fable",
    "opus",
    "sonnet",
    "haiku",
    "opus[1m]",
    "sonnet[1m]",
    "opusplan",
];

/// One model an agent can be launched on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModelEntry {
    /// What `--model` takes.
    pub name: String,
    /// The agent's own name for it (Antigravity), or the efforts it takes (Codex).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One agent's models, as `--json` prints them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AgentModels {
    pub agent: ProgramKey,
    pub models: Vec<ModelEntry>,
    /// How to read the list, or why there is none.
    pub note: String,
    /// The listing failed (the agent is not installed, it timed out or printed nothing usable).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn entry(name: &str) -> ModelEntry {
    ModelEntry {
        name: name.to_owned(),
        label: None,
    }
}

/// `pi --list-models`: a table (`provider  model  context  max-out  thinking  images`); each row under the header
/// with as many columns as it, as `provider/model`. Anything else pi prints (a warning, an update notice) is skipped.
pub fn parse_pi(output: &str) -> Vec<ModelEntry> {
    let mut lines = output.lines();
    let Some(columns) = lines.by_ref().find_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        words.starts_with(&["provider", "model"]).then_some(words.len())
    }) else {
        return Vec::new();
    };
    lines
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            (words.len() == columns).then(|| entry(&format!("{}/{}", words[0], words[1])))
        })
        .collect()
}

/// `agy models`: `id<TAB>label` lines (after a `Fetching available models...` line).
pub fn parse_agy(output: &str) -> Vec<ModelEntry> {
    output
        .lines()
        .filter_map(|line| {
            let (name, label) = line.split_once('\t')?;
            let name = name.trim();
            (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| ModelEntry {
                name: name.to_owned(),
                label: Some(label.trim().to_owned()).filter(|label| !label.is_empty()),
            })
        })
        .collect()
}

/// `codex debug models`: the catalog as JSON; its listed models, each with the efforts it takes that Deckhand passes.
/// Anything before the JSON (merged stderr) is skipped.
pub fn parse_codex(output: &str) -> Vec<ModelEntry> {
    let catalog = output
        .match_indices('{')
        .filter(|(at, _)| *at == 0 || output[..*at].ends_with('\n'))
        .find_map(|(at, _)| {
            serde_json::Deserializer::from_str(&output[at..])
                .into_iter::<Value>()
                .next()?
                .ok()
                .filter(|value| value["models"].is_array())
        });
    let Some(models) = catalog.as_ref().and_then(|catalog| catalog["models"].as_array()) else {
        return Vec::new();
    };
    models
        .iter()
        .filter(|model| model["visibility"] == "list")
        .filter_map(|model| {
            let efforts: Vec<&str> = model["supported_reasoning_levels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|level| level["effort"].as_str())
                .filter(|effort| effort_levels(ProgramKey::Codex).contains(effort))
                .collect();
            Some(ModelEntry {
                name: model["slug"].as_str()?.to_owned(),
                label: (!efforts.is_empty()).then(|| efforts.join(", ")),
            })
        })
        .collect()
}

/// Runs `name args…` from `PATH`, bounded; its output, or why there is none.
async fn listing(name: &str, args: &[&str]) -> Result<String, String> {
    let Some(file): Option<PathBuf> = find_on_path(name, None).await else {
        return Err(format!("{name} is not installed (not on PATH)"));
    };
    let options = RunOptions {
        timeout: LIST_TIMEOUT,
        limit: LIST_LIMIT,
        cwd: None,
    };
    let result = run_bounded(&file, args, &options).await;
    if result.timed_out {
        return Err(format!(
            "{name} {} took longer than {}s",
            args.join(" "),
            LIST_TIMEOUT.as_secs()
        ));
    }
    if let Some(error) = result.error {
        return Err(error);
    }
    match result.exit_code {
        Some(0) => Ok(result.output),
        code => Err(format!(
            "{name} {} failed ({}): {}",
            args.join(" "),
            code.map_or_else(|| "killed".to_owned(), |code| format!("exit {code}")),
            result.output.lines().last().unwrap_or_default().trim()
        )),
    }
}

fn listed(
    agent: ProgramKey,
    result: Result<String, String>,
    parse: fn(&str) -> Vec<ModelEntry>,
    note: &str,
) -> AgentModels {
    let (models, error) = match result {
        Ok(output) => {
            let models = parse(&output);
            let error = models.is_empty().then(|| "it listed no models".to_owned());
            (models, error)
        }
        Err(error) => (Vec::new(), Some(error)),
    };
    AgentModels {
        agent,
        models,
        note: note.to_owned(),
        error,
    }
}

/// One agent's models.
pub async fn agent_models(agent: ProgramKey) -> AgentModels {
    match agent {
        ProgramKey::Claude => AgentModels {
            agent,
            models: CLAUDE_ALIASES.iter().copied().map(entry).collect(),
            note: "Claude Code's aliases; a full model name (claude-opus-5-5) works too".to_owned(),
            error: None,
        },
        ProgramKey::Codex => listed(
            agent,
            listing("codex", &["debug", "models"]).await,
            parse_codex,
            "codex debug models, each with the efforts it takes",
        ),
        ProgramKey::Pi => listed(
            agent,
            listing("pi", &["--list-models"]).await,
            parse_pi,
            "pi --list-models; :<level> after a name sets its thinking level (or pass --effort)",
        ),
        ProgramKey::Agy => listed(
            agent,
            listing("agy", &["models"]).await,
            parse_agy,
            "agy models; each name sets an effort: for another, pass the base name (gemini-4-neon) with --effort",
        ),
    }
}

/// The models of `agent`, else of every agent (listed side by side).
pub async fn models(agent: Option<ProgramKey>) -> Vec<AgentModels> {
    match agent {
        Some(agent) => vec![agent_models(agent).await],
        None => {
            let (claude, codex, pi, agy) = tokio::join!(
                agent_models(ProgramKey::Claude),
                agent_models(ProgramKey::Codex),
                agent_models(ProgramKey::Pi),
                agent_models(ProgramKey::Agy),
            );
            vec![claude, codex, pi, agy]
        }
    }
}

/// The text `deckhand models` prints.
pub fn models_text(lists: &[AgentModels]) -> String {
    let mut lines = Vec::new();
    for list in lists {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("{}: {}", list.agent, list.note));
        if let Some(error) = list.error.as_deref() {
            lines.push(format!("  (no list: {error})"));
        }
        let width = list
            .models
            .iter()
            .map(|model| model.name.chars().count())
            .max()
            .unwrap_or(0);
        for model in &list.models {
            lines.push(match model.label.as_deref() {
                Some(label) => format!("  {:width$}  {label}", model.name),
                None => format!("  {}", model.name),
            });
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pi_models_are_provider_slash_model_without_the_header() {
        let output = "provider      model                     context  max-out  thinking  images\n\
                      openai        gpt-4.1                   1.0M     32.8K    no        yes   \n\
                      openai-codex  gpt-6-luna                272K     128K     yes       yes   \n\n";
        assert_eq!(
            parse_pi(output),
            [entry("openai/gpt-4.1"), entry("openai-codex/gpt-6-luna")]
        );
    }

    #[test]
    fn pi_lines_that_are_not_table_rows_are_skipped() {
        // Merged stderr: a notice before the table, a warning inside it.
        let output = "Update available: 1.11.0\n\
                      provider  model       context  max-out  thinking  images\n\
                      Warning: slow\n\
                      openai    gpt-4.1     1.0M     32.8K    no        yes\n";
        assert_eq!(parse_pi(output), [entry("openai/gpt-4.1")]);
        assert!(parse_pi("Update available: 1.11.0\nno models\n").is_empty());
    }

    #[test]
    fn agy_models_keep_their_labels_and_skip_the_fetching_line() {
        let output = "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\n\
                      claude-opus-5-5-low\tClaude Opus 5.5 (Low)\n";
        assert_eq!(
            parse_agy(output),
            [
                ModelEntry {
                    name: "gemini-4-neon-high".into(),
                    label: Some("Gemini 4 Neon (High)".into())
                },
                ModelEntry {
                    name: "claude-opus-5-5-low".into(),
                    label: Some("Claude Opus 5.5 (Low)".into())
                },
            ]
        );
    }

    #[test]
    fn the_text_lists_each_agent_under_its_note() {
        let lists = [
            AgentModels {
                agent: ProgramKey::Agy,
                models: parse_agy("gemini-4-neon-high\tGemini 4 Neon (High)\ngemini-4-neon\tGemini 4 Neon\n"),
                note: "agy models".into(),
                error: None,
            },
            AgentModels {
                agent: ProgramKey::Pi,
                models: Vec::new(),
                note: "pi --list-models".into(),
                error: Some("pi is not installed (not on PATH)".into()),
            },
        ];
        assert_eq!(
            models_text(&lists),
            "agy: agy models\n  gemini-4-neon-high  Gemini 4 Neon (High)\n  gemini-4-neon       Gemini 4 Neon\n\n\
             pi: pi --list-models\n  (no list: pi is not installed (not on PATH))"
        );
    }

    #[test]
    fn codex_models_are_the_listed_ones_with_the_efforts_deckhand_passes() {
        let output = concat!(
            "WARNING: {odd} notice\n",
            r#"{"models":[{"slug":"gpt-6.3-astra","visibility":"list","supported_reasoning_levels":"#,
            r#"[{"effort":"low"},{"effort":"ultra"},{"effort":"persistent"}]},"#,
            r#"{"slug":"codex-auto-review","visibility":"hide"},{"slug":"plain","visibility":"list"}]}"#,
            "\n"
        );
        assert_eq!(
            parse_codex(output),
            [
                ModelEntry {
                    name: "gpt-6.3-astra".into(),
                    label: Some("low, ultra".into())
                },
                entry("plain")
            ]
        );
        assert!(parse_codex("error: unrecognized subcommand 'models'\n").is_empty());
    }

    #[tokio::test]
    async fn claude_needs_no_command() {
        let claude = agent_models(ProgramKey::Claude).await;
        assert!(claude.models.iter().any(|model| model.name == "opus"));
        assert_eq!(claude.error, None);
    }
}
