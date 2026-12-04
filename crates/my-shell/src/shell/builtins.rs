use std::collections::HashMap;
use std::path::PathBuf;

use snip_core::cli_parser::{parse_snip_args, SaveFlags, SnipAction, SnipSubcommand};
use snip_core::derive_alias;
use snip_core::models::{EntryKind, NewEntry};
use snip_core::ssh_scan::expand_tilde;
use snip_core::template::{extract_placeholders, render_template};
use snip_core::HistorySource;

use crate::shell::state::ShellState;

#[derive(Debug, Clone)]
pub enum BuiltinEffect {
    Output { stdout: String, exit_code: i32 },
    Exit,
    ClearBlocks,
    OpenSnipOverlay { ssh_only: bool, tag: Option<String> },
    OpenSshOverlay,
    OpenPortsOverlay,
    RunCommand(String),
    RunSshAlias { alias: String, extra_args: Vec<String> },
}

pub fn run_builtin(
    program: &str,
    args: &[String],
    state: &mut ShellState,
) -> BuiltinEffect {
    match program {
        "exit" => BuiltinEffect::Exit,
        "clear" => BuiltinEffect::ClearBlocks,
        "cd" => builtin_cd(args.first().map(|s| s.as_str()), state),
        "z" => builtin_z(args, state),
        "export" => builtin_export(args, state),
        "unset" => builtin_unset(args, state),
        "env" => {
            let mut out = String::new();
            for (k, v) in &state.env {
                out.push_str(&format!("{k}={v}\n"));
            }
            BuiltinEffect::Output {
                stdout: out,
                exit_code: 0,
            }
        }
        "history" => {
            let mut out = String::new();
            for (i, cmd) in state.history.iter().enumerate() {
                out.push_str(&format!("{:>4}  {cmd}\n", i + 1));
            }
            BuiltinEffect::Output {
                stdout: out,
                exit_code: 0,
            }
        }
        "which" => {
            let mut out = String::new();
            let mut code = 0;
            for arg in args {
                if crate::shell::state::is_builtin(arg) {
                    out.push_str(&format!("{arg}: shell built-in command\n"));
                } else if let Some(p) = state.path_cache.resolve(arg) {
                    out.push_str(&format!("{}\n", p.display()));
                } else {
                    out.push_str(&format!("{arg} not found\n"));
                    code = 1;
                }
            }
            BuiltinEffect::Output {
                stdout: out,
                exit_code: code,
            }
        }
        "ports" => BuiltinEffect::OpenPortsOverlay,
        "snip" => builtin_snip(args, state),
        _ => BuiltinEffect::Output {
            stdout: format!("Builtin desconocido: {program}\n"),
            exit_code: 127,
        },
    }
}

fn change_dir_to(target: PathBuf, state: &mut ShellState) -> BuiltinEffect {
    let canonical = std::fs::canonicalize(&target).unwrap_or(target);
    match std::env::set_current_dir(&canonical) {
        Ok(()) => {
            state.prev_cwd = Some(state.cwd.clone());
            state.cwd = canonical.clone();
            let cwd_str = canonical.to_string_lossy().to_string();
            state.env.insert("PWD".into(), cwd_str.clone());
            if let Some(prev) = &state.prev_cwd {
                state
                    .env
                    .insert("OLDPWD".into(), prev.to_string_lossy().to_string());
            }
            state.db.record_dir_visit(&cwd_str);
            BuiltinEffect::Output {
                stdout: String::new(),
                exit_code: 0,
            }
        }
        Err(e) => BuiltinEffect::Output {
            stdout: format!("cd: {}: {e}\n", canonical.display()),
            exit_code: 1,
        },
    }
}

fn builtin_cd(arg: Option<&str>, state: &mut ShellState) -> BuiltinEffect {
    let target = match arg {
        None | Some("~") => PathBuf::from(state.env.get("HOME").cloned().unwrap_or_else(|| "/".into())),
        Some("-") => match &state.prev_cwd {
            Some(p) => p.clone(),
            None => {
                return BuiltinEffect::Output {
                    stdout: "cd: OLDPWD no definido\n".into(),
                    exit_code: 1,
                }
            }
        },
        Some(raw) => {
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                p
            } else {
                state.cwd.join(p)
            }
        }
    };
    change_dir_to(target, state)
}

fn builtin_z(args: &[String], state: &mut ShellState) -> BuiltinEffect {
    if args.is_empty() {
        return builtin_cd(None, state);
    }
    let query = args.join(" ");
    let direct = PathBuf::from(&query);
    if direct.is_dir() {
        return change_dir_to(direct, state);
    }
    if let Some(best) = state.db.query_z(&query) {
        change_dir_to(PathBuf::from(best), state)
    } else {
        BuiltinEffect::Output {
            stdout: format!("z: sin coincidencia para '{query}'\n"),
            exit_code: 1,
        }
    }
}

fn builtin_export(args: &[String], state: &mut ShellState) -> BuiltinEffect {
    if args.is_empty() {
        return run_builtin("env", &[], state);
    }
    for arg in args {
        if let Some((k, v)) = arg.split_once('=') {
            state.env.insert(k.to_string(), v.to_string());
            if k == "PATH" {
                state.refresh_path_cache();
            }
        }
    }
    BuiltinEffect::Output {
        stdout: String::new(),
        exit_code: 0,
    }
}

