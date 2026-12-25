use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use portable_pty::{native_pty_system, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use snip_core::db::DbHandle;
use snip_core::derive_alias;
use snip_core::models::{Entry, EntryKind, NewEntry};
use snip_core::ssh_scan::{
    default_ssh_dir, expand_tilde, is_key_permissions_safe, parse_ssh_config, scan_private_keys,
    set_key_permissions_0600,
};
use tauri::{AppHandle, Emitter, Manager, State};

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
}

#[derive(Clone)]
struct SshTarget {
    destination: String,
    port: u16,
    control_path: PathBuf,
}

struct AppState {
    db: Mutex<DbHandle>,
    ptys: Mutex<HashMap<usize, PtySession>>,
    ssh_tabs: Mutex<HashMap<usize, SshTarget>>,
    block_children: Mutex<HashMap<usize, u32>>,
    quitting: AtomicBool,
}

#[derive(Serialize, Clone)]
struct BlockOutputPayload {
    block_id: usize,
    line: String,
}

#[derive(Serialize, Clone)]
struct BlockDonePayload {
    block_id: usize,
    exit_code: i32,
    duration_ms: u128,
}

#[derive(Serialize, Clone)]
struct PtyOutputPayload {
    tab_id: usize,
    data: String,
}

#[derive(Serialize, Clone)]
struct PtyExitPayload {
    tab_id: usize,
    exit_code: i32,
}

#[derive(Serialize)]
struct DirEntryDto {
    name: String,
    path: String,
    is_dir: bool,
    is_hidden: bool,
}

#[derive(Serialize)]
struct StatusInfo {
    cwd_full: String,
    cwd_short: String,
    git_branch: Option<String>,
    git_dirty: bool,
    docker_up: usize,
    wireguard_active: bool,
}

#[derive(Serialize)]
struct SshHostDto {
    alias: String,
    destination: String,
    port: u16,
    key_path: Option<String>,
    key_safe: Option<bool>,
    extra_args: Option<String>,
    is_wireguard: bool,
    from_db: bool,
}

#[derive(Serialize)]
struct PortDto {
    port: String,
    proto: String,
    pid: String,
    process: String,
    address: String,
}

#[derive(Serialize)]
struct DockerContainerDto {
    id: String,
    short_id: String,
    name: String,
    image: String,
    status: String,
    state: String,
    ports: String,
    running_for: String,
}

#[derive(Serialize)]
struct ProcessDto {
    pid: String,
    cpu: String,
    mem: String,
    elapsed: String,
    command: String,
}

#[derive(Serialize)]
struct GitFileDto {
    status: String,
    path: String,
}

#[derive(Serialize)]
struct SystemMetricsDto {
    label: String,
}

#[derive(Serialize)]
struct InputEvalDto {
    status: String, // "valid" | "incomplete" | "invalid" | "sigil" | "empty"
    candidates: Vec<String>,
}

static RESOLVED_PATH: OnceLock<String> = OnceLock::new();

fn build_macos_path() -> String {
    RESOLVED_PATH
        .get_or_init(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            let mut dirs: Vec<String> = Vec::new();

            let mut push_dir = |d: String| {
                if !d.is_empty() && !dirs.iter().any(|x| x == &d) {
                    dirs.push(d);
                }
            };

            // 1. Read user's real interactive login zsh PATH (~/.zshrc, ~/.zprofile, nvm, etc.)
            if let Ok(out) = Command::new("/bin/zsh")
                .args(["-ilc", "printf '%s' \"$PATH\""])
                .env("HOME", &home)
                .stdin(Stdio::null())
                .output()
            {
                if out.status.success() {
                    let zsh_path = String::from_utf8_lossy(&out.stdout);
                    for part in zsh_path.trim().split(':') {
                        push_dir(part.to_string());
                    }
                }
            }

            // 2. Fallback & explicit standard macOS dev paths
            for p in [
                format!("{home}/.local/bin"),
                format!("{home}/.cargo/bin"),
                format!("{home}/Library/pnpm"),
                format!("{home}/.bun/bin"),
                format!("{home}/.volta/bin"),
                format!("{home}/.fnm/current/bin"),
                format!("{home}/.asdf/shims"),
                format!("{home}/.pyenv/shims"),
                "/opt/homebrew/bin".to_string(),
                "/opt/homebrew/sbin".to_string(),
                "/usr/local/bin".to_string(),
            ] {
                push_dir(p);
            }

            // Auto-detect nvm Node versions (~/.nvm/versions/node/*/bin)
            let nvm_nodes = PathBuf::from(&home).join(".nvm/versions/node");
            if let Ok(entries) = std::fs::read_dir(&nvm_nodes) {
                let mut versions: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path().join("bin"))
                    .filter(|p| p.is_dir())
                    .collect();
                versions.sort();
                versions.reverse();
                for v in versions {
                    push_dir(v.to_string_lossy().to_string());
                }
            }

            if let Ok(existing) = std::env::var("PATH") {
                for part in existing.split(':') {
                    push_dir(part.to_string());
                }
            }
            for sys in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
                push_dir(sys.to_string());
            }
            dirs.join(":")
        })
        .clone()
}

fn abbreviate_path(cwd: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let replaced = if !home.is_empty() && cwd.starts_with(&home) {
        format!("~{}", &cwd[home.len()..])
    } else {
        cwd.to_string()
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

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct AppSettings {
    theme_preset: String,
    accent_color: String,
    text_primary: String,
    text_secondary: String,
    surface_opacity: f32,
    font_family: String,
    terminal_font_size: u16,
    ui_font_size: u16,
    line_height: f32,
    high_contrast: bool,
    reduced_motion: bool,
    strong_focus_ring: bool,
    screen_reader_announcements: bool,
    language: String,
    background_image: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_preset: "macos-graphite".into(),
            accent_color: "#0a84ff".into(),
            text_primary: "#eceef2".into(),
            text_secondary: "#98a0ad".into(),
            surface_opacity: 0.84,
            font_family: "SF Mono".into(),
            terminal_font_size: 13,
            ui_font_size: 13,
            line_height: 1.48,
            high_contrast: false,
            reduced_motion: false,
            strong_focus_ring: false,
            screen_reader_announcements: true,
            language: "es".into(),
            background_image: None,
        }
    }
}

fn settings_file_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join(".config")
        .join("snipshell")
        .join("settings.json")
}

#[tauri::command]
fn get_settings() -> AppSettings {
    let path = settings_file_path();
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(parsed) = serde_json::from_str::<AppSettings>(&raw) {
            return parsed;
        }
    }
    AppSettings::default()
}

#[tauri::command]
fn save_settings(settings: AppSettings) -> Result<(), String> {
    let path = settings_file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Error creando ~/.config/snipshell: {e}"))?;
    }
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("Error guardando settings.json: {e}"))
}

