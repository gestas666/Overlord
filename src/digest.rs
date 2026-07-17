//! One-screen mission digest — the context-sized brief agents get instead of
//! raw logs (orch-suite's digest-only context policy, ported).

use anyhow::Result;

use crate::store::Store;
use crate::util::{fmt_ago, now_ms};

pub fn render(store: &Store) -> Result<String> {
    let mut out = String::new();
    let goal = store.goal()?.unwrap_or_else(|| "(no goal set)".to_string());
    let mode = store.goal_mode()?;
    out.push_str(&format!("GOAL ({mode}): {goal}\n"));

    let c = store.task_counts()?;
    out.push_str(&format!(
        "TASKS  QUEUED {}  CLAIMED {}  REVIEW {}  DONE {}  CANCELLED {}\n",
        c.queued, c.claimed, c.review, c.done, c.cancelled
    ));

    let now = now_ms();
    out.push_str("AGENTS\n");
    for a in store.list_agents(false)? {
        if a.id == crate::herd::SUPERVISOR_ID {
            continue;
        }
        let seen = a.last_seen.unwrap_or(a.joined_at);
        out.push_str(&format!(
            "  {:<14} {:<12} seen {}\n",
            a.id,
            a.role,
            fmt_ago(seen, now)
        ));
    }

    out.push_str("OPEN TASKS\n");
    for t in store.list_tasks(None, None)? {
        if t.status == crate::store::TASK_DONE || t.status == crate::store::TASK_CANCELLED {
            continue;
        }
        out.push_str(&format!(
            "  {} [{}] {} → {}\n",
            t.id,
            t.status,
            t.title,
            t.assigned_to.as_deref().unwrap_or("-")
        ));
    }

    Ok(out.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn digest_renders_goal_counts_and_agents() {
        let dir = std::env::temp_dir().join(format!("drover-digest-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::store::Store::open(&dir.join("herd.db")).unwrap();
        store.set_goal("drover", "ship it").unwrap();
        store.set_goal_mode("plan").unwrap();
        // create_task requires an active created_by agent — register the
        // supervisor id so the call succeeds; render() skips it from AGENTS.
        store
            .register_agent_unique("drover", Some("drover"), None, None)
            .unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        store
            .create_task("drover", "worker-1", "build the thing", "…", 1)
            .unwrap();
        let out = super::render(&store).unwrap();
        assert!(out.contains("ship it"));
        assert!(out.contains("plan"));
        assert!(out.contains("QUEUED 1"));
        assert!(out.contains("worker-1"));
    }
}
