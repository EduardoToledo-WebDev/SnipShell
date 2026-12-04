use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use snip_core::db::DbHandle;
use snip_core::HistorySource;

use crate::config::ShellConfig;
use crate::shell::path::PathCache;

pub const BUILTIN_NAMES: &[&str] = &[
    "cd", "z", "export", "unset", "env", "history", "which", "exit", "clear", "ports", "snip",
];

pub fn is_builtin(name: &str) -> bool {
    BUILTIN_NAMES.contains(&name)
}

pub struct ShellState {
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub prev_cwd: Option<PathBuf>,
    pub last_exit: i32,
    pub history: Vec<String>,
    pub db: DbHandle,
    pub path_cache: PathCache,
    pub session_id: String,
    pub next_block_id: usize,
    pub config: ShellConfig,
}

impl ShellState {
    pub fn new() -> Self {
        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        let path_cache = PathCache::build(env.get("PATH").map(|s| s.as_str()));
        env.insert("PATH".into(), path_cache.joined_path());
        if !env.contains_key("TERM") {
            env.insert("TERM".into(), "xterm-256color".into());
        }

        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        env.insert("PWD".into(), cwd.to_string_lossy().to_string());

        let db = DbHandle::open_default();
        let mut history = db.recent_history(500);
        if history.is_empty() {
            history = Vec::new();
        }

        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let session_id = format!("s-{ts}-{}", std::process::id());

        Self {
            env,
            cwd,
            prev_cwd: None,
            last_exit: 0,
            history,
            db,
            path_cache,
            session_id,
            next_block_id: 1,
            config: ShellConfig::load(),
        }
    }

    pub fn refresh_path_cache(&mut self) {
        self.path_cache = PathCache::build(self.env.get("PATH").map(|s| s.as_str()));
        self.env.insert("PATH".into(), self.path_cache.joined_path());
    }

    pub fn is_valid_command(&self, cmd: &str) -> bool {
        if cmd.starts_with('@') || cmd.starts_with('!') {
            return true;
        }
        is_builtin(cmd) || self.path_cache.resolve(cmd).is_some()
    }

    pub fn push_history(&mut self, block_id: usize, command: &str, exit_code: Option<i32>, duration_ms: Option<u128>) {
        if !command.trim().is_empty() {
            if self.history.last().map(|s| s.as_str()) != Some(command) {
                self.history.push(command.to_string());
            }
            self.db.record_history(
                &self.session_id,
                block_id,
                command,
                &self.cwd.to_string_lossy(),
                exit_code,
                duration_ms,
            );
        }
    }
}

impl HistorySource for ShellState {
    fn last_command(&self) -> Option<String> {
        self.history
            .iter()
            .rev()
            .find(|c| !c.trim_start().starts_with("snip \"\""))
            .cloned()
    }
}
