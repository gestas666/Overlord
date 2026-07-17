//! One consistent read of the herd per refresh. The TUI only re-queries when
//! `PRAGMA data_version` moves — animation frames render from this snapshot.

use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::personas::Persona;
use crate::store::{AgentRecord, EventRecord, MessageRecord, Store, TaskCounts, TaskRecord};
use crate::util::now_ms;

pub struct Snapshot {
    pub now: i64,
    pub goal: Option<String>,
    pub goal_set_at: i64,
    pub goal_done_at: Option<i64>,
    pub goal_summary: Option<String>,
    pub agents: Vec<AgentRecord>,
    pub unread: HashMap<String, i64>,
    pub tasks: Vec<TaskRecord>,
    pub counts: TaskCounts,
    pub throughput: Vec<u64>,
    pub messages: Vec<MessageRecord>,
    pub events: Vec<EventRecord>,
    pub done_by_agent: HashMap<String, i64>,
    pub avg_delivery_ms: Option<f64>,
    pub personas: BTreeMap<String, Persona>,
}

impl Snapshot {
    pub fn load(store: &Store, workspace: &Path) -> Result<Self> {
        let goal_done_at = store
            .get_meta("goal_done_at")?
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v > 0);
        Ok(Self {
            now: now_ms(),
            goal: store.goal()?,
            goal_set_at: store
                .get_meta("goal_set_at")?
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            goal_done_at,
            goal_summary: store.get_meta("goal_summary")?,
            agents: store.list_agents(false)?,
            unread: store.unread_counts()?.into_iter().collect(),
            tasks: store.list_tasks(None, None)?,
            counts: store.task_counts()?,
            throughput: store.throughput(2_000, 60)?,
            messages: store.recent_messages(200)?,
            events: store.recent_events(40)?,
            done_by_agent: store.completed_by_agent()?.into_iter().collect(),
            avg_delivery_ms: store.avg_delivery_ms()?,
            personas: crate::personas::load(workspace),
        })
    }

    pub fn role_of(&self, agent_id: &str) -> String {
        self.agents
            .iter()
            .find(|a| a.id == agent_id)
            .map(|a| a.role.clone())
            .unwrap_or_else(|| "?".to_string())
    }

    pub fn persona_of(&self, role: &str) -> String {
        crate::personas::resolve_name(&self.personas, role)
    }
}