#[tauri::command]
fn reset_settings() -> Result<AppSettings, String> {
    let defaults = AppSettings::default();
    save_settings(defaults.clone())?;
    Ok(defaults)
}

#[tauri::command]
fn get_initial_cwd() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}

#[tauri::command]
fn check_command_exists(cmd: String) -> bool {
    cmd_exists_sync(&cmd)
}

fn cmd_exists_sync(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with('@') || trimmed.starts_with('!') {
        return true;
    }
    if matches!(
        trimmed,
        "cd" | "z" | "export" | "unset" | "env" | "history" | "which" | "exit" | "clear" | "ports" | "snip"
    ) {
        return true;
    }
    if trimmed.contains('/') {
        return Path::new(trimmed).is_file();
    }
    for dir in build_macos_path().split(':') {
        if Path::new(dir).join(trimmed).is_file() {
            return true;
        }
    }
    false
}

#[tauri::command]
fn evaluate_input(input: String, cwd: String, state: State<'_, AppState>) -> InputEvalDto {
    let trimmed = input.trim_start();
    if trimmed.is_empty() {
        return InputEvalDto {
            status: "empty".into(),
            candidates: Vec::new(),
        };
    }

    let trailing_space = input.ends_with(' ');
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let first = parts.first().copied().unwrap_or("");

    // Status classification: valid / incomplete / invalid / sigil
    let unclosed_quotes =
        trimmed.matches('"').count() % 2 != 0 || trimmed.matches('\'').count() % 2 != 0;
    let dangling_op = trimmed.ends_with('|')
        || trimmed.ends_with("&&")
        || trimmed.ends_with("||")
        || trimmed.ends_with('>')
        || trimmed.ends_with('<');

    let needs_args = matches!(
        first,
        "cd" | "z" | "git" | "docker" | "ssh" | "psql" | "nginx" | "pnpm" | "cat" | "which"
    ) && parts.len() == 1;

    let status = if first.starts_with('@') || first.starts_with('!') {
        if first.len() <= 1 {
            "incomplete"
        } else {
            "sigil"
        }
    } else if !cmd_exists_sync(first) {
        "invalid"
    } else if unclosed_quotes || dangling_op || needs_args {
        "incomplete"
    } else {
        "valid"
    };

    // Candidates for Tab completion
    let mut candidates = Vec::new();
    let current_tok = if trailing_space {
        ""
    } else {
        parts.last().copied().unwrap_or("")
    };

    if parts.len() == 1 && !trailing_space {
        if let Some(alias_q) = first.strip_prefix('@') {
            if let Ok(db) = state.db.lock() {
                for e in db.list_entries(Some(EntryKind::SshHost), None) {
                    if e.alias.starts_with(alias_q) {
                        candidates.push(format!("@{}", e.alias));
                    }
                }
            }
            for h in parse_ssh_config(&default_ssh_dir().join("config")) {
                let sig = format!("@{}", h.alias);
                if h.alias.starts_with(alias_q) && !candidates.contains(&sig) {
                    candidates.push(sig);
                }
            }
        } else if let Some(alias_q) = first.strip_prefix('!') {
            if let Ok(db) = state.db.lock() {
                for e in db.list_entries(Some(EntryKind::Snippet), None) {
                    if e.alias.starts_with(alias_q) {
                        candidates.push(format!("!{}", e.alias));
                    }
                }
            }
        } else {
            let common = [
                "agy", "git", "docker", "pnpm", "ssh", "nginx", "psql", "cargo", "cd", "z",
                "ports", "snip", "ls", "cat", "grep", "find", "clear", "which", "history",
            ];
            for c in common {
                if c.starts_with(first) && c != first {
                    candidates.push(c.to_string());
                }
            }
        }
    } else {
        // Subcommands or file path completion
        let sub_list: &[&str] = if (parts.len() == 1 && trailing_space)
            || (parts.len() == 2 && !trailing_space)
        {
            match first {
                "git" => &[
                    "status", "diff", "log", "add", "commit", "push", "pull", "checkout",
                    "switch", "branch", "rebase", "stash",
                ],
                "docker" => &[
                    "ps", "compose", "exec", "logs", "build", "images", "run", "stop", "rm",
                ],
                "pnpm" => &["dev", "build", "install", "test", "lint", "tauri"],
                "snip" => &["list", "ssh", "run", "rm"],
                "nginx" => &["-t", "-s reload", "-T"],
                _ => &[],
            }
        } else {
            &[]
        };

        for sub in sub_list {
            if sub.starts_with(current_tok) && *sub != current_tok {
                candidates.push(sub.to_string());
            }
        }

        if candidates.is_empty() {
            let (dir_part, name_prefix) = match current_tok.rsplit_once('/') {
                Some((d, p)) => (
                    if d.is_empty() {
                        PathBuf::from("/")
                    } else if Path::new(d).is_absolute() {
                        PathBuf::from(d)
                    } else {
                        PathBuf::from(&cwd).join(d)
                    },
                    p,
                ),
                None => (PathBuf::from(&cwd), current_tok),
            };
            if let Ok(entries) = std::fs::read_dir(&dir_part) {
                for entry in entries.filter_map(|e| e.ok()).take(40) {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') && !name_prefix.starts_with('.') {
                        continue;
                    }
                    if name.starts_with(name_prefix) && name != name_prefix {
                        let suffix = if entry.path().is_dir() { "/" } else { "" };
                        let prefix_dir = current_tok
                            .rsplit_once('/')
                            .map(|(d, _)| format!("{d}/"))
                            .unwrap_or_default();
                        candidates.push(format!("{prefix_dir}{name}{suffix}"));
                    }
                }
                candidates.sort();
            }
        }
    }

    InputEvalDto {
        status: status.into(),
        candidates,
    }
}

#[tauri::command]
fn is_interactive_command(command: String) -> bool {
    let trimmed = command.trim();
    if trimmed.starts_with('@') {
        return true;
    }
    let parts = shlex::split(trimmed).unwrap_or_else(|| {
        trimmed.split_whitespace().map(|s| s.to_string()).collect()
    });
    let Some(prog) = parts.first() else {
        return false;
    };
    let base = Path::new(prog)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(prog);

    match base {
        "vim" | "nvim" | "vi" | "nano" | "ssh" | "psql" | "less" | "more" | "man" | "htop"
        | "top" | "agy" | "antigravity" | "claude" | "opencode" | "codex" | "aider" | "tmux"
        | "screen" | "sudo" => true,
        "docker" => {
            let sub = parts.get(1).map(|s| s.as_str()).unwrap_or("");
            matches!(sub, "exec" | "run" | "attach")
                && parts
                    .iter()
                    .any(|a| a == "-it" || a == "-ti" || a == "-i" || a == "-t")
        }
        "git" => {
            let sub = parts.get(1).map(|s| s.as_str()).unwrap_or("");
            (sub == "commit" && !parts.iter().any(|a| a == "-m" || a == "-F" || a == "--amend"))
                || (sub == "rebase" && parts.iter().any(|a| a == "-i" || a == "--interactive"))
                || (sub == "add" && parts.iter().any(|a| a == "-p" || a == "--patch"))
        }
        _ => false,
    }
}

