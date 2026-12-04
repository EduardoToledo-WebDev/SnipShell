use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::models::SshConfigHost;

pub fn default_ssh_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".ssh")
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(rest)
    } else if raw == "~" {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()))
    } else {
        PathBuf::from(raw)
    }
}

/// Scans `~/.ssh/` for candidate private key files, excluding public keys and metadata files.
pub fn scan_private_keys(ssh_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(ssh_dir) else {
        return Vec::new();
    };

    let ignored = [
        "config",
        "known_hosts",
        "known_hosts.old",
        "authorized_keys",
        "authorized_keys2",
        ".DS_Store",
    ];

    let mut keys: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            if name.starts_with('.') || name.ends_with(".pub") || ignored.contains(&name) {
                return false;
            }
            true
        })
        .collect();

    keys.sort();
    keys
}

/// Returns `true` if the key permissions are strictly private (`mode & 0o077 == 0`).
pub fn is_key_permissions_safe(path: &Path) -> Result<bool, std::io::Error> {
    let meta = fs::metadata(path)?;
    let mode = meta.permissions().mode();
    Ok((mode & 0o077) == 0)
}

pub fn set_key_permissions_0600(path: &Path) -> Result<(), std::io::Error> {
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o600);
    fs::set_permissions(path, perms)
}

/// Lightweight parser for `~/.ssh/config`.
pub fn parse_ssh_config(path: &Path) -> Vec<SshConfigHost> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };

    let mut hosts = Vec::new();
    let mut current: Option<SshConfigHost> = None;

    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let val = parts.collect::<Vec<_>>().join(" ");
        if val.is_empty() {
            continue;
        }

        match key.to_lowercase().as_str() {
            "host" => {
                if let Some(prev) = current.take() {
                    if !prev.alias.contains('*') && !prev.alias.contains('?') {
                        hosts.push(prev);
                    }
                }
                let first_alias = val.split_whitespace().next().unwrap_or("").to_string();
                current = Some(SshConfigHost {
                    alias: first_alias,
                    hostname: None,
                    user: None,
                    port: 22,
                    identity_file: None,
                });
            }
            "hostname" => {
                if let Some(c) = current.as_mut() {
                    c.hostname = Some(val);
                }
            }
            "user" => {
                if let Some(c) = current.as_mut() {
                    c.user = Some(val);
                }
            }
            "port" => {
                if let Some(c) = current.as_mut() {
                    if let Ok(p) = val.parse::<u16>() {
                        c.port = p;
                    }
                }
            }
            "identityfile" => {
                if let Some(c) = current.as_mut() {
                    c.identity_file = Some(expand_tilde(&val).to_string_lossy().to_string());
                }
            }
            _ => {}
        }
    }

    if let Some(last) = current {
        if !last.alias.contains('*') && !last.alias.contains('?') {
            hosts.push(last);
        }
    }

    hosts
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_ssh_config_entries() {
        let dir = std::env::temp_dir().join("snip_core_ssh_test");
        let _ = fs::create_dir_all(&dir);
        let cfg = dir.join("config");
        let mut f = fs::File::create(&cfg).unwrap();
        writeln!(
            f,
            "Host *\n  ServerAliveInterval 60\n\nHost oci-arm\n  HostName 10.8.0.2\n  User ubuntu\n  Port 2222\n  IdentityFile ~/.ssh/oci.pem"
        )
        .unwrap();

        let parsed = parse_ssh_config(&cfg);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].alias, "oci-arm");
        assert_eq!(parsed[0].port, 2222);
        assert_eq!(parsed[0].destination(), "ubuntu@10.8.0.2");
        let _ = fs::remove_dir_all(&dir);
    }
}
