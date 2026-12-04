use ansi_to_tui::IntoText;
use ratatui::text::Text;

#[derive(Debug, Clone)]
pub struct CommandBlock {
    pub id: usize,
    pub command: String,
    pub cwd: String,
    pub git_branch: Option<String>,
    pub lines: Vec<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u128>,
    pub collapsed: bool,
    pub running: bool,
}

impl CommandBlock {
    pub fn new(id: usize, command: String, cwd: String, git_branch: Option<String>) -> Self {
        Self {
            id,
            command,
            cwd,
            git_branch,
            lines: Vec::new(),
            exit_code: None,
            duration_ms: None,
            collapsed: false,
            running: true,
        }
    }

    pub fn plain_output(&self) -> String {
        self.lines
            .iter()
            .map(|l| strip_ansi(l))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn styled_line(raw: &str) -> Text<'static> {
        raw.as_bytes()
            .into_text()
            .unwrap_or_else(|_| Text::raw(raw.to_string()))
    }
}

pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let bin = "pbcopy";
    #[cfg(not(target_os = "macos"))]
    let bin = "xclip";

    let mut cmd = Command::new(bin);
    #[cfg(not(target_os = "macos"))]
    cmd.args(["-selection", "clipboard"]);

    if let Ok(mut child) = cmd.stdin(Stdio::piped()).spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        return child.wait().map(|s| s.success()).unwrap_or(false);
    }
    false
}