#[tauri::command]
async fn get_status(cwd: String) -> StatusInfo {
    tauri::async_runtime::spawn_blocking(move || compute_status_sync(cwd))
        .await
        .unwrap_or(StatusInfo {
            cwd_full: String::new(),
            cwd_short: "~".into(),
            git_branch: None,
            git_dirty: false,
            docker_up: 0,
            wireguard_active: false,
        })
}

fn compute_status_sync(cwd: String) -> StatusInfo {
    let cwd_short = abbreviate_path(&cwd);
    let path_env = build_macos_path();

    let branch_out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(&cwd)
        .env("PATH", &path_env)
        .output();
    let git_branch = branch_out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let git_dirty = if git_branch.is_some() {
        Command::new("git")
            .args(["status", "--porcelain", "-uno"])
            .current_dir(&cwd)
            .env("PATH", &path_env)
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    } else {
        false
    };

    let docker_up = Command::new("docker")
        .args(["ps", "-q"])
        .env("PATH", &path_env)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0);

    let wireguard_active = Command::new("ifconfig")
        .output()
        .ok()
        .map(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            let mut in_utun = false;
            for line in text.lines() {
                if !line.starts_with('\t') && !line.starts_with(' ') {
                    in_utun = line.starts_with("utun");
                } else if in_utun && line.contains("inet ") {
                    return true;
                }
            }
            false
        })
        .unwrap_or(false);

    StatusInfo {
        cwd_full: cwd,
        cwd_short,
        git_branch,
        git_dirty,
        docker_up,
        wireguard_active,
    }
}

#[tauri::command]
fn resolve_cd(target: String, cwd: String, state: State<'_, AppState>) -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
    let dest = if target.trim().is_empty() || target.trim() == "~" {
        PathBuf::from(&home)
    } else if let Some(rest) = target.trim().strip_prefix("~/") {
        PathBuf::from(&home).join(rest)
    } else {
        let p = PathBuf::from(target.trim());
        if p.is_absolute() {
            p
        } else {
            PathBuf::from(&cwd).join(p)
        }
    };

    let canonical = std::fs::canonicalize(&dest).map_err(|e| format!("cd: {}: {e}", dest.display()))?;
    if !canonical.is_dir() {
        return Err(format!("cd: {} no es un directorio", canonical.display()));
    }
    let s = canonical.to_string_lossy().to_string();
    if let Ok(db) = state.db.lock() {
        db.record_dir_visit(&s);
    }
    Ok(s)
}

#[tauri::command]
fn resolve_z(fragment: String, cwd: String, state: State<'_, AppState>) -> Result<String, String> {
    if fragment.trim().is_empty() {
        return resolve_cd("~".into(), cwd, state);
    }
    let direct = PathBuf::from(fragment.trim());
    if direct.is_dir() {
        return resolve_cd(fragment, cwd, state);
    }
    let db = state.db.lock().map_err(|_| "DB lock error".to_string())?;
    let found = db
        .query_z(fragment.trim())
        .ok_or_else(|| format!("z: sin coincidencia para '{fragment}'"))?;
    db.record_dir_visit(&found);
    Ok(found)
}

#[tauri::command]
fn run_block_command(
    app: AppHandle,
    block_id: usize,
    command: String,
    cwd: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let path_env = build_macos_path();
    if let Ok(db) = state.db.lock() {
        db.record_history("gui", block_id, &command, &cwd, None, None);
    }

    let app_handle = app.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut cmd = Command::new("/bin/zsh");
        cmd.args(["-c", &command])
            .current_dir(&cwd)
            .env("PATH", &path_env)
            .env("CLICOLOR_FORCE", "1")
            .env("FORCE_COLOR", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);

        let Ok(mut child) = cmd.spawn() else {
            let _ = app_handle.emit(
                "block-output",
                BlockOutputPayload {
                    block_id,
                    line: "Error al iniciar proceso".into(),
                },
            );
            let _ = app_handle.emit(
                "block-done",
                BlockDonePayload {
                    block_id,
                    exit_code: 127,
                    duration_ms: 0,
                },
            );
            return;
        };

        let pid = child.id();
        if let Ok(mut map) = app_handle.state::<AppState>().block_children.lock() {
            map.insert(block_id, pid);
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let app_err = app_handle.clone();
        let err_thread = std::thread::spawn(move || {
            if let Some(se) = stderr {
                for line in BufReader::new(se).lines().map_while(Result::ok) {
                    let _ = app_err.emit("block-output", BlockOutputPayload { block_id, line });
                }
            }
        });

        if let Some(so) = stdout {
            for line in BufReader::new(so).lines().map_while(Result::ok) {
                let _ = app_handle.emit("block-output", BlockOutputPayload { block_id, line });
            }
        }
        let _ = err_thread.join();

        let exit_code = child.wait().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
        if let Ok(mut map) = app_handle.state::<AppState>().block_children.lock() {
            map.remove(&block_id);
        }

        let _ = app_handle.emit(
            "block-done",
            BlockDonePayload {
                block_id,
                exit_code,
                duration_ms: start.elapsed().as_millis(),
            },
        );
    });

    Ok(())
}

fn kill_process_group(sig: &str, pid: u32) {
    let pgid = format!("-{pid}");
    let ok = Command::new("kill")
        .args([sig, &pgid])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        let _ = Command::new("kill")
            .args([sig, &pid.to_string()])
            .status();
    }
}

#[tauri::command]
fn kill_block_command(block_id: usize, state: State<'_, AppState>) {
    if let Ok(map) = state.block_children.lock() {
        if let Some(&pid) = map.get(&block_id) {
            kill_process_group("-INT", pid);
        }
    }
}

