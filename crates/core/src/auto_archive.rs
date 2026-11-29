//! Not in the TS: the sessions the daemon archives by itself (`auto_archive_days` in config.json): exited ones you
//! marked done or whose worktree is merged, untouched for that many days. Archiving hides them from every view but
//! archived (`f A`) and all; `A` brings one back.

use deckhand_protocol::data::{SessionRecord, SessionStatus};

use crate::jsstr::date;
use crate::session_order::session_descendants;

/// The days a done or merged session waits before it is archived, when `auto_archive_days` is not set.
pub const DEFAULT_AUTO_ARCHIVE_DAYS: f64 = 7.0;

const DAY_MS: f64 = 86_400_000.0;

/// The days in effect: the configured ones (0 turns it off), else [`DEFAULT_AUTO_ARCHIVE_DAYS`].
pub fn auto_archive_days(configured: Option<f64>) -> f64 {
    configured
        .filter(|days| days.is_finite() && *days >= 0.0)
        .unwrap_or(DEFAULT_AUTO_ARCHIVE_DAYS)
}

fn set(value: Option<&String>) -> Option<&str> {
    value.map(String::as_str).filter(|text| !text.is_empty())
}

/// The IDs of the `sessions` due to be archived at `now_ms` after `days`: not archived, exited, marked done or in a
/// merged worktree, and untouched since then (the latest of its last update, being marked done and the merge) for at
/// least `days`. One with a sub-session still running waits for it. None when `days` is 0.
pub fn due_for_archive(sessions: &[SessionRecord], days: f64, now_ms: i64) -> Vec<String> {
    if days <= 0.0 || !days.is_finite() {
        return Vec::new();
    }
    sessions
        .iter()
        .filter(|session| {
            if set(session.archived_at.as_ref()).is_some() || session.status != SessionStatus::Exited {
                return false;
            }
            let merged = session
                .worktree
                .as_ref()
                .and_then(|worktree| set(worktree.merged_at.as_ref()));
            let done = set(session.done_at.as_ref());
            if done.is_none() && merged.is_none() {
                return false;
            }
            let Some(touched) = [Some(session.updated_at.as_str()), done, merged]
                .into_iter()
                .flatten()
                .filter_map(date::parse)
                .max()
            else {
                return false;
            };
            #[allow(clippy::cast_precision_loss)]
            let idle = (now_ms - touched) as f64;
            idle >= days * DAY_MS
                && session_descendants(&session.id, sessions)
                    .into_iter()
                    .all(|below| set(below.archived_at.as_ref()).is_some() || below.status == SessionStatus::Exited)
        })
        .map(|session| session.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_protocol::data::SessionWorktreeRecord;

    const NOW: &str = "2026-11-29T12:00:00.000Z";

    fn session(id: &str, status: SessionStatus, updated: &str) -> SessionRecord {
        let mut record: SessionRecord = serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "program": "claude", "command": "claude", "cwd": "/r", "repoRoot": "/r",
            "status": status.as_str(), "createdAt": "2026-11-01T00:00:00.000Z", "updatedAt": updated,
        }))
        .unwrap();
        record.status = status;
        record
    }

    fn done(mut record: SessionRecord, at: &str) -> SessionRecord {
        record.done_at = Some(at.to_owned());
        record
    }

    fn merged(mut record: SessionRecord, at: &str) -> SessionRecord {
        let mut worktree = SessionWorktreeRecord::new(deckhand_protocol::data::SessionWorktreeMode::Managed);
        worktree.merged_at = Some(at.to_owned());
        record.worktree = Some(worktree);
        record
    }

    fn due(sessions: &[SessionRecord], days: f64) -> Vec<String> {
        due_for_archive(sessions, days, date::parse(NOW).unwrap())
    }

    #[test]
    fn exited_sessions_done_or_merged_a_week_ago_are_archived() {
        use SessionStatus::{Exited, Running};
        let old = "2026-11-20T00:00:00.000Z";
        let sessions = [
            done(session("done", Exited, old), old),
            merged(session("merged", Exited, old), old),
            // Only exited: it stays in exited until you archive it.
            session("exited", Exited, old),
            // Still running, though done.
            done(session("running", Running, old), old),
            // Marked done two days ago, exited long before.
            done(session("recent", Exited, old), "2026-11-27T00:00:00.000Z"),
            // Archived already.
            SessionRecord {
                archived_at: Some(old.to_owned()),
                ..done(session("archived", Exited, old), old)
            },
        ];
        assert_eq!(due(&sessions, 7.0), ["done", "merged"]);
        // Two days is enough for the recent one too; 0 turns it off.
        assert_eq!(due(&sessions, 2.0), ["done", "merged", "recent"]);
        assert!(due(&sessions, 0.0).is_empty());
    }

    #[test]
    fn a_session_waits_for_its_running_sub_sessions() {
        use SessionStatus::{Exited, Running};
        let old = "2026-11-01T00:00:00.000Z";
        let mut child = session("child", Running, old);
        child.parent_session_id = Some("parent".to_owned());
        let mut sessions = vec![done(session("parent", Exited, old), old), child];
        assert!(due(&sessions, 7.0).is_empty());
        sessions[1].status = Exited;
        assert_eq!(due(&sessions, 7.0), ["parent"]);
    }

    #[test]
    fn the_days_default_to_a_week() {
        assert_eq!(auto_archive_days(None), 7.0);
        assert_eq!(auto_archive_days(Some(0.0)), 0.0);
        assert_eq!(auto_archive_days(Some(14.0)), 14.0);
        assert_eq!(auto_archive_days(Some(-1.0)), 7.0);
    }
}
