use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use snip_core::db::DbHandle;
use snip_core::models::{Entry, EntryKind};
use snip_core::ssh_scan::{
    default_ssh_dir, is_key_permissions_safe, parse_ssh_config, scan_private_keys,
    set_key_permissions_0600,
};
use snip_core::template::{extract_placeholders, render_template, TemplateVar};

#[derive(Debug, Clone)]
pub struct PortRow {
    pub port: String,
    pub proto: String,
    pub pid: String,
    pub process: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub struct SshItem {
    pub alias: String,
    pub destination: String,
    pub port: u16,
    pub key_path: Option<String>,
    pub extra_args: Option<String>,
    pub is_wireguard: bool,
    pub from_db: bool,
}

#[derive(Debug, Clone)]
pub enum ActiveOverlay {
    Snip(SnipOverlayState),
    Ssh(SshOverlayState),
    Ports(PortsOverlayState),
}

#[derive(Debug, Clone)]
pub struct SnipOverlayState {
    pub query: String,
    pub entries: Vec<Entry>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub filling_vars: Option<VarFillState>,
}

#[derive(Debug, Clone)]
pub struct VarFillState {
    pub alias: String,
    pub payload: String,
    pub vars: Vec<TemplateVar>,
    pub current_idx: usize,
    pub current_input: String,
    pub values: HashMap<String, String>,
    pub execute_immediately: bool,
}

#[derive(Debug, Clone)]
pub struct SshOverlayState {
    pub query: String,
    pub items: Vec<SshItem>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub key_picker: Option<KeyPickerState>,
    pub perm_alert: Option<(SshItem, PathBuf)>,
}

#[derive(Debug, Clone)]
pub struct KeyPickerState {
    pub item: SshItem,
    pub keys: Vec<Option<PathBuf>>, // None = sin llave / ssh-agent
    pub selected: usize,
}

#[derive(Debug, Clone)]
pub struct PortsOverlayState {
    pub query: String,
    pub rows: Vec<PortRow>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub status_msg: Option<String>,
}

pub fn fuzzy_filter<T, F>(items: &[T], query: &str, text_fn: F) -> Vec<usize>
where
    F: Fn(&T) -> String,
{
    if query.trim().is_empty() {
        return (0..items.len()).collect();
    }
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
    let mut scored: Vec<(usize, u32)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let hay = text_fn(item);
            let mut buf = Vec::new();
            let score = pattern.score(Utf32Str::new(&hay, &mut buf), &mut matcher)?;
            Some((idx, score))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1));
    scored.into_iter().map(|(i, _)| i).collect()
}

impl SnipOverlayState {
    pub fn open(db: &DbHandle, ssh_only: bool, tag: Option<&str>) -> Self {
        let kind = if ssh_only {
            Some(EntryKind::SshHost)
        } else {
            None
        };
        let entries = db.list_entries(kind, tag);
        let filtered = (0..entries.len()).collect();
        Self {
            query: String::new(),
            entries,
            filtered,
            selected: 0,
            filling_vars: None,
        }
    }

    pub fn refilter(&mut self) {
        self.filtered = fuzzy_filter(&self.entries, &self.query, |e| {
            format!("{} {} {} {}", e.alias, e.title, e.tags, e.payload)
        });
        if self.selected >= self.filtered.len() {
            self.selected = 0;
        }
    }

    pub fn current_entry(&self) -> Option<&Entry> {
        self.filtered
            .get(self.selected)
            .and_then(|&idx| self.entries.get(idx))
    }

    pub fn begin_or_resolve(&mut self, execute: bool) -> Option<String> {
        let entry = self.current_entry()?.clone();
        let vars = extract_placeholders(&entry.payload);
        if vars.is_empty() {
            return Some(entry.payload);
        }
        let first_def = vars[0].default.clone().unwrap_or_default();
        self.filling_vars = Some(VarFillState {
            alias: entry.alias,
            payload: entry.payload,
            vars,
            current_idx: 0,
            current_input: first_def,
            values: HashMap::new(),
            execute_immediately: execute,
        });
        None
    }

    pub fn advance_var(&mut self) -> Result<Option<(String, bool)>, String> {
        let Some(vf) = self.filling_vars.as_mut() else {
            return Ok(None);
        };
        let var = &vf.vars[vf.current_idx];
        let val = vf.current_input.trim().to_string();
        if val.is_empty() && var.default.is_none() {
            return Err(format!("'{}' es obligatorio", var.name));
        }
        if !val.is_empty() {
            vf.values.insert(var.name.clone(), val);
        }
        vf.current_idx += 1;
        if vf.current_idx < vf.vars.len() {
            vf.current_input = vf.vars[vf.current_idx].default.clone().unwrap_or_default();
            Ok(None)
        } else {
            let rendered = render_template(&vf.payload, &vf.values)?;
            let exec = vf.execute_immediately;
            self.filling_vars = None;
            Ok(Some((rendered, exec)))
        }
    }
}