fn run_ssh_control_cmd(target: &SshTarget, remote_cmd: &str) -> Result<String, String> {
    let output = Command::new("ssh")
        .args([
            "-S",
            &target.control_path.to_string_lossy(),
            "-o",
            "ControlMaster=no",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=3",
            "-p",
            &target.port.to_string(),
            &target.destination,
            remote_cmd,
        ])
        .output()
        .map_err(|e| format!("Error ejecutando ssh control: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "Sesión SSH aún autenticando o desconectada".into()
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn get_ssh_target(tab_id: Option<usize>, state: &State<'_, AppState>) -> Option<SshTarget> {
    let tid = tab_id?;
    state.ssh_tabs.lock().ok().and_then(|m| m.get(&tid).cloned())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn truncate_utf8_prefix(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(e) if e.error_len().is_none() => {
            // Cut cleanly before an incomplete trailing multibyte character
            String::from_utf8_lossy(&bytes[..e.valid_up_to()]).to_string()
        }
        Err(_) => String::from_utf8_lossy(bytes).to_string(),
    }
}

#[tauri::command]
async fn read_file_text(
    path: String,
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(target) = ssh_target {
            let q = shell_quote(&path);
            let out = run_ssh_control_cmd(&target, &format!("head -c 524288 {q}"))?;
            return Ok(out);
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("No se pudo leer '{path}': {e}"))?;
        let slice = &bytes[..bytes.len().min(524_288)];
        Ok(truncate_utf8_prefix(slice))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_git_status_files(cwd: String) -> Result<Vec<GitFileDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let out = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&cwd)
            .env("PATH", build_macos_path())
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut files = Vec::new();
        for line in text.lines().take(40) {
            let (Some(raw_status), Some(raw_path)) = (line.get(..2), line.get(3..)) else {
                continue;
            };
            let status = raw_status.trim().to_string();
            let path = raw_path.trim().to_string();
            files.push(GitFileDto { status, path });
        }
        Ok(files)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn ssh_ping_latency(
    tab_id: usize,
    state: State<'_, AppState>,
) -> Result<Option<u64>, String> {
    let Some(target) = get_ssh_target(Some(tab_id), &state) else {
        return Ok(None);
    };
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let start = Instant::now();
        let ok = run_ssh_control_cmd(&target, "true").is_ok();
        if ok {
            Some(start.elapsed().as_millis() as u64)
        } else {
            None
        }
    })
    .await
    .unwrap_or(None))
}

#[tauri::command]
async fn get_system_metrics(
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<SystemMetricsDto, String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    Ok(tauri::async_runtime::spawn_blocking(move || {
        if let Some(target) = ssh_target {
            let out = run_ssh_control_cmd(
                &target,
                "awk '{print $1}' /proc/loadavg 2>/dev/null; free -m 2>/dev/null | awk '/Mem:/ {printf \"%.1fG\", $3/1024}'",
            )
            .unwrap_or_default();
            let mut lines = out.lines();
            let load = lines.next().unwrap_or("").trim();
            let mem = lines.next().unwrap_or("").trim();
            let label = match (load.is_empty(), mem.is_empty()) {
                (false, false) => format!("{load} · {mem}"),
                (false, true) => load.to_string(),
                (true, false) => mem.to_string(),
                _ => String::new(),
            };
            return SystemMetricsDto { label };
        }

        // Local macOS: CPU sum from ps + active memory from vm_stat
        let cpu_out = Command::new("ps").args(["-A", "-o", "%cpu"]).output().ok();
        let cpu_sum: f64 = cpu_out
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .skip(1)
                    .filter_map(|l| l.trim().parse::<f64>().ok())
                    .sum()
            })
            .unwrap_or(0.0);
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(4.0);
        let cpu_pct = (cpu_sum / cores).min(100.0).round() as u32;

        let vm_out = Command::new("vm_stat").output().ok();
        let mut used_gb = 0.0f64;
        if let Some(vo) = vm_out {
            let txt = String::from_utf8_lossy(&vo.stdout);
            let mut page_size = 16384.0f64;
            let mut active = 0.0f64;
            let mut wired = 0.0f64;
            let mut compressed = 0.0f64;
            for line in txt.lines() {
                if line.contains("page size of") {
                    if let Some(num) = line.split("of ").nth(1).and_then(|s| s.split(' ').next()) {
                        page_size = num.parse::<f64>().unwrap_or(16384.0);
                    }
                } else if line.starts_with("Pages active:") {
                    active = line.split(':').nth(1).and_then(|s| s.trim().trim_end_matches('.').parse().ok()).unwrap_or(0.0);
                } else if line.starts_with("Pages wired down:") {
                    wired = line.split(':').nth(1).and_then(|s| s.trim().trim_end_matches('.').parse().ok()).unwrap_or(0.0);
                } else if line.starts_with("Pages occupied by compressor:") {
                    compressed = line.split(':').nth(1).and_then(|s| s.trim().trim_end_matches('.').parse().ok()).unwrap_or(0.0);
                }
            }
            used_gb = ((active + wired + compressed) * page_size) / (1024.0 * 1024.0 * 1024.0);
        }

        SystemMetricsDto {
            label: if used_gb > 0.1 {
                format!("{cpu_pct}% · {used_gb:.1}G")
            } else {
                format!("{cpu_pct}%")
            },
        }
    })
    .await
    .unwrap_or(SystemMetricsDto { label: String::new() }))
}

#[tauri::command]
async fn list_dir_entries(
    path: String,
    show_hidden: bool,
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<DirEntryDto>, String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(target) = ssh_target {
            let ls_flag = if show_hidden { "-1pA" } else { "-1p" };
            let target_dir = if path == "~" || path.is_empty() {
                "~".to_string()
            } else {
                shell_quote(&path)
            };
            let cmd = format!("cd {target_dir} && pwd && ls {ls_flag}");
            let out = run_ssh_control_cmd(&target, &cmd)?;
            let mut lines = out.lines();
            let resolved_pwd = lines.next().unwrap_or(&path).trim().to_string();
            let mut items = Vec::new();
            for raw in lines {
                let name = raw.trim();
                if name.is_empty() || name == "./" || name == "../" {
                    continue;
                }
                let is_dir = name.ends_with('/');
                let clean_name = name.trim_end_matches('/').to_string();
                let is_hidden = clean_name.starts_with('.');
                let full_path = if resolved_pwd == "/" {
                    format!("/{clean_name}")
                } else {
                    format!("{resolved_pwd}/{clean_name}")
                };
                items.push(DirEntryDto {
                    name: clean_name,
                    path: full_path,
                    is_dir,
                    is_hidden,
                });
            }
            items.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            return Ok(items);
        }

        let dir = Path::new(&path);
        let read = std::fs::read_dir(dir).map_err(|e| format!("{e}"))?;
        let mut items = Vec::new();
        for entry in read.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_hidden = name.starts_with('.');
            if !show_hidden && is_hidden {
                continue;
            }
            let p = entry.path();
            let is_dir = p.is_dir();
            items.push(DirEntryDto {
                name,
                path: p.to_string_lossy().to_string(),
                is_dir,
                is_hidden,
            });
        }
        items.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(items)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn ssh_connect_direct(
    tab_id: usize,
    destination: String,
    port: u16,
    key_path: Option<String>,
    extra_args: Option<String>,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let ssh_dir = default_ssh_dir();
    let _ = std::fs::create_dir_all(&ssh_dir);
    let control_path = ssh_dir.join(format!("cm-snipshell-{tab_id}-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&control_path);

    let cp_str = control_path.to_string_lossy().to_string();
    let dest_clone = destination.clone();
    let ok = tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = Command::new("ssh");
        cmd.args([
            "-M",
            "-N",
            "-f",
            "-S",
            &cp_str,
            "-o",
            "ControlPersist=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=5",
            "-p",
            &port.to_string(),
        ]);
        if let Some(ref k) = key_path {
            if !k.trim().is_empty() {
                cmd.args(["-i", k]);
            }
        }
        if let Some(ref extra) = extra_args {
            if let Some(parts) = shlex::split(extra) {
                cmd.args(parts);
            }
        }
        cmd.arg(&dest_clone);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    })
    .await
    .unwrap_or(false);

    if ok {
        if let Ok(mut guard) = state.ssh_tabs.lock() {
            guard.insert(
                tab_id,
                SshTarget {
                    destination,
                    port,
                    control_path,
                },
            );
        }
    }
    Ok(ok)
}

