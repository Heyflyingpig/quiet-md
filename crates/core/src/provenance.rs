//! Who is writing: the app, the `quiet` CLI on its own or inside an agent
//! (Claude Code, Codex …), an MCP client, a script, a sync, or a program we
//! cannot name. Each process says once who it is (`set_actor`). Nothing here is
//! threaded through `Store`'s methods: the library asks `actor()` when it
//! writes; `writers` notes who wrote each file.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    /// Quiet itself, a person typing.
    #[default]
    App,
    /// The `quiet` command line tool (possibly inside an agent: see `Actor::name`).
    Cli,
    /// An MCP client through `quiet mcp`.
    Mcp,
    /// A `quiet run` script.
    Script,
    /// Cloud or GitHub sync bringing another device's change.
    Sync,
    /// A file changed on disk by a program we cannot name.
    External,
}

impl ActorKind {
    /// Not a person in Quiet.
    pub fn is_agent(self) -> bool { matches!(self, ActorKind::Cli | ActorKind::Mcp | ActorKind::Script | ActorKind::External) }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    /// Who it is, as a person would say it: "Claude Code", "Codex", "Cursor",
    /// a device's name for the app or a sync; empty when unknown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// More to tell it apart, e.g. the MCP client's version or the script's first line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Actor {
    pub fn new(kind: ActorKind, name: impl Into<String>) -> Actor { Actor { kind, name: name.into(), detail: None } }
    pub fn app() -> Actor { Actor::new(ActorKind::App, crate::store::device().name) }
    pub fn external() -> Actor { Actor::new(ActorKind::External, "") }

    /// The `quiet` CLI, named after the agent it runs in when the environment
    /// says (`QUIET_ACTOR` first: an agent or script that names itself).
    pub fn cli(kind: ActorKind) -> Actor {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let name = env("QUIET_ACTOR").or_else(|| agent_from_env(&|k| env(k)).map(str::to_string)).unwrap_or_default();
        Actor::new(kind, name)
    }

    /// Who wrote, as the bar of a merged change names them: the agent's name, 「命令行」
    /// when the CLI runs on its own (the app words these in the interface's language).
    pub fn writer_name(&self) -> String {
        match self.kind {
            ActorKind::App => "你".into(),
            _ if !self.name.is_empty() => self.name.clone(),
            ActorKind::Cli | ActorKind::Script => "命令行".into(),
            ActorKind::Mcp => "MCP".into(),
            ActorKind::Sync => "同步".into(),
            ActorKind::External => "其他程序".into(),
        }
    }
}

/// Which agent a process runs in, from the variables each sets for the tools
/// it starts. Order matters only where two could both be present.
pub fn agent_from_env(get: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    const KNOWN: &[(&str, &str)] = &[
        ("CLAUDECODE", "Claude Code"), ("CLAUDE_CODE_ENTRYPOINT", "Claude Code"),
        ("CODEX_SANDBOX", "Codex"), ("CODEX_HOME", "Codex"), ("CODEX_MANAGED_BY_NPM", "Codex"),
        ("CURSOR_TRACE_ID", "Cursor"), ("CURSOR_AGENT", "Cursor"),
        ("GEMINI_CLI", "Gemini CLI"),
        ("WINDSURF_SESSION_ID", "Windsurf"),
        ("AIDER_MODEL", "Aider"),
        ("OPENCODE", "opencode"),
        ("GOOSE_PROVIDER", "Goose"),
        ("CLINE_TASK_ID", "Cline"),
        ("ZED_TERM", "Zed"),
    ];
    KNOWN.iter().find(|(k, _)| get(k).is_some()).map(|(_, n)| *n)
}

static ACTOR: Mutex<Option<Actor>> = Mutex::new(None);

/// This process's actor from now on (the CLI and MCP say so at start; the app
/// is `Actor::app()` without saying).
pub fn set_actor(actor: Actor) { *ACTOR.lock().unwrap() = Some(actor); }

thread_local! { static HERE: std::cell::RefCell<Option<Actor>> = const { std::cell::RefCell::new(None) }; }

/// Who writes now: this thread's (`as_actor`), else the process's.
pub fn actor() -> Actor { HERE.with(|h| h.borrow().clone()).unwrap_or_else(|| ACTOR.lock().unwrap().clone().unwrap_or_else(Actor::app)) }

/// Run `f` as `actor` on this thread (an MCP client's call, a test).
pub fn as_actor<R>(actor: Actor, f: impl FnOnce() -> R) -> R {
    let before = HERE.with(|h| h.replace(Some(actor)));
    struct Back(Option<Option<Actor>>);
    impl Drop for Back { fn drop(&mut self) { let b = self.0.take().flatten(); HERE.with(|h| *h.borrow_mut() = b) } }
    let _back = Back(Some(before));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_told_apart_by_their_environment() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(agent_from_env(&env(&[("CLAUDECODE", "1")])), Some("Claude Code"));
        assert_eq!(agent_from_env(&env(&[("CODEX_SANDBOX", "seatbelt")])), Some("Codex"));
        assert_eq!(agent_from_env(&env(&[("CURSOR_TRACE_ID", "x")])), Some("Cursor"));
        assert_eq!(agent_from_env(&env(&[("HOME", "/h")])), None);
        assert!(ActorKind::Cli.is_agent() && ActorKind::External.is_agent() && !ActorKind::App.is_agent() && !ActorKind::Sync.is_agent());
        assert_eq!(Actor::new(ActorKind::Cli, "Codex").writer_name(), "Codex");
        assert_eq!(Actor::new(ActorKind::Cli, "").writer_name(), "命令行");
    }
}