impl SshOverlayState {
    pub fn open(db: &DbHandle, wireguard_active: bool) -> Self {
        let mut items = Vec::new();
        let db_hosts = db.list_entries(Some(EntryKind::SshHost), None);
        let mut seen_aliases = Vec::new();

        for e in db_hosts {
            let is_wg = e.tags.contains("wireguard")
                || e.payload.contains("10.")
                || e.payload.contains("172.16.");
            seen_aliases.push(e.alias.clone());
            items.push(SshItem {
                alias: e.alias,
                destination: e.payload,
                port: e.ssh_port,
                key_path: e.ssh_key_path,
                extra_args: e.ssh_extra_args,
                is_wireguard: is_wg,
                from_db: true,
            });
        }

        let cfg_path = default_ssh_dir().join("config");
        for h in parse_ssh_config(&cfg_path) {
            if !seen_aliases.contains(&h.alias) {
                let dest = h.destination();
                let is_wg = dest.contains("10.") || h.alias.contains("wg");
                items.push(SshItem {
                    alias: h.alias,
                    destination: dest,
                    port: h.port,
                    key_path: h.identity_file,
                    extra_args: None,
                    is_wireguard: is_wg,
                    from_db: false,
                });
            }
        }

        if wireguard_active {
            items.sort_by(|a, b| b.is_wireguard.cmp(&a.is_wireguard));
        }

        let filtered = (0..items.len()).collect();
        Self {
            query: String::new(),
            items,
            filtered,
            selected: 0,
            key_picker: None,
            perm_alert: None,
        }
    }

    pub fn refilter(&mut self) {
        self.filtered = fuzzy_filter(&self.items, &self.query, |s| {
            format!("{} {}", s.alias, s.destination)
        });
        if self.selected >= self.filtered.len() {
            self.selected = 0;
        }
    }

    pub fn current_item(&self) -> Option<&SshItem> {
        self.filtered
            .get(self.selected)
            .and_then(|&idx| self.items.get(idx))
    }

    pub fn open_key_picker(&mut self, item: SshItem) {
        let mut keys: Vec<Option<PathBuf>> = vec![None];
        for k in scan_private_keys(&default_ssh_dir()) {
            keys.push(Some(k));
        }
        self.key_picker = Some(KeyPickerState {
            item,
            keys,
            selected: 0,
        });
    }

    pub fn prepare_launch(&mut self, item: SshItem, force_picker: bool) -> Option<Vec<String>> {
        if force_picker {
            self.open_key_picker(item);
            return None;
        }
        if let Some(ref k) = item.key_path {
            let p = PathBuf::from(k);
            if p.exists() {
                if let Ok(false) = is_key_permissions_safe(&p) {
                    self.perm_alert = Some((item, p));
                    return None;
                }
                return Some(build_ssh_args(&item));
            }
        }
        self.open_key_picker(item);
        None
    }

    pub fn fix_perm_and_build(&mut self, apply_chmod: bool) -> Option<Vec<String>> {
        let (item, path) = self.perm_alert.take()?;
        if apply_chmod {
            let _ = set_key_permissions_0600(&path);
        }
        Some(build_ssh_args(&item))
    }
}

pub fn build_ssh_args(item: &SshItem) -> Vec<String> {
    let mut args = vec!["-p".to_string(), item.port.to_string()];
    if let Some(ref k) = item.key_path {
        args.push("-i".to_string());
        args.push(k.clone());
    }
    if let Some(ref extra) = item.extra_args {
        if let Some(parts) = shlex::split(extra) {
            args.extend(parts);
        }
    }
    args.push(item.destination.clone());
    args
}

impl PortsOverlayState {
    pub fn open() -> Self {
        let rows = fetch_listening_ports();
        let filtered = (0..rows.len()).collect();
        Self {
            query: String::new(),
            rows,
            filtered,
            selected: 0,
            status_msg: None,
        }
    }

    pub fn refresh(&mut self) {
        self.rows = fetch_listening_ports();
        self.refilter();
    }

    pub fn refilter(&mut self) {
        self.filtered = fuzzy_filter(&self.rows, &self.query, |r| {
            format!("{} {} {} {}", r.port, r.process, r.pid, r.address)
        });
        if self.selected >= self.filtered.len() {
            self.selected = 0;
        }
    }

    pub fn current_row(&self) -> Option<&PortRow> {
        self.filtered
            .get(self.selected)
            .and_then(|&idx| self.rows.get(idx))
    }
}

pub fn fetch_listening_ports() -> Vec<PortRow> {
    let out = Command::new("lsof")
        .args(["-iTCP", "-sTCP:LISTEN", "-n", "-P"])
        .output();
    let Ok(output) = out else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut rows = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let process = cols[0].to_string();
        let pid = cols[1].to_string();
        let proto = cols[7].to_string();
        let name = cols[8];
        let (address, port) = match name.rsplit_once(':') {
            Some((a, p)) => (a.to_string(), p.to_string()),
            None => ("*".to_string(), name.to_string()),
        };
        rows.push(PortRow {
            port,
            proto,
            pid,
            process,
            address,
        });
    }
    rows
}
