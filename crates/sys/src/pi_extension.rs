//! Deckhand's agent signals for Pi (not in the TS): a Pi extension that Deckhand writes into its plugin directory
//! (`<DECKHAND_HOME>/agent-plugin/pi/deckhand-signals.js`) and passes at each launch with `--extension`, while Agent
//! signals are on. Nothing is installed in Pi's own configuration.
//!
//! On Pi's lifecycle events it runs `deckhand hook` (the bridge Claude's hooks use, authenticated by the session's
//! `DECKHAND_*` variables, found first on the session's `PATH`) with a payload in Claude's hook shape, so the daemon
//! reads it unchanged. It never waits for the bridge, so Pi is never slowed down:
//!
//! - `agent_start` (a run begins) → `UserPromptSubmit`; `turn_start` (each model request) → `PostToolUse`: working;
//! - `ui_prompt_start` (an extension's dialog waits for you: a confirm, select, input…) → a `Notification` of type
//!   `elicitation_dialog` with the dialog's title: needs input; `ui_prompt_end` → working again;
//! - `agent_settled` (Pi will not continue by itself) → `Interrupt` when aborted (Esc), `StopFailure` with the error
//!   when the last reply ended in one (`rate_limit` for a rate limit or quota, which shows as rate-limited), else
//!   `Stop` with the reply's text (the details' `said:` line).
//!
//! The session ID is not reported: Deckhand gives Pi its ID at launch.

use std::path::{Path, PathBuf};

use deckhand_core::error::{DhError, Result};

/// The extension's source. Plain JavaScript (Pi loads extensions with jiti, so no build step), with no imports from
/// Pi, so it loads in any Pi with the events it uses.
pub const EXTENSION_SOURCE: &str = r#"// Deckhand's agent signals for Pi. Deckhand writes this file and loads it with --extension at each launch it makes;
// edits are replaced. On Pi's lifecycle events it runs `deckhand hook` (without waiting) with a payload in Claude's
// hook shape. Outside a Deckhand session it does nothing.
import { spawn } from "node:child_process";

export default function deckhandSignals(pi) {
  if (!process.env.DECKHAND_HOOK_TOKEN || !process.env.DECKHAND_SESSION_ID) return;
  const send = (payload) => {
    try {
      const child = spawn("deckhand", ["hook"], { stdio: ["pipe", "ignore", "ignore"] });
      child.on("error", () => {});
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify(payload));
      child.unref();
    } catch {
      // Signals are best effort.
    }
  };
  let lastText = "";
  let lastError = "";
  pi.on("agent_start", () => {
    lastText = "";
    lastError = "";
    send({ hook_event_name: "UserPromptSubmit" });
  });
  pi.on("turn_start", () => send({ hook_event_name: "PostToolUse" }));
  pi.on("message_end", (event) => {
    const message = event && event.message;
    if (!message || message.role !== "assistant") return;
    const text = (Array.isArray(message.content) ? message.content : [])
      .filter((part) => part && part.type === "text" && typeof part.text === "string")
      .map((part) => part.text)
      .join("\n")
      .trim();
    if (text) lastText = text;
    lastError = message.stopReason === "error" ? message.errorMessage || "request failed" : "";
  });
  pi.on("ui_prompt_start", (event) =>
    send({
      hook_event_name: "Notification",
      notification_type: "elicitation_dialog",
      message: (event && event.title) || "Pi is waiting for your answer",
    }),
  );
  pi.on("ui_prompt_end", () => send({ hook_event_name: "PostToolUse" }));
  pi.on("agent_settled", (event) => {
    if (event && event.aborted) send({ hook_event_name: "Interrupt" });
    else if (/rate.?limit|\b429\b|quota/i.test(lastError)) send({ hook_event_name: "StopFailure", error_type: "rate_limit" });
    else if (lastError) send({ hook_event_name: "StopFailure", error: lastError });
    else send({ hook_event_name: "Stop", last_assistant_message: lastText.slice(-4000) });
  });
}
"#;

/// The extension's path in the plugin directory.
pub fn extension_path(plugin_dir: &Path) -> PathBuf {
    plugin_dir.join("pi").join("deckhand-signals.js")
}

/// Writes the extension when it differs from this build's; its path.
pub fn write_extension(plugin_dir: &Path) -> Result<PathBuf> {
    let path = extension_path(plugin_dir);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(EXTENSION_SOURCE) {
        return Ok(path);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| DhError::io(&error, "mkdir", &parent.to_string_lossy()))?;
    }
    // Beside it, then renamed over it, so a launch never loads half a file.
    let temporary = path.with_extension(format!("js.{}", std::process::id()));
    std::fs::write(&temporary, EXTENSION_SOURCE)
        .map_err(|error| DhError::io(&error, "write", &temporary.to_string_lossy()))?;
    std::fs::rename(&temporary, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        DhError::io(&error, "rename", &path.to_string_lossy())
    })?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extension_reports_runs_prompts_and_their_end() {
        for event in [
            "agent_start",
            "turn_start",
            "message_end",
            "ui_prompt_start",
            "ui_prompt_end",
            "agent_settled",
        ] {
            assert!(EXTENSION_SOURCE.contains(&format!("pi.on(\"{event}\"")), "{event}");
        }
        for sent in [
            "UserPromptSubmit",
            "PostToolUse",
            "Notification",
            "Interrupt",
            "StopFailure",
            "\"Stop\"",
        ] {
            assert!(EXTENSION_SOURCE.contains(sent), "{sent}");
        }
        // Inert outside a Deckhand session, and never waits for the bridge.
        assert!(EXTENSION_SOURCE.contains("if (!process.env.DECKHAND_HOOK_TOKEN"));
        assert!(EXTENSION_SOURCE.contains("child.unref()") && !EXTENSION_SOURCE.contains("await"));
    }

    #[test]
    fn writes_the_extension_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_extension(dir.path()).expect("write");
        assert_eq!(path, dir.path().join("pi/deckhand-signals.js"));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), EXTENSION_SOURCE);
        let written = std::fs::metadata(&path).expect("meta").modified().expect("mtime");
        write_extension(dir.path()).expect("again");
        assert_eq!(
            std::fs::metadata(&path).expect("meta").modified().expect("mtime"),
            written
        );
    }
}
