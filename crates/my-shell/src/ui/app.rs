use std::collections::HashMap;
use std::io::Stdout;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::Pid;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Wrap};
use ratatui::Terminal;
use snip_core::models::{EntryKind, NewEntry};
use snip_core::template::{extract_placeholders, render_template};

use crate::pty::runner::{is_interactive_command, run_interactive_tty, spawn_piped_pipeline, ExecEvent};
use crate::shell::builtins::{run_builtin, BuiltinEffect};
use crate::shell::parser::{parse_line, ChainOp, ParsedLine, SequenceItem};
use crate::shell::state::{is_builtin, ShellState};
use crate::ui::blocks::{copy_to_clipboard, CommandBlock};
use crate::ui::overlays::{
    ActiveOverlay, PortsOverlayState, SnipOverlayState, SshItem, SshOverlayState,
};
use crate::ui::prompt::{spawn_prompt_worker, PromptStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Insert,
    BlockNav,
}

pub struct App {
    pub state: ShellState,
    pub blocks: Vec<CommandBlock>,
    pub input: String,
    pub cursor_pos: usize,
    pub hist_nav_idx: Option<usize>,
    pub mode: InputMode,
    pub focused_block: Option<usize>,
    pub scroll_from_bottom: usize,
    pub overlay: Option<ActiveOverlay>,
    pub prompt_status: PromptStatus,
    pub toast: Option<(String, Instant)>,
    pub should_quit: bool,

    active_pgid: Arc<AtomicI32>,
    tx_exec: mpsc::Sender<ExecEvent>,
    rx_exec: mpsc::Receiver<ExecEvent>,
    tx_prompt_req: mpsc::Sender<std::path::PathBuf>,
    rx_prompt_res: mpsc::Receiver<PromptStatus>,
}

