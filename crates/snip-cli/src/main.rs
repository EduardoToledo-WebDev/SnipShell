use std::collections::HashMap;
use std::process::Command;

use snip_core::cli_parser::{parse_snip_args, SaveFlags, SnipAction, SnipSubcommand};
use snip_core::db::DbHandle;
use snip_core::derive_alias;
use snip_core::models::{EntryKind, NewEntry};
use snip_core::ssh_scan::expand_tilde;
use snip_core::template::{extract_placeholders, render_template};

fn read_last_shell_history() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    for hist_file in [".zsh_history", ".bash_history"] {
        let path = std::path::PathBuf::from(&home).join(hist_file);
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Some(last) = content.lines().rev().find(|l| !l.trim().is_empty()) {
                let cleaned = if let Some((_, cmd)) = last.split_once(';') {
                    if last.starts_with(": ") { cmd } else { last }
                } else {
                    last
                };
                if !cleaned.trim_start().starts_with("snip ") {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

fn save_payload(db: &DbHandle, payload: String, flags: SaveFlags) {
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

    match db.save_entry(&entry, flags.force) {
        Ok(()) => println!("Guardado [{}] '{}'", kind.as_str(), alias),
        Err(e) => eprintln!("Error: {e}"),
    }
}

fn main() {
    let action = match parse_snip_args(std::env::args_os()) {
        Ok(a) => a,
        Err(e) => {
            let _ = e.print();
            std::process::exit(e.exit_code());
        }
    };

    let db = DbHandle::open_default();
    if let Some(reason) = &db.degraded_reason {
        eprintln!("[warn] {reason}");
    }

    match action {
        SnipAction::QuickSave { payload, flags } => save_payload(&db, payload, flags),
        SnipAction::SaveFromHistory(flags) => match read_last_shell_history() {
            Some(cmd) => save_payload(&db, cmd, flags),
            None => eprintln!("No se pudo recuperar el último comando del historial."),
        },
        SnipAction::InteractiveSearch { ssh_only, tag } => {
            let kind = if ssh_only { Some(EntryKind::SshHost) } else { None };
            let items = db.list_entries(kind, tag.as_deref());
            if items.is_empty() {
                println!("Sin registros aún. Usa: snip \"<comando>\" -a <alias>");
            } else {
                for e in items {
                    println!(
                        "{:<14} [{}]  {}  ({})",
                        e.alias,
                        e.kind.as_str(),
                        e.payload,
                        e.tags
                    );
                }
            }
        }
        SnipAction::Subcommand(sub) => match sub {
            SnipSubcommand::List { tag, .. } => {
                for e in db.list_entries(None, tag.as_deref()) {
                    println!("{:<14} [{}]  {}", e.alias, e.kind.as_str(), e.payload);
                }
            }
            SnipSubcommand::Rm { alias } => match db.delete_by_alias(&alias) {
                Ok(true) => println!("Eliminado '{alias}'"),
                Ok(false) => eprintln!("No existe '{alias}'"),
                Err(e) => eprintln!("Error: {e}"),
            },
            SnipSubcommand::Run { alias, params } => {
                let Some(entry) = db.get_by_alias(&alias) else {
                    eprintln!("Alias '{alias}' no encontrado.");
                    std::process::exit(1);
                };
                let mut map = HashMap::new();
                for p in params {
                    if let Some((k, v)) = p.split_once('=') {
                        map.insert(k.to_string(), v.to_string());
                    }
                }
                for var in extract_placeholders(&entry.payload) {
                    if !map.contains_key(&var.name) {
                        eprint!("Valor para '{}' [{}]: ", var.name, var.default.as_deref().unwrap_or(""));
                        let mut buf = String::new();
                        let _ = std::io::stdin().read_line(&mut buf);
                        let v = buf.trim().to_string();
                        if !v.is_empty() {
                            map.insert(var.name, v);
                        }
                    }
                }
                match render_template(&entry.payload, &map) {
                    Ok(cmd) => {
                        db.mark_entry_used(&alias);
                        let status = Command::new("sh").arg("-c").arg(&cmd).status();
                        std::process::exit(status.map(|s| s.code().unwrap_or(1)).unwrap_or(1));
                    }
                    Err(e) => {
                        eprintln!("Error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            SnipSubcommand::Ssh { alias, .. } => {
                if let Some(a) = alias {
                    if let Some(e) = db.get_by_alias(&a) {
                        let mut cmd = Command::new("ssh");
                        cmd.args(["-p", &e.ssh_port.to_string()]);
                        if let Some(k) = &e.ssh_key_path {
                            cmd.args(["-i", k]);
                        }
                        cmd.arg(&e.payload);
                        let _ = cmd.status();
                    } else {
                        eprintln!("Host '{a}' no encontrado.");
                    }
                } else {
                    for e in db.list_entries(Some(EntryKind::SshHost), None) {
                        println!("{:<14} -> {} (port {})", e.alias, e.payload, e.ssh_port);
                    }
                }
            }
        },
    }
}