fn builtin_unset(args: &[String], state: &mut ShellState) -> BuiltinEffect {
    for arg in args {
        state.env.remove(arg);
        if arg == "PATH" {
            state.refresh_path_cache();
        }
    }
    BuiltinEffect::Output {
        stdout: String::new(),
        exit_code: 0,
    }
}

fn save_snip_payload(state: &ShellState, payload: String, flags: SaveFlags) -> BuiltinEffect {
    let is_ssh = flags.ssh
        || payload.trim_start().starts_with("ssh ")
        || (payload.contains('@') && !payload.contains(' '));
    let kind = if flags.note {
        EntryKind::Note
    } else if is_ssh {
        EntryKind::SshHost
    } else {
        EntryKind::Snippet
    };

    let alias = flags.alias.unwrap_or_else(|| derive_alias(&payload));
    let key_path = flags
        .key
        .map(|k| expand_tilde(&k).to_string_lossy().to_string());

    let entry = NewEntry {
        kind,
        alias: alias.clone(),
        title: flags.desc.unwrap_or_default(),
        payload,
        ssh_port: flags.port,
        ssh_key_path: key_path,
        ssh_extra_args: flags.extra,
        tags: flags.tags.join(","),
    };

    match state.db.save_entry(&entry, flags.force) {
        Ok(()) => BuiltinEffect::Output {
            stdout: format!("✓ Guardado [{}] '{}'\n", kind.as_str(), alias),
            exit_code: 0,
        },
        Err(e) => BuiltinEffect::Output {
            stdout: format!("Error: {e}\n"),
            exit_code: 1,
        },
    }
}

fn builtin_snip(args: &[String], state: &mut ShellState) -> BuiltinEffect {
    let mut full_args = vec!["snip".to_string()];
    full_args.extend(args.iter().cloned());

    let action = match parse_snip_args(full_args) {
        Ok(a) => a,
        Err(e) => {
            return BuiltinEffect::Output {
                stdout: format!("{e}\n"),
                exit_code: if e.use_stderr() { 2 } else { 0 },
            };
        }
    };

    match action {
        SnipAction::InteractiveSearch { ssh_only, tag } => {
            BuiltinEffect::OpenSnipOverlay { ssh_only, tag }
        }
        SnipAction::SaveFromHistory(flags) => match state.last_command() {
            Some(cmd) => save_snip_payload(state, cmd, flags),
            None => BuiltinEffect::Output {
                stdout: "snip: no hay comando previo en memoria\n".into(),
                exit_code: 1,
            },
        },
        SnipAction::QuickSave { payload, flags } => save_snip_payload(state, payload, flags),
        SnipAction::Subcommand(sub) => match sub {
            SnipSubcommand::List { tag, .. } => {
                let items = state.db.list_entries(None, tag.as_deref());
                let mut out = String::new();
                for e in items {
                    out.push_str(&format!(
                        "{:<14} [{}]  {}  ({})\n",
                        e.alias,
                        e.kind.as_str(),
                        e.payload,
                        e.tags
                    ));
                }
                if out.is_empty() {
                    out.push_str("Sin registros en Snipnote. Usa: snip \"<cmd>\" -a <alias>\n");
                }
                BuiltinEffect::Output {
                    stdout: out,
                    exit_code: 0,
                }
            }
            SnipSubcommand::Rm { alias } => match state.db.delete_by_alias(&alias) {
                Ok(true) => BuiltinEffect::Output {
                    stdout: format!("Eliminado '{alias}'\n"),
                    exit_code: 0,
                },
                Ok(false) => BuiltinEffect::Output {
                    stdout: format!("No existe '{alias}'\n"),
                    exit_code: 1,
                },
                Err(e) => BuiltinEffect::Output {
                    stdout: format!("Error: {e}\n"),
                    exit_code: 1,
                },
            },
            SnipSubcommand::Ssh { alias, .. } => {
                if let Some(a) = alias {
                    BuiltinEffect::RunSshAlias {
                        alias: a,
                        extra_args: Vec::new(),
                    }
                } else {
                    BuiltinEffect::OpenSshOverlay
                }
            }
            SnipSubcommand::Run { alias, params } => {
                let Some(entry) = state.db.get_by_alias(&alias) else {
                    return BuiltinEffect::Output {
                        stdout: format!("Alias '{alias}' no encontrado\n"),
                        exit_code: 1,
                    };
                };
                let mut map = HashMap::new();
                for p in params {
                    if let Some((k, v)) = p.split_once('=') {
                        map.insert(k.to_string(), v.to_string());
                    }
                }
                if !extract_placeholders(&entry.payload).is_empty() && map.is_empty() {
                    return BuiltinEffect::OpenSnipOverlay {
                        ssh_only: false,
                        tag: None,
                    };
                }
                match render_template(&entry.payload, &map) {
                    Ok(cmd) => {
                        state.db.mark_entry_used(&alias);
                        BuiltinEffect::RunCommand(cmd)
                    }
                    Err(e) => BuiltinEffect::Output {
                        stdout: format!("Error: {e}\n"),
                        exit_code: 1,
                    },
                }
            }
        },
    }
}