#[tauri::command]
async fn ssh_check_ready(tab_id: usize, state: State<'_, AppState>) -> Result<bool, String> {
    let Some(target) = get_ssh_target(Some(tab_id), &state) else {
        return Ok(false);
    };
    Ok(tauri::async_runtime::spawn_blocking(move || {
        Command::new("ssh")
            .args([
                "-S",
                &target.control_path.to_string_lossy(),
                "-O",
                "check",
                "-p",
                &target.port.to_string(),
                &target.destination,
            ])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false))
}

#[tauri::command]
async fn close_tab_cleanup(
    tab_id: usize,
    running_block_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if let Some(bid) = running_block_id {
        if let Ok(mut map) = state.block_children.lock() {
            if let Some(pid) = map.remove(&bid) {
                kill_process_group("-TERM", pid);
            }
        }
    }
    if let Ok(mut ptys) = state.ptys.lock() {
        ptys.remove(&tab_id);
    }
    ssh_disconnect(tab_id, state).await
}

#[tauri::command]
async fn cleanup_all_sessions(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(mut map) = state.block_children.lock() {
        for (_, pid) in map.drain() {
            kill_process_group("-TERM", pid);
        }
    }
    if let Ok(mut ptys) = state.ptys.lock() {
        ptys.clear();
    }
    let targets: Vec<SshTarget> = state
        .ssh_tabs
        .lock()
        .ok()
        .map(|mut m| m.drain().map(|(_, t)| t).collect())
        .unwrap_or_default();
    if !targets.is_empty() {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            for t in targets {
                let _ = Command::new("ssh")
                    .args([
                        "-S",
                        &t.control_path.to_string_lossy(),
                        "-O",
                        "exit",
                        "-p",
                        &t.port.to_string(),
                        &t.destination,
                    ])
                    .output();
                let _ = std::fs::remove_file(&t.control_path);
            }
        })
        .await;
    }
    Ok(())
}

#[tauri::command]
async fn ssh_disconnect(tab_id: usize, state: State<'_, AppState>) -> Result<(), String> {
    let target = state
        .ssh_tabs
        .lock()
        .ok()
        .and_then(|mut m| m.remove(&tab_id));
    if let Ok(mut ptys) = state.ptys.lock() {
        ptys.remove(&tab_id);
    }
    if let Some(t) = target {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = Command::new("ssh")
                .args([
                    "-S",
                    &t.control_path.to_string_lossy(),
                    "-O",
                    "exit",
                    "-p",
                    &t.port.to_string(),
                    &t.destination,
                ])
                .output();
            let _ = std::fs::remove_file(&t.control_path);
        })
        .await;
    }
    Ok(())
}

