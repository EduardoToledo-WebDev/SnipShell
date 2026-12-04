use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;

#[derive(Debug, Clone, Default)]
pub struct PromptStatus {
    pub cwd_short: String,
    pub git_branch: Option<String>,
    pub git_dirty: bool,
    pub wireguard_active: bool,
    pub docker_up: usize,
}

pub fn abbreviate_path(cwd: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let raw = cwd.to_string_lossy().to_string();
    let replaced = if !home.is_empty() && raw.starts_with(&home) {
        format!("~{}", &raw[home.len()..])
    } else {
        raw
    };
    let parts: Vec<&str> = replaced.split('/').collect();
    if parts.len() <= 4 {
        return replaced;
    }
    let mut out = String::new();
    for (idx, part) in parts.iter().enumerate() {
        if idx == 0 {
            out.push_str(part);
        } else if idx + 2 >= parts.len() {
            out.push('/');
            out.push_str(part);
        } else if let Some(first) = part.chars().next() {
            out.push('/');
            out.push(first);
        }
    }
    out
}

pub fn spawn_prompt_worker(
    rx_req: mpsc::Receiver<PathBuf>,
    tx_res: mpsc::Sender<PromptStatus>,
) {
    std::thread::spawn(move || {
        while let Ok(mut cwd) = rx_req.recv() {
            // Drain queued requests to only compute the latest cwd
            while let Ok(newer) = rx_req.try_recv() {
                cwd = newer;
            }

            let status = compute_status(&cwd);
            let _ = tx_res.send(status);
        }
    });
}

fn compute_status(cwd: &Path) -> PromptStatus {
    let cwd_short = abbreviate_path(cwd);
    let (git_branch, git_dirty) = check_git(cwd);
    let wireguard_active = check_wireguard_utun();
    let docker_up = check_docker_running();

    PromptStatus {
        cwd_short,
        git_branch,
        git_dirty,
        wireguard_active,
        docker_up,
    }
}

fn check_git(cwd: &Path) -> (Option<String>, bool) {
    let branch_out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(cwd)
        .output();
    let Ok(b) = branch_out else {
        return (None, false);
    };
    if !b.status.success() {
        return (None, false);
    }
    let branch = String::from_utf8_lossy(&b.stdout).trim().to_string();
    if branch.is_empty() {
        return (None, false);
    }

    let dirty = Command::new("git")
        .args(["status", "--porcelain", "-uno"])
        .current_dir(cwd)
        .output()
        .map(|o| !o.stdout.is_empty())
        .unwrap_or(false);

    (Some(branch), dirty)
}

fn check_wireguard_utun() -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("ifconfig").output() {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut in_utun = false;
            for line in text.lines() {
                if !line.starts_with('\t') && !line.starts_with(' ') {
                    in_utun = line.starts_with("utun");
                } else if in_utun && line.contains("inet ") {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

fn check_docker_running() -> usize {
    Command::new("docker")
        .args(["ps", "-q"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0)
}
