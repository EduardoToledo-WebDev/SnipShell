use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    Snippet,
    SshHost,
    Note,
}

impl EntryKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EntryKind::Snippet => "snippet",
            EntryKind::SshHost => "ssh_host",
            EntryKind::Note => "note",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "ssh_host" => EntryKind::SshHost,
            "note" => EntryKind::Note,
            _ => EntryKind::Snippet,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub kind: EntryKind,
    pub alias: String,
    pub title: String,
    pub payload: String,
    pub ssh_port: u16,
    pub ssh_key_path: Option<String>,
    pub ssh_extra_args: Option<String>,
    pub tags: String,
    pub use_count: i64,
    pub last_used_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewEntry {
    pub kind: EntryKind,
    pub alias: String,
    pub title: String,
    pub payload: String,
    pub ssh_port: u16,
    pub ssh_key_path: Option<String>,
    pub ssh_extra_args: Option<String>,
    pub tags: String,
}

#[derive(Debug, Clone)]
pub struct SshConfigHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: u16,
    pub identity_file: Option<String>,
}

impl SshConfigHost {
    pub fn destination(&self) -> String {
        let host = self.hostname.as_deref().unwrap_or(&self.alias);
        match &self.user {
            Some(u) if !u.is_empty() => format!("{u}@{host}"),
            _ => host.to_string(),
        }
    }
}