#[tauri::command]
async fn resolve_remote_cd(
    tab_id: usize,
    target: String,
    remote_cwd: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let ssh_target = get_ssh_target(Some(tab_id), &state)
        .ok_or_else(|| "No hay sesión SSH activa".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = if remote_cwd == "~" || remote_cwd.is_empty() {
            "~".to_string()
        } else {
            shell_quote(&remote_cwd)
        };
        let dest = if target.trim().is_empty() || target.trim() == "~" {
            "~".to_string()
        } else {
            shell_quote(target.trim())
        };
        let cmd = format!("cd {base} && cd {dest} && pwd");
        let out = run_ssh_control_cmd(&ssh_target, &cmd)?;
        Ok(out.trim().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn run_remote_block_command(
    app: AppHandle,
    tab_id: usize,
    block_id: usize,
    command: String,
    remote_cwd: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ssh_target = get_ssh_target(Some(tab_id), &state)
        .ok_or_else(|| "No hay sesión SSH activa".to_string())?;

    let app_handle = app.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        let base = if remote_cwd == "~" || remote_cwd.is_empty() {
            "~".to_string()
        } else {
            shell_quote(&remote_cwd)
        };
        let remote_cmd = format!("cd {base} && {command}");

        let mut cmd = Command::new("ssh");
        cmd.args([
            "-S",
            &ssh_target.control_path.to_string_lossy(),
            "-o",
            "ControlMaster=no",
            "-o",
            "BatchMode=yes",
            "-p",
            &ssh_target.port.to_string(),
            &ssh_target.destination,
            &remote_cmd,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let Ok(mut child) = cmd.spawn() else {
            let _ = app_handle.emit(
                "block-output",
                BlockOutputPayload {
                    block_id,
                    line: "Error al iniciar comando remoto".into(),
                },
            );
            let _ = app_handle.emit(
                "block-done",
                BlockDonePayload {
                    block_id,
                    exit_code: 127,
                    duration_ms: 0,
                },
            );
            return;
        };

        let pid = child.id();
        if let Ok(mut map) = app_handle.state::<AppState>().block_children.lock() {
            map.insert(block_id, pid);
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let app_err = app_handle.clone();
        let err_thread = std::thread::spawn(move || {
            if let Some(se) = stderr {
                for line in BufReader::new(se).lines().map_while(Result::ok) {
                    let _ = app_err.emit("block-output", BlockOutputPayload { block_id, line });
                }
            }
        });

        if let Some(so) = stdout {
            for line in BufReader::new(so).lines().map_while(Result::ok) {
                let _ = app_handle.emit("block-output", BlockOutputPayload { block_id, line });
            }
        }
        let _ = err_thread.join();

        let exit_code = child.wait().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
        if let Ok(mut map) = app_handle.state::<AppState>().block_children.lock() {
            map.remove(&block_id);
        }

        let _ = app_handle.emit(
            "block-done",
            BlockDonePayload {
                block_id,
                exit_code,
                duration_ms: start.elapsed().as_millis(),
            },
        );
    });

    Ok(())
}

#[tauri::command]
fn run_remote_interactive_pty(
    app: AppHandle,
    tab_id: usize,
    command: String,
    remote_cwd: String,
    cwd: String,
    cols: u16,
    rows: u16,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ssh_target = get_ssh_target(Some(tab_id), &state)
        .ok_or_else(|| "No hay sesión SSH activa".to_string())?;
    let base = if remote_cwd == "~" || remote_cwd.is_empty() {
        "~".to_string()
    } else {
        shell_quote(&remote_cwd)
    };
    let remote_cmd = format!("cd {base} && {command}");
    let full_cmd = format!(
        "ssh -t -S {} -o ControlMaster=no -p {} {} {}",
        shell_quote(&ssh_target.control_path.to_string_lossy()),
        ssh_target.port,
        shell_quote(&ssh_target.destination),
        shell_quote(&remote_cmd)
    );
    pty_start_inner(app, tab_id, full_cmd, cwd, cols, rows, state, false)
}

#[tauri::command]
fn ssh_pty_start(
    app: AppHandle,
    tab_id: usize,
    destination: String,
    port: u16,
    key_path: Option<String>,
    extra_args: Option<String>,
    cwd: String,
    cols: u16,
    rows: u16,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ssh_dir = default_ssh_dir();
    let _ = std::fs::create_dir_all(&ssh_dir);
    let control_path = ssh_dir.join(format!("cm-snipshell-{tab_id}-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&control_path);

    let mut args = vec![
        "-o".to_string(),
        "ControlMaster=auto".to_string(),
        "-o".to_string(),
        format!("ControlPath={}", control_path.to_string_lossy()),
        "-o".to_string(),
        "ControlPersist=no".to_string(),
        "-p".to_string(),
        port.to_string(),
    ];
    if let Some(ref k) = key_path {
        if !k.trim().is_empty() {
            args.push("-i".to_string());
            args.push(k.clone());
        }
    }
    if let Some(ref extra) = extra_args {
        if let Some(parts) = shlex::split(extra) {
            args.extend(parts);
        }
    }
    args.push(destination.clone());

    if let Ok(mut guard) = state.ssh_tabs.lock() {
        guard.insert(
            tab_id,
            SshTarget {
                destination,
                port,
                control_path,
            },
        );
    }

    let quoted_args: Vec<String> = args.iter().map(|a| shell_quote(a)).collect();
    let full_cmd = format!("ssh {}", quoted_args.join(" "));
    pty_start_inner(app, tab_id, full_cmd, cwd, cols, rows, state, true)
}

#[tauri::command]
fn pty_start(
    app: AppHandle,
    tab_id: usize,
    command: String,
    cwd: String,
    cols: u16,
    rows: u16,
    state: State<'_, AppState>,
) -> Result<(), String> {
    pty_start_inner(app, tab_id, command, cwd, cols, rows, state, false)
}

fn pty_start_inner(
    app: AppHandle,
    tab_id: usize,
    command: String,
    cwd: String,
    cols: u16,
    rows: u16,
    state: State<'_, AppState>,
    is_master_ssh: bool,
) -> Result<(), String> {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: rows.max(10),
            cols: cols.max(40),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("openpty error: {e}"))?;

    let mut cmd = portable_pty::CommandBuilder::new("/bin/zsh");
    cmd.args(["-c", &command]);
    cmd.cwd(&cwd);
    cmd.env("PATH", build_macos_path());
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("LANG", "en_US.UTF-8");
    cmd.env("LC_ALL", "en_US.UTF-8");

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("spawn PTY error: {e}"))?;
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("reader error: {e}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("writer error: {e}"))?;

    {
        let mut guard = state.ptys.lock().map_err(|_| "PTY lock error".to_string())?;
        guard.insert(
            tab_id,
            PtySession {
                master: pair.master,
                writer,
            },
        );
    }

    let app_read = app.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => {
                    if !pending.is_empty() {
                        let s = String::from_utf8_lossy(&pending).to_string();
                        let _ = app_read.emit("pty-output", PtyOutputPayload { tab_id, data: s });
                    }
                    break;
                }
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    match std::str::from_utf8(&pending) {
                        Ok(valid) => {
                            let s = valid.to_string();
                            pending.clear();
                            let _ = app_read.emit("pty-output", PtyOutputPayload { tab_id, data: s });
                        }
                        Err(e) => {
                            let valid_up_to = e.valid_up_to();
                            if valid_up_to > 0 {
                                let valid_str =
                                    unsafe { std::str::from_utf8_unchecked(&pending[..valid_up_to]) }
                                        .to_string();
                                let _ = app_read
                                    .emit("pty-output", PtyOutputPayload { tab_id, data: valid_str });
                            }
                            if let Some(err_len) = e.error_len() {
                                // Truly invalid byte sequence: emit replacement and advance
                                let _ = app_read.emit(
                                    "pty-output",
                                    PtyOutputPayload {
                                        tab_id,
                                        data: "\u{FFFD}".to_string(),
                                    },
                                );
                                pending.drain(..valid_up_to + err_len);
                            } else {
                                // Incomplete trailing UTF-8 sequence: keep in `pending` until next read
                                pending.drain(..valid_up_to);
                            }
                        }
                    }
                }
            }
        }
    });

    let app_wait = app;
    std::thread::spawn(move || {
        let exit_code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(0);
        if let Ok(mut guard) = app_wait.state::<AppState>().ptys.lock() {
            guard.remove(&tab_id);
        }
        if is_master_ssh {
            if let Ok(mut ssh_guard) = app_wait.state::<AppState>().ssh_tabs.lock() {
                if let Some(removed) = ssh_guard.remove(&tab_id) {
                    let _ = std::fs::remove_file(&removed.control_path);
                }
            }
        }
        let _ = app_wait.emit("pty-exit", PtyExitPayload { tab_id, exit_code });
    });

    Ok(())
}

#[tauri::command]
fn pty_write(tab_id: usize, data: String, state: State<'_, AppState>) {
    if let Ok(mut guard) = state.ptys.lock() {
        if let Some(sess) = guard.get_mut(&tab_id) {
            let _ = sess.writer.write_all(data.as_bytes());
            let _ = sess.writer.flush();
        }
    }
}

