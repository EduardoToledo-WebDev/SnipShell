pub mod cli_parser;
pub mod db;
pub mod models;
pub mod ssh_scan;
pub mod template;

pub trait HistorySource {
    fn last_command(&self) -> Option<String>;
}

pub fn derive_alias(payload: &str) -> String {
    let base = payload
        .split_whitespace()
        .next()
        .unwrap_or("snip")
        .rsplit('/')
        .next()
        .unwrap_or("snip");
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(16)
        .collect();
    if clean.is_empty() {
        "snip".into()
    } else {
        clean.to_lowercase()
    }
}
