use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellConfig {
    #[serde(default = "default_collapse_lines")]
    pub auto_collapse_lines: usize,
    #[serde(default)]
    pub extra_interactive_cmds: Vec<String>,
}

fn default_collapse_lines() -> usize {
    40
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            auto_collapse_lines: default_collapse_lines(),
            extra_interactive_cmds: Vec::new(),
        }
    }
}

impl ShellConfig {
    pub fn load() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let path = PathBuf::from(home)
            .join(".config")
            .join("myshell")
            .join("config.toml");
        if let Ok(content) = std::fs::read_to_string(path) {
            toml::from_str(&content).unwrap_or_default()
        } else {
            Self::default()
        }
    }
}