impl App {
    pub fn new() -> Self {
        let state = ShellState::new();
        let (tx_exec, rx_exec) = mpsc::channel();
        let (tx_prompt_req, rx_prompt_req) = mpsc::channel();
        let (tx_prompt_res, rx_prompt_res) = mpsc::channel();
        spawn_prompt_worker(rx_prompt_req, tx_prompt_res);
        let _ = tx_prompt_req.send(state.cwd.clone());

        let mut app = Self {
            state,
            blocks: Vec::new(),
            input: String::new(),
            cursor_pos: 0,
            hist_nav_idx: None,
            mode: InputMode::Insert,
            focused_block: None,
            scroll_from_bottom: 0,
            overlay: None,
            prompt_status: PromptStatus::default(),
            toast: None,
            should_quit: false,
            active_pgid: Arc::new(AtomicI32::new(0)),
            tx_exec,
            rx_exec,
            tx_prompt_req,
            rx_prompt_res,
        };

        if let Some(reason) = &app.state.db.degraded_reason {
            app.set_toast(format!("⚠ {reason}"));
        }
        app
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub fn run(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> std::io::Result<()> {
        let mut tick = 0usize;
        while !self.should_quit {
            self.drain_events();
            terminal.draw(|f| self.draw(f))?;

            if event::poll(Duration::from_millis(30))? {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        self.handle_key(key);
                    }
                    _ => {}
                }
            }

            tick = tick.wrapping_add(1);
            if tick % 100 == 0 {
                let _ = self.tx_prompt_req.send(self.state.cwd.clone());
            }
        }
        Ok(())
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx_exec.try_recv() {
            match ev {
                ExecEvent::Line { block_id, line } => {
                    if let Some(b) = self.blocks.iter_mut().find(|b| b.id == block_id) {
                        b.lines.push(line);
                    }
                }
                ExecEvent::Finished {
                    block_id,
                    exit_code,
                    duration_ms,
                } => {
                    self.state.last_exit = exit_code;
                    let mut cmd_copy = String::new();
                    if let Some(b) = self.blocks.iter_mut().find(|b| b.id == block_id) {
                        b.running = false;
                        b.exit_code = Some(exit_code);
                        b.duration_ms = Some(duration_ms);
                        if b.lines.len() > self.state.config.auto_collapse_lines {
                            b.collapsed = true;
                        }
                        cmd_copy = b.command.clone();
                    }
                    if !cmd_copy.is_empty() {
                        self.state
                            .push_history(block_id, &cmd_copy, Some(exit_code), Some(duration_ms));
                    }
                    let _ = self.tx_prompt_req.send(self.state.cwd.clone());
                }
            }
        }

        while let Ok(st) = self.rx_prompt_res.try_recv() {
            self.prompt_status = st;
        }

        if let Some((_, t)) = &self.toast {
            if t.elapsed() > Duration::from_secs(3) {
                self.toast = None;
            }
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if self.overlay.is_some() {
            self.handle_overlay_key(key);
            return;
        }

        // Ctrl+C: kill running child pgid or clear editor
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            let pgid = self.active_pgid.load(Ordering::SeqCst);
            if pgid > 0 {
                let _ = killpg(Pid::from_raw(pgid), Signal::SIGINT);
                self.set_toast("^C enviado al proceso");
            } else {
                self.input.clear();
                self.cursor_pos = 0;
                self.hist_nav_idx = None;
                self.mode = InputMode::Insert;
            }
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('d') {
            if self.input.is_empty() && self.active_pgid.load(Ordering::SeqCst) == 0 {
                self.should_quit = true;
            }
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('g') {
            self.overlay = Some(ActiveOverlay::Snip(SnipOverlayState::open(
                &self.state.db,
                false,
                None,
            )));
            return;
        }

        if (key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('h'))
            || (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('s'))
        {
            self.overlay = Some(ActiveOverlay::Ssh(SshOverlayState::open(
                &self.state.db,
                self.prompt_status.wireguard_active,
            )));
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('l') {
            self.blocks.clear();
            self.focused_block = None;
            self.scroll_from_bottom = 0;
            return;
        }

        if key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Up {
            if !self.blocks.is_empty() {
                self.mode = InputMode::BlockNav;
                self.focused_block = Some(match self.focused_block {
                    Some(i) => i.saturating_sub(1),
                    None => self.blocks.len() - 1,
                });
            }
            return;
        }

        if key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Down {
            if let Some(i) = self.focused_block {
                if i + 1 < self.blocks.len() {
                    self.focused_block = Some(i + 1);
                } else {
                    self.focused_block = None;
                    self.mode = InputMode::Insert;
                }
            }
            return;
        }

        match self.mode {
            InputMode::BlockNav => self.handle_block_nav_key(key),
            InputMode::Insert => self.handle_insert_key(key),
        }
    }

    fn handle_block_nav_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('i') => {
                self.mode = InputMode::Insert;
                self.focused_block = None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(i) = self.focused_block {
                    self.focused_block = Some(i.saturating_sub(1));
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(i) = self.focused_block {
                    if i + 1 < self.blocks.len() {
                        self.focused_block = Some(i + 1);
                    } else {
                        self.focused_block = None;
                        self.mode = InputMode::Insert;
                    }
                }
            }
            KeyCode::Char(' ') => {
                if let Some(i) = self.focused_block {
                    if let Some(b) = self.blocks.get_mut(i) {
                        b.collapsed = !b.collapsed;
                    }
                }
            }
            KeyCode::Char('c') => {
                if let Some(b) = self.focused_block.and_then(|i| self.blocks.get(i)) {
                    if copy_to_clipboard(&b.command) {
                        self.set_toast("✓ Comando copiado (pbcopy)");
                    }
                }
            }
            KeyCode::Char('y') => {
                if let Some(b) = self.focused_block.and_then(|i| self.blocks.get(i)) {
                    if copy_to_clipboard(&b.plain_output()) {
                        self.set_toast("✓ Output copiado (pbcopy)");
                    }
                }
            }
            KeyCode::Char('e') => {
                if let Some(b) = self.focused_block.and_then(|i| self.blocks.get(i)) {
                    self.input = b.command.clone();
                    self.cursor_pos = self.input.len();
                    self.mode = InputMode::Insert;
                    self.focused_block = None;
                }
            }
            KeyCode::Char('r') => {
                if let Some(cmd) = self
                    .focused_block
                    .and_then(|i| self.blocks.get(i))
                    .map(|b| b.command.clone())
                {
                    self.mode = InputMode::Insert;
                    self.focused_block = None;
                    self.execute_raw_line(&cmd);
                }
            }
            KeyCode::Char('s') => {
                if let Some(cmd) = self
                    .focused_block
                    .and_then(|i| self.blocks.get(i))
                    .map(|b| b.command.clone())
                {
                    let alias = snip_core::derive_alias(&cmd);
                    let entry = NewEntry {
                        kind: EntryKind::Snippet,
                        alias: alias.clone(),
                        title: String::new(),
                        payload: cmd,
                        ssh_port: 22,
                        ssh_key_path: None,
                        ssh_extra_args: None,
                        tags: String::new(),
                    };
                    match self.state.db.save_entry(&entry, true) {
                        Ok(()) => self.set_toast(format!("✓ Guardado en Snipnote como '{alias}'")),
                        Err(e) => self.set_toast(format!("Error: {e}")),
                    }
                }
            }
            KeyCode::PageUp => {
                self.scroll_from_bottom = self.scroll_from_bottom.saturating_add(8);
            }
            KeyCode::PageDown => {
                self.scroll_from_bottom = self.scroll_from_bottom.saturating_sub(8);
            }
            _ => {}
        }
    }

    fn handle_insert_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                if !self.blocks.is_empty() {
                    self.mode = InputMode::BlockNav;
                    self.focused_block = Some(self.blocks.len() - 1);
                }
            }
            KeyCode::PageUp => {
                self.scroll_from_bottom = self.scroll_from_bottom.saturating_add(8);
            }
            KeyCode::PageDown => {
                self.scroll_from_bottom = self.scroll_from_bottom.saturating_sub(8);
            }
            KeyCode::Enter => {
                if key.modifiers.contains(KeyModifiers::ALT) {
                    self.input.insert(self.cursor_pos, '\n');
                    self.cursor_pos += 1;
                } else {
                    let line = self.input.clone();
                    self.input.clear();
                    self.cursor_pos = 0;
                    self.hist_nav_idx = None;
                    self.scroll_from_bottom = 0;
                    self.execute_raw_line(&line);
                }
            }
            KeyCode::Tab => {
                if let Some(ghost) = self.ghost_suggestion() {
                    self.input.push_str(&ghost);
                    self.cursor_pos = self.input.len();
                }
            }
            KeyCode::Right => {
                if self.cursor_pos < self.input.len() {
                    if let Some(ch) = self.input[self.cursor_pos..].chars().next() {
                        self.cursor_pos += ch.len_utf8();
                    }
                } else if let Some(ghost) = self.ghost_suggestion() {
                    self.input.push_str(&ghost);
                    self.cursor_pos = self.input.len();
                }
            }
            KeyCode::Left => {
                if self.cursor_pos > 0 {
                    if let Some((idx, _)) = self.input[..self.cursor_pos].char_indices().next_back()
                    {
                        self.cursor_pos = idx;
                    }
                }
            }
            KeyCode::Up => {
                let len = self.state.history.len();
                if len > 0 {
                    let next = match self.hist_nav_idx {
                        None => len - 1,
                        Some(i) => i.saturating_sub(1),
                    };
                    self.hist_nav_idx = Some(next);
                    self.input = self.state.history[next].clone();
                    self.cursor_pos = self.input.len();
                }
            }
            KeyCode::Down => {
                if let Some(i) = self.hist_nav_idx {
                    if i + 1 < self.state.history.len() {
                        let next = i + 1;
                        self.hist_nav_idx = Some(next);
                        self.input = self.state.history[next].clone();
                    } else {
                        self.hist_nav_idx = None;
                        self.input.clear();
                    }
                    self.cursor_pos = self.input.len();
                }
            }
            KeyCode::Backspace => {
                if self.cursor_pos > 0 {
                    if let Some((idx, _)) = self.input[..self.cursor_pos].char_indices().next_back()
                    {
                        self.input.remove(idx);
                        self.cursor_pos = idx;
                    }
                }
            }
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.cursor_pos = 0;
            }
            KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.cursor_pos = self.input.len();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.clear();
                self.cursor_pos = 0;
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.insert(self.cursor_pos, c);
                self.cursor_pos += c.len_utf8();
            }
            _ => {}
        }
    }

    fn handle_overlay_key(&mut self, key: KeyEvent) {
        let Some(mut overlay) = self.overlay.take() else {
            return;
        };

        let mut keep_overlay = true;

        match &mut overlay {
            ActiveOverlay::Snip(st) => {
                if let Some(vf) = st.filling_vars.as_mut() {
                    match key.code {
                        KeyCode::Esc => {
                            st.filling_vars = None;
                        }
                        KeyCode::Enter => match st.advance_var() {
                            Ok(Some((cmd, exec))) => {
                                keep_overlay = false;
                                if exec {
                                    self.execute_raw_line(&cmd);
                                } else {
                                    self.input = cmd;
                                    self.cursor_pos = self.input.len();
                                }
                            }
                            Ok(None) => {}
                            Err(e) => self.set_toast(e),
                        },
                        KeyCode::Backspace => {
                            vf.current_input.pop();
                        }
                        KeyCode::Char(c) => {
                            vf.current_input.push(c);
                        }
                        _ => {}
                    }
                } else {
                    match key.code {
                        KeyCode::Esc => keep_overlay = false,
                        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                        KeyCode::Down => {
                            if st.selected + 1 < st.filtered.len() {
                                st.selected += 1;
                            }
                        }
                        KeyCode::Enter => {
                            let exec = key.modifiers.contains(KeyModifiers::ALT);
                            if let Some(cmd) = st.begin_or_resolve(exec) {
                                keep_overlay = false;
                                if exec {
                                    self.execute_raw_line(&cmd);
                                } else {
                                    self.input = cmd;
                                    self.cursor_pos = self.input.len();
                                }
                            }
                        }
                        KeyCode::Backspace => {
                            st.query.pop();
                            st.refilter();
                        }
                        KeyCode::Char(c) => {
                            st.query.push(c);
                            st.refilter();
                        }
                        _ => {}
                    }
                }
            }
            ActiveOverlay::Ssh(st) => {
                if let Some((_, _)) = &st.perm_alert {
                    match key.code {
                        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                            if let Some(args) = st.fix_perm_and_build(true) {
                                keep_overlay = false;
                                self.launch_ssh_mode_b(args);
                            }
                        }
                        KeyCode::Char('n') | KeyCode::Char('N') => {
                            if let Some(args) = st.fix_perm_and_build(false) {
                                keep_overlay = false;
                                self.launch_ssh_mode_b(args);
                            }
                        }
                        KeyCode::Esc => {
                            st.perm_alert = None;
                        }
                        _ => {}
                    }
                } else if let Some(kp) = st.key_picker.as_mut() {
                    match key.code {
                        KeyCode::Esc => st.key_picker = None,
                        KeyCode::Up => kp.selected = kp.selected.saturating_sub(1),
                        KeyCode::Down => {
                            if kp.selected + 1 < kp.keys.len() {
                                kp.selected += 1;
                            }
                        }
                        KeyCode::Enter => {
                            let chosen = kp.keys.get(kp.selected).cloned().flatten();
                            let mut item = kp.item.clone();
                            item.key_path = chosen.map(|p| p.to_string_lossy().to_string());
                            if item.from_db {
                                if let Some(ref k) = item.key_path {
                                    self.state.db.update_ssh_key(&item.alias, k);
                                }
                            }
                            st.key_picker = None;
                            if let Some(args) = st.prepare_launch(item, false) {
                                keep_overlay = false;
                                self.launch_ssh_mode_b(args);
                            }
                        }
                        _ => {}
                    }
                } else {
                    match key.code {
                        KeyCode::Esc => keep_overlay = false,
                        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                        KeyCode::Down => {
                            if st.selected + 1 < st.filtered.len() {
                                st.selected += 1;
                            }
                        }
                        KeyCode::Char('k') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            if let Some(item) = st.current_item().cloned() {
                                st.prepare_launch(item, true);
                            }
                        }
                        KeyCode::Enter => {
                            if let Some(item) = st.current_item().cloned() {
                                if item.from_db {
                                    self.state.db.mark_entry_used(&item.alias);
                                }
                                if let Some(args) = st.prepare_launch(item, false) {
                                    keep_overlay = false;
                                    self.launch_ssh_mode_b(args);
                                }
                            }
                        }
                        KeyCode::Backspace => {
                            st.query.pop();
                            st.refilter();
                        }
                        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                            st.query.push(c);
                            st.refilter();
                        }
                        _ => {}
                    }
                }
            }
            ActiveOverlay::Ports(st) => match key.code {
                KeyCode::Esc => keep_overlay = false,
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => {
                    if st.selected + 1 < st.filtered.len() {
                        st.selected += 1;
                    }
                }
                KeyCode::Char('r') => st.refresh(),
                KeyCode::Char('c') => {
                    if let Some(row) = st.current_row() {
                        if copy_to_clipboard(&format!(":{}", row.port)) {
                            st.status_msg = Some(format!("Copiado :{}", row.port));
                        }
                    }
                }
                KeyCode::Char('x') | KeyCode::Char('X') => {
                    if let Some(row) = st.current_row().cloned() {
                        if let Ok(pid_num) = row.pid.parse::<i32>() {
                            let sig = if key.code == KeyCode::Char('X') {
                                Signal::SIGKILL
                            } else {
                                Signal::SIGTERM
                            };
                            let _ = nix::sys::signal::kill(Pid::from_raw(pid_num), sig);
                            st.status_msg = Some(format!("Señal enviada a PID {} ({})", row.pid, row.process));
                            std::thread::sleep(Duration::from_millis(80));
                            st.refresh();
                        }
                    }
                }
                KeyCode::Backspace => {
                    st.query.pop();
                    st.refilter();
                }
                KeyCode::Char(c) => {
                    st.query.push(c);
                    st.refilter();
                }
                _ => {}
            },
        }

        if keep_overlay {
            self.overlay = Some(overlay);
        }
    }

    fn launch_ssh_mode_b(&mut self, args: Vec<String>) {
        let cmd_str = format!("ssh {}", args.join(" "));
        let block_id = self.state.next_block_id;
        self.state.next_block_id += 1;

        let (code, dur) = run_interactive_tty("ssh", &args, &self.state.cwd, &self.state.env);
        let mut block = CommandBlock::new(
            block_id,
            cmd_str.clone(),
            self.prompt_status.cwd_short.clone(),
            self.prompt_status.git_branch.clone(),
        );
        block.running = false;
        block.exit_code = Some(code);
        block.duration_ms = Some(dur);
        block.lines.push(format!("[sesión TTY ssh finalizada — exit {code}]"));
        self.blocks.push(block);
        self.state.last_exit = code;
        self.state
            .push_history(block_id, &cmd_str, Some(code), Some(dur));
    }

    fn execute_raw_line(&mut self, raw: &str) {
        let parsed = match parse_line(raw, &self.state.env) {
            Ok(p) => p,
            Err(e) => {
                self.push_system_block(raw, e, 2);
                return;
            }
        };

        match parsed {
            ParsedLine::Empty => {}
            ParsedLine::SshSigil { alias, extra_args } => {
                self.run_ssh_alias(&alias, extra_args);
            }
            ParsedLine::SnipSigil { alias, .. } => {
                if let Some(entry) = self.state.db.get_by_alias(&alias) {
                    self.state.db.mark_entry_used(&alias);
                    if extract_placeholders(&entry.payload).is_empty() {
                        match render_template(&entry.payload, &HashMap::new()) {
                            Ok(cmd) => self.execute_raw_line(&cmd),
                            Err(e) => self.push_system_block(raw, e, 1),
                        }
                    } else {
                        self.overlay = Some(ActiveOverlay::Snip(SnipOverlayState::open(
                            &self.state.db,
                            false,
                            None,
                        )));
                    }
                } else {
                    self.push_system_block(raw, format!("Snippet '!{alias}' no encontrado"), 1);
                }
            }
            ParsedLine::Sequence(items) => {
                for item in items {
                    let should_run = match item.op_before {
                        None | Some(ChainOp::Always) => true,
                        Some(ChainOp::And) => self.state.last_exit == 0,
                        Some(ChainOp::Or) => self.state.last_exit != 0,
                    };
                    if should_run {
                        self.execute_sequence_item(raw, item);
                    }
                }
            }
        }
    }

    fn run_ssh_alias(&mut self, alias: &str, extra_args: Vec<String>) {
        let mut ssh_st = SshOverlayState::open(&self.state.db, self.prompt_status.wireguard_active);
        if let Some(mut item) = ssh_st.items.iter().find(|i| i.alias == alias).cloned() {
            if !extra_args.is_empty() {
                let mut combined = item.extra_args.unwrap_or_default();
                if !combined.is_empty() {
                    combined.push(' ');
                }
                combined.push_str(&extra_args.join(" "));
                item.extra_args = Some(combined);
            }
            if item.from_db {
                self.state.db.mark_entry_used(alias);
            }
            if let Some(args) = ssh_st.prepare_launch(item, false) {
                self.launch_ssh_mode_b(args);
            } else {
                self.overlay = Some(ActiveOverlay::Ssh(ssh_st));
            }
        } else {
            self.push_system_block(&format!("@{alias}"), format!("Host SSH '{alias}' no encontrado"), 1);
        }
    }

    fn execute_sequence_item(&mut self, raw: &str, item: SequenceItem) {
        let pipeline = item.pipeline;
        if pipeline.commands.len() == 1 {
            let cmd = &pipeline.commands[0];
            if is_builtin(&cmd.program) {
                let effect = run_builtin(&cmd.program, &cmd.args, &mut self.state);
                match effect {
                    BuiltinEffect::Exit => {
                        self.should_quit = true;
                    }
                    BuiltinEffect::ClearBlocks => {
                        self.blocks.clear();
                        self.focused_block = None;
                    }
                    BuiltinEffect::OpenSnipOverlay { ssh_only, tag } => {
                        self.overlay = Some(ActiveOverlay::Snip(SnipOverlayState::open(
                            &self.state.db,
                            ssh_only,
                            tag.as_deref(),
                        )));
                    }
                    BuiltinEffect::OpenSshOverlay => {
                        self.overlay = Some(ActiveOverlay::Ssh(SshOverlayState::open(
                            &self.state.db,
                            self.prompt_status.wireguard_active,
                        )));
                    }
                    BuiltinEffect::OpenPortsOverlay => {
                        self.overlay = Some(ActiveOverlay::Ports(PortsOverlayState::open()));
                    }
                    BuiltinEffect::RunCommand(expanded) => {
                        self.execute_raw_line(&expanded);
                    }
                    BuiltinEffect::RunSshAlias { alias, extra_args } => {
                        self.run_ssh_alias(&alias, extra_args);
                    }
                    BuiltinEffect::Output { stdout, exit_code } => {
                        self.state.last_exit = exit_code;
                        let block_id = self.state.next_block_id;
                        self.state.next_block_id += 1;
                        let mut b = CommandBlock::new(
                            block_id,
                            raw.to_string(),
                            self.prompt_status.cwd_short.clone(),
                            self.prompt_status.git_branch.clone(),
                        );
                        b.running = false;
                        b.exit_code = Some(exit_code);
                        b.duration_ms = Some(0);
                        b.lines = stdout.lines().map(|l| l.to_string()).collect();
                        self.blocks.push(b);
                        self.state.push_history(block_id, raw, Some(exit_code), Some(0));
                        let _ = self.tx_prompt_req.send(self.state.cwd.clone());
                    }
                }
                return;
            }

            if is_interactive_command(
                &cmd.program,
                &cmd.args,
                &self.state.config.extra_interactive_cmds,
            ) {
                let block_id = self.state.next_block_id;
                self.state.next_block_id += 1;
                let (code, dur) =
                    run_interactive_tty(&cmd.program, &cmd.args, &self.state.cwd, &self.state.env);
                let mut b = CommandBlock::new(
                    block_id,
                    raw.to_string(),
                    self.prompt_status.cwd_short.clone(),
                    self.prompt_status.git_branch.clone(),
                );
                b.running = false;
                b.exit_code = Some(code);
                b.duration_ms = Some(dur);
                b.lines
                    .push(format!("[sesión TTY '{}' finalizada — exit {}]", cmd.program, code));
                self.blocks.push(b);
                self.state.last_exit = code;
                self.state.push_history(block_id, raw, Some(code), Some(dur));
                let _ = self.tx_prompt_req.send(self.state.cwd.clone());
                return;
            }
        }

        // Mode A: streamed pipeline into CommandBlock
        let block_id = self.state.next_block_id;
        self.state.next_block_id += 1;
        let block = CommandBlock::new(
            block_id,
            raw.to_string(),
            self.prompt_status.cwd_short.clone(),
            self.prompt_status.git_branch.clone(),
        );
        self.blocks.push(block);
        spawn_piped_pipeline(
            block_id,
            pipeline,
            &mut self.state,
            self.active_pgid.clone(),
            self.tx_exec.clone(),
        );
    }

    fn push_system_block(&mut self, cmd: &str, msg: String, exit_code: i32) {
        let block_id = self.state.next_block_id;
        self.state.next_block_id += 1;
        let mut b = CommandBlock::new(
            block_id,
            cmd.to_string(),
            self.prompt_status.cwd_short.clone(),
            self.prompt_status.git_branch.clone(),
        );
        b.running = false;
        b.exit_code = Some(exit_code);
        b.duration_ms = Some(0);
        b.lines = msg.lines().map(|l| l.to_string()).collect();
        self.blocks.push(b);
        self.state.last_exit = exit_code;
    }

    fn ghost_suggestion(&self) -> Option<String> {
        if self.input.is_empty() {
            return None;
        }
        self.state
            .history
            .iter()
            .rev()
            .find(|h| h.starts_with(&self.input) && h.len() > self.input.len())
            .map(|h| h[self.input.len()..].to_string())
    }

    fn draw(&self, f: &mut ratatui::Frame<'_>) {
        let area = f.area();
        let input_lines = self.input.lines().count().max(1).min(6) as u16;
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(5),
                Constraint::Length(input_lines + 2),
                Constraint::Length(1),
            ])
            .split(area);

        self.draw_blocks(f, chunks[0]);
        self.draw_editor(f, chunks[1]);
        self.draw_status_bar(f, chunks[2]);

        if let Some(ref overlay) = self.overlay {
            self.draw_overlay(f, area, overlay);
        }
    }

    fn draw_blocks(&self, f: &mut ratatui::Frame<'_>, area: Rect) {
        let mut all_lines: Vec<Line<'static>> = Vec::new();

        if self.blocks.is_empty() {
            all_lines.push(Line::from(Span::styled(
                "  SnipShell TUI (macOS ARM64 · Snipnote + agy)",
                Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            )));
            all_lines.push(Line::from(Span::styled(
                "  Atajos: Ctrl+G Snipnote │ Ctrl+H / Alt+S SSH │ ports │ Alt+↑/↓ Bloques │ Ctrl+C Seguro",
                Style::default().fg(Color::DarkGray),
            )));
        }

        for (idx, b) in self.blocks.iter().enumerate() {
            let is_focused = self.mode == InputMode::BlockNav && self.focused_block == Some(idx);
            let border_color = if is_focused {
                Color::Yellow
            } else if b.running {
                Color::Cyan
            } else if b.exit_code == Some(0) {
                Color::DarkGray
            } else {
                Color::Red
            };

            let status_span = if b.running {
                Span::styled(" ⠋ running ", Style::default().fg(Color::Cyan))
            } else {
                let code = b.exit_code.unwrap_or(0);
                let dur = b.duration_ms.unwrap_or(0);
                if code == 0 {
                    Span::styled(format!(" ✓ 0 │ {dur}ms "), Style::default().fg(Color::Green))
                } else {
                    Span::styled(format!(" ✗ {code} │ {dur}ms "), Style::default().fg(Color::Red))
                }
            };

            let git_part = b
                .git_branch
                .as_ref()
                .map(|g| format!(" ({g})"))
                .unwrap_or_default();
            let fold = if b.collapsed { "[▸]" } else { "[▾]" };
            let header = Line::from(vec![
                Span::styled(
                    format!("╭─ #{} {}{} ", b.id, b.cwd, git_part),
                    Style::default().fg(border_color),
                ),
                status_span,
                Span::styled(fold.to_string(), Style::default().fg(Color::DarkGray)),
            ]);
            all_lines.push(header);

            all_lines.push(Line::from(vec![
                Span::styled("│ $ ", Style::default().fg(border_color)),
                Span::styled(
                    b.command.clone(),
                    Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
                ),
            ]));

            if b.collapsed {
                all_lines.push(Line::from(Span::styled(
                    format!("│   ▸ ({} líneas ocultas — Space para expandir)", b.lines.len()),
                    Style::default().fg(Color::DarkGray),
                )));
            } else {
                for raw in &b.lines {
                    let parsed = CommandBlock::styled_line(raw);
                    for l in parsed.lines {
                        let mut spans = vec![Span::styled("│ ", Style::default().fg(border_color))];
                        spans.extend(l.spans);
                        all_lines.push(Line::from(spans));
                    }
                }
            }

            let footer_text = if is_focused {
                "╰─ [c] cmd  [y] out  [s] snip  [r] rerun  [e] edit  [Space] colapsar ─╯"
            } else {
                "╰─────────────────────────────────────────────────────────────────────"
            };
            all_lines.push(Line::from(Span::styled(
                footer_text,
                Style::default().fg(border_color),
            )));
        }

        let total = all_lines.len();
        let visible = area.height as usize;
        let max_scroll = total.saturating_sub(visible);
        let offset = max_scroll.saturating_sub(self.scroll_from_bottom.min(max_scroll));

        let p = Paragraph::new(Text::from(all_lines))
            .scroll((offset as u16, 0))
            .wrap(Wrap { trim: false });
        f.render_widget(p, area);
    }

    fn draw_editor(&self, f: &mut ratatui::Frame<'_>, area: Rect) {
        let border_color = match self.mode {
            InputMode::Insert => Color::Cyan,
            InputMode::BlockNav => Color::Yellow,
        };

        let first_word = self.input.split_whitespace().next().unwrap_or("");
        let cmd_color = if first_word.is_empty() {
            Color::White
        } else if first_word.starts_with('@') || first_word.starts_with('!') {
            Color::Cyan
        } else if self.state.is_valid_command(first_word) {
            Color::Green
        } else {
            Color::Red
        };

        let mut spans = vec![Span::styled(
            "❯ ",
            Style::default().fg(border_color).add_modifier(Modifier::BOLD),
        )];

        if !first_word.is_empty() {
            if let Some(pos) = self.input.find(first_word) {
                let rest = &self.input[pos + first_word.len()..];
                spans.push(Span::styled(
                    first_word.to_string(),
                    Style::default().fg(cmd_color).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled(rest.to_string(), Style::default().fg(Color::White)));
            } else {
                spans.push(Span::raw(self.input.clone()));
            }
        }

        if let Some(ghost) = self.ghost_suggestion() {
            spans.push(Span::styled(ghost, Style::default().fg(Color::DarkGray)));
        }

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border_color))
            .title(Span::styled(
                " ^G Snipnote · ^H/Alt+S SSH · Alt+↑ Bloques ",
                Style::default().fg(Color::DarkGray),
            ));

        let p = Paragraph::new(Line::from(spans)).block(block);
        f.render_widget(p, area);

        if self.overlay.is_none() && self.mode == InputMode::Insert {
            let x = area.x + 3 + self.input[..self.cursor_pos].chars().count() as u16;
            let y = area.y + 1;
            if x < area.x + area.width.saturating_sub(1) {
                f.set_cursor_position((x, y));
            }
        }
    }

    fn draw_status_bar(&self, f: &mut ratatui::Frame<'_>, area: Rect) {
        let mut left = vec![Span::styled(
            format!(" {} ", self.prompt_status.cwd_short),
            Style::default().fg(Color::Blue).add_modifier(Modifier::BOLD),
        )];

        if let Some(ref br) = self.prompt_status.git_branch {
            let dirty = if self.prompt_status.git_dirty { "*" } else { "" };
            left.push(Span::styled(
                format!("│ ⎇ {br}{dirty} "),
                Style::default().fg(Color::Magenta),
            ));
        }

        if self.prompt_status.docker_up > 0 {
            left.push(Span::styled(
                format!("│ 🐳 {} up ", self.prompt_status.docker_up),
                Style::default().fg(Color::Cyan),
            ));
        }

        if self.prompt_status.wireguard_active {
            left.push(Span::styled("│ 🔒 WG ", Style::default().fg(Color::Green)));
        }

        if let Some((ref msg, _)) = self.toast {
            left.push(Span::styled(
                format!("│ {msg} "),
                Style::default().fg(Color::Yellow),
            ));
        } else {
            let mode_lbl = match self.mode {
                InputMode::Insert => "│ [INSERT]",
                InputMode::BlockNav => "│ [BLOQUES]",
            };
            left.push(Span::styled(mode_lbl, Style::default().fg(Color::DarkGray)));
        }

        f.render_widget(Paragraph::new(Line::from(left)), area);
    }

    fn draw_overlay(&self, f: &mut ratatui::Frame<'_>, area: Rect, overlay: &ActiveOverlay) {
        let popup = centered_rect(80, 70, area);
        f.render_widget(Clear, popup);

        match overlay {
            ActiveOverlay::Snip(st) => {
                if let Some(ref vf) = st.filling_vars {
                    let var = &vf.vars[vf.current_idx];
                    let def = var.default.as_deref().unwrap_or("-");
                    let text = vec![
                        Line::from(Span::styled(
                            format!("Snippet: !{}", vf.alias),
                            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                        )),
                        Line::from(""),
                        Line::from(format!("Variable '{}' (default: {}):", var.name, def)),
                        Line::from(Span::styled(
                            format!("> {}", vf.current_input),
                            Style::default().fg(Color::Yellow),
                        )),
                        Line::from(""),
                        Line::from(Span::styled(
                            "[Enter] Siguiente/Confirmar   [Esc] Cancelar",
                            Style::default().fg(Color::DarkGray),
                        )),
                    ];
                    let p = Paragraph::new(text).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title(" Rellenar Parámetros "),
                    );
                    f.render_widget(p, popup);
                    return;
                }

                let inner_chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(3), Constraint::Min(5), Constraint::Length(1)])
                    .split(popup);

                let search = Paragraph::new(format!("Buscar: > {}", st.query)).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Cyan))
                        .title(" Snipnote (Ctrl+G) "),
                );
                f.render_widget(search, inner_chunks[0]);

                let cols = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
                    .split(inner_chunks[1]);

                let items: Vec<ListItem> = st
                    .filtered
                    .iter()
                    .enumerate()
                    .map(|(i, &idx)| {
                        let e = &st.entries[idx];
                        let marker = if i == st.selected { "▸ " } else { "  " };
                        let style = if i == st.selected {
                            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::White)
                        };
                        ListItem::new(format!("{marker}{} [{}]", e.alias, e.kind.as_str())).style(style)
                    })
                    .collect();

                f.render_widget(
                    List::new(items).block(Block::default().borders(Borders::ALL).title(" Entries ")),
                    cols[0],
                );

                let preview_text = if let Some(e) = st.current_entry() {
                    format!(
                        "Alias: {}\nDesc:  {}\nTags:  {}\n\nPayload:\n{}",
                        e.alias, e.title, e.tags, e.payload
                    )
                } else {
                    "Sin coincidencias. Guarda con: snip \"<cmd>\" -a <alias>".into()
                };
                f.render_widget(
                    Paragraph::new(preview_text)
                        .wrap(Wrap { trim: false })
                        .block(Block::default().borders(Borders::ALL).title(" Vista previa ")),
                    cols[1],
                );

                f.render_widget(
                    Paragraph::new(" [Enter] Inyectar al editor  [Alt+Enter] Ejecutar  [Esc] Cerrar ")
                        .style(Style::default().fg(Color::DarkGray)),
                    inner_chunks[2],
                );
            }
            ActiveOverlay::Ssh(st) => {
                if let Some((ref item, ref path)) = st.perm_alert {
                    let p = Paragraph::new(vec![
                        Line::from(Span::styled(
                            "⚠ Permisos abiertos en llave privada",
                            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                        )),
                        Line::from(format!("Host: {} ({})", item.alias, item.destination)),
                        Line::from(format!("Llave: {}", path.display())),
                        Line::from("¿Aplicar `chmod 600` automáticamente antes de conectar? [y/N]"),
                    ])
                    .block(Block::default().borders(Borders::ALL).title(" Auditoría SSH "));
                    f.render_widget(p, popup);
                    return;
                }

                if let Some(ref kp) = st.key_picker {
                    let items: Vec<ListItem> = kp
                        .keys
                        .iter()
                        .enumerate()
                        .map(|(i, opt)| {
                            let marker = if i == kp.selected { "▸ " } else { "  " };
                            let label = match opt {
                                None => "[ Sin llave / ssh-agent / password ]".to_string(),
                                Some(p) => p.to_string_lossy().to_string(),
                            };
                            let style = if i == kp.selected {
                                Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().fg(Color::White)
                            };
                            ListItem::new(format!("{marker}{label}")).style(style)
                        })
                        .collect();
                    f.render_widget(
                        List::new(items).block(
                            Block::default()
                                .borders(Borders::ALL)
                                .title(format!(" Seleccionar llave para {} ", kp.item.alias)),
                        ),
                        popup,
                    );
                    return;
                }

                let inner_chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(3), Constraint::Min(5), Constraint::Length(1)])
                    .split(popup);

                f.render_widget(
                    Paragraph::new(format!("Buscar host: > {}", st.query)).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Green))
                            .title(" SSH Rápido (Ctrl+H / Alt+S) "),
                    ),
                    inner_chunks[0],
                );

                let items: Vec<ListItem> = st
                    .filtered
                    .iter()
                    .enumerate()
                    .map(|(i, &idx)| {
                        let s: &SshItem = &st.items[idx];
                        let marker = if i == st.selected { "▸ " } else { "  " };
                        let wg = if s.is_wireguard { "[WG] " } else { "" };
                        let key = s.key_path.as_deref().unwrap_or("sin llave");
                        let style = if i == st.selected {
                            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::White)
                        };
                        ListItem::new(format!(
                            "{marker}{wg}{:<14} -> {} (p:{}) [{}]",
                            s.alias, s.destination, s.port, key
                        ))
                        .style(style)
                    })
                    .collect();
                f.render_widget(
                    List::new(items).block(Block::default().borders(Borders::ALL).title(" Hosts ")),
                    inner_chunks[1],
                );

                f.render_widget(
                    Paragraph::new(" [Enter] Conectar (TTY)  [Ctrl+K] Elegir llave  [Esc] Cerrar ")
                        .style(Style::default().fg(Color::DarkGray)),
                    inner_chunks[2],
                );
            }
            ActiveOverlay::Ports(st) => {
                let inner_chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(3), Constraint::Min(5), Constraint::Length(1)])
                    .split(popup);

                f.render_widget(
                    Paragraph::new(format!("Filtro: > {}", st.query)).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Magenta))
                            .title(" Puertos Activos (macOS lsof) "),
                    ),
                    inner_chunks[0],
                );

                let items: Vec<ListItem> = st
                    .filtered
                    .iter()
                    .enumerate()
                    .map(|(i, &idx)| {
                        let r = &st.rows[idx];
                        let marker = if i == st.selected { "▸ " } else { "  " };
                        let style = if i == st.selected {
                            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::White)
                        };
                        ListItem::new(format!(
                            "{marker}{:<7} {:<5} PID {:<7} {:<18} {}",
                            r.port, r.proto, r.pid, r.process, r.address
                        ))
                        .style(style)
                    })
                    .collect();

                f.render_widget(
                    List::new(items).block(Block::default().borders(Borders::ALL).title(" Escuchando ")),
                    inner_chunks[1],
                );

                let footer = st
                    .status_msg
                    .as_deref()
                    .unwrap_or(" [x] SIGTERM  [X] SIGKILL  [r] Refrescar  [c] Copiar :port  [Esc] Cerrar ");
                f.render_widget(
                    Paragraph::new(footer).style(Style::default().fg(Color::DarkGray)),
                    inner_chunks[2],
                );
            }
        }
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}