#[tauri::command]
fn pty_resize(tab_id: usize, cols: u16, rows: u16, state: State<'_, AppState>) {
    if let Ok(guard) = state.ptys.lock() {
        if let Some(sess) = guard.get(&tab_id) {
            let _ = sess.master.resize(PtySize {
                rows: rows.max(10),
                cols: cols.max(40),
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }
}

#[tauri::command]
fn list_frequent_dirs(state: State<'_, AppState>) -> Vec<String> {
    let Ok(db) = state.db.lock() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for cand in ["/", "a", "e", "i", "o", "u", "p", "d"] {
        if let Some(p) = db.query_z(cand) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

#[tauri::command]
fn list_snippets(state: State<'_, AppState>) -> Vec<Entry> {
    state
        .db
        .lock()
        .map(|db| db.list_entries(None, None))
        .unwrap_or_default()
}

#[tauri::command]
fn save_snippet(
    alias: Option<String>,
    old_alias: Option<String>,
    payload: String,
    tags: String,
    is_ssh: bool,
    key_path: Option<String>,
    port: Option<u16>,
    extra_args: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let db = state.db.lock().map_err(|_| "DB lock error".to_string())?;
    let final_alias = alias
        .filter(|a| !a.trim().is_empty())
        .unwrap_or_else(|| derive_alias(&payload));
    if let Some(prev) = old_alias.filter(|p| !p.is_empty() && p != &final_alias) {
        let _ = db.delete_by_alias(&prev);
    }
    let kind = if is_ssh {
        EntryKind::SshHost
    } else {
        EntryKind::Snippet
    };
    let entry = NewEntry {
        kind,
        alias: final_alias.clone(),
        title: String::new(),
        payload,
        ssh_port: port.unwrap_or(22),
        ssh_key_path: key_path
            .filter(|k| !k.trim().is_empty())
            .map(|k| expand_tilde(k.trim()).to_string_lossy().to_string()),
        ssh_extra_args: extra_args.filter(|e| !e.trim().is_empty()),
        tags,
    };
    db.save_entry(&entry, true)?;
    Ok(final_alias)
}

#[tauri::command]
fn delete_snippet(alias: String, state: State<'_, AppState>) -> Result<bool, String> {
    let db = state.db.lock().map_err(|_| "DB lock error".to_string())?;
    db.delete_by_alias(&alias)
}

#[tauri::command]
fn list_ssh_hosts(wireguard_active: bool, state: State<'_, AppState>) -> Vec<SshHostDto> {
    let mut out = Vec::new();
    let mut seen = Vec::new();

    if let Ok(db) = state.db.lock() {
        for e in db.list_entries(Some(EntryKind::SshHost), None) {
            let key_safe = e
                .ssh_key_path
                .as_ref()
                .and_then(|k| is_key_permissions_safe(Path::new(k)).ok());
            let is_wg = e.tags.contains("wireguard")
                || e.payload.contains("10.")
                || e.payload.contains("172.16.");
            seen.push(e.alias.clone());
            out.push(SshHostDto {
                alias: e.alias,
                destination: e.payload,
                port: e.ssh_port,
                key_path: e.ssh_key_path,
                key_safe,
                extra_args: e.ssh_extra_args,
                is_wireguard: is_wg,
                from_db: true,
            });
        }
    }

    for h in parse_ssh_config(&default_ssh_dir().join("config")) {
        if !seen.contains(&h.alias) {
            let dest = h.destination();
            let key_safe = h
                .identity_file
                .as_ref()
                .and_then(|k| is_key_permissions_safe(Path::new(k)).ok());
            let is_wg = dest.contains("10.") || h.alias.contains("wg");
            out.push(SshHostDto {
                alias: h.alias,
                destination: dest,
                port: h.port,
                key_path: h.identity_file,
                key_safe,
                extra_args: None,
                is_wireguard: is_wg,
                from_db: false,
            });
        }
    }

    if wireguard_active {
        out.sort_by(|a, b| b.is_wireguard.cmp(&a.is_wireguard));
    }
    out
}

#[tauri::command]
fn list_ssh_keys() -> Vec<String> {
    let mut keys: Vec<String> = scan_private_keys(&default_ssh_dir())
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();

    // Also detect .pem / .key files in ~/Downloads for convenience
    if let Ok(home) = std::env::var("HOME") {
        let dl = PathBuf::from(home).join("Downloads");
        if let Ok(entries) = std::fs::read_dir(dl) {
            for e in entries.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.is_file() {
                    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
                    if matches!(ext, "pem" | "key") {
                        let s = p.to_string_lossy().to_string();
                        if !keys.contains(&s) {
                            keys.push(s);
                        }
                    }
                }
            }
        }
    }
    keys
}

#[tauri::command]
fn fix_ssh_key_perms(path: String) -> Result<(), String> {
    set_key_permissions_0600(Path::new(&path)).map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_docker_containers(
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<DockerContainerDto>, String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    tauri::async_runtime::spawn_blocking(move || {
        let stdout_str = if let Some(target) = ssh_target {
            run_ssh_control_cmd(
                &target,
                "docker ps -a --no-trunc --format '{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}\t{{.State}}\t{{.Ports}}\t{{.RunningFor}}'",
            )?
        } else {
            let path_env = build_macos_path();
            let output = Command::new("docker")
                .args([
                    "ps",
                    "-a",
                    "--no-trunc",
                    "--format",
                    "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}\t{{.State}}\t{{.Ports}}\t{{.RunningFor}}",
                ])
                .env("PATH", &path_env)
                .output()
                .map_err(|e| format!("Docker no disponible: {e}"))?;

            if !output.status.success() {
                let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    "Docker daemon no está corriendo".into()
                } else {
                    err
                });
            }
            String::from_utf8_lossy(&output.stdout).to_string()
        };

        let mut out = Vec::new();
        for line in stdout_str.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 7 {
                continue;
            }
            let full_id = cols[0].to_string();
            let short_id = full_id.chars().take(12).collect();
            out.push(DockerContainerDto {
                id: full_id,
                short_id,
                name: cols[1].to_string(),
                image: cols[2].to_string(),
                status: cols[3].to_string(),
                state: cols[4].to_string(),
                ports: cols[5].to_string(),
                running_for: cols[6].to_string(),
            });
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn docker_action(
    id: String,
    action: String,
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    tauri::async_runtime::spawn_blocking(move || {
        if !matches!(action.as_str(), "start" | "stop" | "restart") {
            return Err("Acción Docker inválida".into());
        }
        if let Some(target) = ssh_target {
            let cmd = format!("docker {} {}", action, shell_quote(&id));
            run_ssh_control_cmd(&target, &cmd)?;
            return Ok(());
        }
        let out = Command::new("docker")
            .args([&action, &id])
            .env("PATH", build_macos_path())
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_processes(
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<ProcessDto>, String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let text = if let Some(target) = ssh_target {
            run_ssh_control_cmd(
                &target,
                "(ps -Ao pid,pcpu,pmem,etime,comm --sort=-pcpu 2>/dev/null || ps -Ao pid,pcpu,pmem,etime,comm -r) | head -n 81",
            )
            .unwrap_or_default()
        } else {
            let Ok(out) = Command::new("ps")
                .args(["-Ao", "pid,pcpu,pmem,etime,comm", "-r"])
                .output()
            else {
                return Vec::new();
            };
            String::from_utf8_lossy(&out.stdout).to_string()
        };

        let mut rows = Vec::new();
        for line in text.lines().skip(1).take(80) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 5 {
                continue;
            }
            let command = cols[4..].join(" ");
            let short_cmd = Path::new(&command)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&command)
                .to_string();
            rows.push(ProcessDto {
                pid: cols[0].to_string(),
                cpu: cols[1].to_string(),
                mem: cols[2].to_string(),
                elapsed: cols[3].to_string(),
                command: short_cmd,
            });
        }
        rows
    })
    .await
    .unwrap_or_default())
}

#[tauri::command]
async fn list_ports(
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<PortDto>, String> {
    let ssh_target = get_ssh_target(tab_id, &state);
    Ok(tauri::async_runtime::spawn_blocking(move || {
        if let Some(target) = ssh_target {
            let text = run_ssh_control_cmd(&target, "ss -tulnp 2>/dev/null || lsof -iTCP -sTCP:LISTEN -n -P 2>/dev/null")
                .unwrap_or_default();
            if text.trim_start().starts_with("Netid") {
                let mut rows = Vec::new();
                for line in text.lines().skip(1) {
                    let cols: Vec<&str> = line.split_whitespace().collect();
                    if cols.len() < 5 {
                        continue;
                    }
                    let proto = cols[0].to_uppercase();
                    let local = cols[4];
                    let (address, port) = match local.rsplit_once(':') {
                        Some((a, p)) => (a.to_string(), p.to_string()),
                        None => ("*".to_string(), local.to_string()),
                    };
                    let proc_col = cols.get(6).copied().unwrap_or("");
                    let process = proc_col
                        .split('"')
                        .nth(1)
                        .unwrap_or("-")
                        .to_string();
                    let pid = proc_col
                        .split("pid=")
                        .nth(1)
                        .and_then(|s| s.split(',').next())
                        .unwrap_or("-")
                        .to_string();
                    rows.push(PortDto {
                        port,
                        proto,
                        pid,
                        process,
                        address,
                    });
                }
                if !rows.is_empty() {
                    return rows;
                }
            }
            return parse_lsof_output(&text);
        }
        list_ports_sync()
    })
    .await
    .unwrap_or_default())
}

fn parse_lsof_output(text: &str) -> Vec<PortDto> {
    let mut rows = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let (address, port) = match cols[8].rsplit_once(':') {
            Some((a, p)) => (a.to_string(), p.to_string()),
            None => ("*".to_string(), cols[8].to_string()),
        };
        rows.push(PortDto {
            port,
            proto: cols[7].to_string(),
            pid: cols[1].to_string(),
            process: cols[0].to_string(),
            address,
        });
    }
    rows
}

fn list_ports_sync() -> Vec<PortDto> {
    let Ok(output) = Command::new("lsof")
        .args(["-iTCP", "-sTCP:LISTEN", "-n", "-P"])
        .output()
    else {
        return Vec::new();
    };
    parse_lsof_output(&String::from_utf8_lossy(&output.stdout))
}

#[tauri::command]
async fn kill_port_pid(
    pid: String,
    force: bool,
    tab_id: Option<usize>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let parsed_pid = pid
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| format!("PID inválido: '{pid}'"))?;
    let pid_str = parsed_pid.to_string();
    let ssh_target = get_ssh_target(tab_id, &state);
    tauri::async_runtime::spawn_blocking(move || {
        let sig = if force { "-9" } else { "-15" };
        if let Some(target) = ssh_target {
            let cmd = format!("kill {sig} {pid_str}");
            run_ssh_control_cmd(&target, &cmd)?;
            return Ok(());
        }
        let status = Command::new("kill")
            .args([sig, &pid_str])
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("No se pudo terminar PID {pid_str}"))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

fn cleanup_all_sessions_sync(app_handle: &AppHandle) {
    let state = app_handle.state::<AppState>();
    if let Ok(mut map) = state.block_children.lock() {
        for (_, pid) in map.drain() {
            kill_process_group("-TERM", pid);
        }
    }
    if let Ok(mut ptys) = state.ptys.lock() {
        ptys.clear();
    }
    let targets: Vec<SshTarget> = state
        .ssh_tabs
        .lock()
        .ok()
        .map(|mut m| m.drain().map(|(_, t)| t).collect())
        .unwrap_or_default();
    for t in targets {
        let _ = Command::new("ssh")
            .args([
                "-S",
                &t.control_path.to_string_lossy(),
                "-O",
                "exit",
                "-p",
                &t.port.to_string(),
                &t.destination,
            ])
            .output();
        let _ = std::fs::remove_file(&t.control_path);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .manage(AppState {
            db: Mutex::new(DbHandle::open_default()),
            ptys: Mutex::new(HashMap::new()),
            ssh_tabs: Mutex::new(HashMap::new()),
            block_children: Mutex::new(HashMap::new()),
            quitting: AtomicBool::new(false),
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let quitting = window
                    .app_handle()
                    .state::<AppState>()
                    .quitting
                    .load(Ordering::SeqCst);
                if !quitting {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            reset_settings,
            get_initial_cwd,
            check_command_exists,
            evaluate_input,
            is_interactive_command,
            get_status,
            resolve_cd,
            resolve_z,
            list_dir_entries,
            read_file_text,
            get_git_status_files,
            ssh_ping_latency,
            get_system_metrics,
            run_block_command,
            kill_block_command,
            ssh_connect_direct,
            ssh_check_ready,
            ssh_disconnect,
            close_tab_cleanup,
            cleanup_all_sessions,
            resolve_remote_cd,
            run_remote_block_command,
            run_remote_interactive_pty,
            ssh_pty_start,
            pty_start,
            pty_write,
            pty_resize,
            list_snippets,
            list_frequent_dirs,
            save_snippet,
            delete_snippet,
            list_ssh_hosts,
            list_ssh_keys,
            fix_ssh_key_perms,
            list_docker_containers,
            docker_action,
            list_processes,
            list_ports,
            kill_port_pid,
        ])
        .build(tauri::generate_context!())
        .expect("error while building SnipShell");

    app.run(|app_handle, event| match event {
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows,
            ..
        } => {
            if !has_visible_windows {
                if let Some(win) = app_handle.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
        }
        tauri::RunEvent::ExitRequested { .. } => {
            app_handle
                .state::<AppState>()
                .quitting
                .store(true, Ordering::SeqCst);
            cleanup_all_sessions_sync(app_handle);
        }
        tauri::RunEvent::Exit => {
            cleanup_all_sessions_sync(app_handle);
        }
        _ => {}
    });
}
