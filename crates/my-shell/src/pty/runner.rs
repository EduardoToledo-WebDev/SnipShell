use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::ExecutableCommand;
use nix::sys::signal::{killpg, sigaction, SaFlags, SigAction, SigHandler, SigSet, Signal};
use nix::sys::wait::{waitpid, WaitPidFlag, WaitStatus};
use nix::unistd::{getpgrp, setpgid, tcsetpgrp, Pid};

use crate::shell::builtins::{run_builtin, BuiltinEffect};
use crate::shell::parser::Pipeline;
use crate::shell::state::{is_builtin, ShellState};

#[derive(Debug, Clone)]
pub enum ExecEvent {
    Line { block_id: usize, line: String },
    Finished {
        block_id: usize,
        exit_code: i32,
        duration_ms: u128,
    },
}

/// Determines whether a command requires full TTY handoff (Mode B) — e.g., `agy`, `ssh`, `vim`, `psql`, `docker exec -it`.
pub fn is_interactive_command(program: &str, args: &[String], extra: &[String]) -> bool {
    let base = Path::new(program)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(program);

    if extra.iter().any(|e| e == base) {
        return true;
    }

    match base {
        "vim" | "nvim" | "vi" | "nano" | "ssh" | "psql" | "less" | "more" | "man" | "htop"
        | "top" | "agy" | "antigravity" | "tmux" | "screen" => true,
        "docker" => {
            let sub = args.first().map(|s| s.as_str()).unwrap_or("");
            matches!(sub, "exec" | "run" | "attach")
                && args
                    .iter()
                    .any(|a| a == "-it" || a == "-ti" || a == "-i" || a == "-t")
        }
        "git" => {
            let sub = args.first().map(|s| s.as_str()).unwrap_or("");
            (sub == "commit" && !args.iter().any(|a| a == "-m" || a == "-F" || a == "--amend"))
                || (sub == "rebase" && args.iter().any(|a| a == "-i" || a == "--interactive"))
                || (sub == "add" && args.iter().any(|a| a == "-p" || a == "--patch"))
        }
        _ => false,
    }
}

/// Mode B: Suspends ratatui, hands over real TTY & signals (`SIGINT`, `SIGTSTP`, `SIGWINCH`), waits, and restores TUI.
/// Essential for `agy` locally and `agy` over `ssh`.
pub fn run_interactive_tty(
    program: &str,
    args: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
) -> (i32, u128) {
    let start = Instant::now();
    let _ = disable_raw_mode();
    let _ = std::io::stdout().execute(LeaveAlternateScreen);

    let shell_pgid = getpgrp();
    ignore_job_signals(true);

    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    unsafe {
        cmd.pre_exec(|| {
            let _ = setpgid(Pid::from_raw(0), Pid::from_raw(0));
            let stdin_fd = std::os::fd::BorrowedFd::borrow_raw(0);
            let _ = tcsetpgrp(stdin_fd, Pid::from_raw(nix::unistd::getpid().as_raw()));
            let default_act = SigAction::new(SigHandler::SigDfl, SaFlags::empty(), SigSet::empty());
            let _ = sigaction(Signal::SIGINT, &default_act);
            let _ = sigaction(Signal::SIGQUIT, &default_act);
            let _ = sigaction(Signal::SIGTSTP, &default_act);
            let _ = sigaction(Signal::SIGTTIN, &default_act);
            let _ = sigaction(Signal::SIGTTOU, &default_act);
            Ok(())
        });
    }

    let exit_code = match cmd.spawn() {
        Ok(child) => {
            let child_pid = Pid::from_raw(child.id() as i32);
            let _ = setpgid(child_pid, child_pid);
            let stdin_fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(0) };
            let _ = tcsetpgrp(stdin_fd, child_pid);

            let mut code = 0;
            loop {
                match waitpid(child_pid, Some(WaitPidFlag::WUNTRACED)) {
                    Ok(WaitStatus::Exited(_, c)) => {
                        code = c;
                        break;
                    }
                    Ok(WaitStatus::Signaled(_, sig, _)) => {
                        code = 128 + sig as i32;
                        break;
                    }
                    Ok(WaitStatus::Stopped(_, _)) => {
                        // Resume stopped child so TTY doesn't hang in demo mode
                        let _ = killpg(child_pid, Signal::SIGCONT);
                    }
                    Err(nix::errno::Errno::EINTR) => continue,
                    _ => break,
                }
            }
            let _ = tcsetpgrp(stdin_fd, shell_pgid);
            code
        }
        Err(e) => {
            eprintln!("Error ejecutando '{program}': {e}");
            127
        }
    };

    ignore_job_signals(false);
    let _ = std::io::stdout().execute(EnterAlternateScreen);
    let _ = enable_raw_mode();
    (exit_code, start.elapsed().as_millis())
}

fn ignore_job_signals(ignore: bool) {
    let handler = if ignore {
        SigHandler::SigIgn
    } else {
        SigHandler::SigDfl
    };
    let act = SigAction::new(handler, SaFlags::empty(), SigSet::empty());
    unsafe {
        let _ = sigaction(Signal::SIGTTOU, &act);
        let _ = sigaction(Signal::SIGTTIN, &act);
        let _ = sigaction(Signal::SIGTSTP, &act);
        let _ = sigaction(Signal::SIGINT, &act);
    }
}

/// Mode A: Executes a pipeline in background thread, streaming lines to `CommandBlock`.
pub fn spawn_piped_pipeline(
    block_id: usize,
    pipeline: Pipeline,
    state: &mut ShellState,
    active_pgid: Arc<AtomicI32>,
    tx: mpsc::Sender<ExecEvent>,
) {
    let cwd = state.cwd.clone();
    let mut env = state.env.clone();
    env.entry("CLICOLOR_FORCE".into()).or_insert_with(|| "1".into());
    env.entry("FORCE_COLOR".into()).or_insert_with(|| "1".into());
    env.entry("CARGO_TERM_COLOR".into()).or_insert_with(|| "always".into());

    // Pre-resolve builtins if pipeline starts with a builtin (e.g., `env | grep PATH`)
    let mut initial_builtin_input: Option<String> = None;
    let mut start_idx = 0;
    if let Some(first) = pipeline.commands.first() {
        if is_builtin(&first.program) {
            if let BuiltinEffect::Output { stdout, exit_code } =
                run_builtin(&first.program, &first.args, state)
            {
                if pipeline.commands.len() == 1 {
                    for line in stdout.lines() {
                        let _ = tx.send(ExecEvent::Line {
                            block_id,
                            line: line.to_string(),
                        });
                    }
                    let _ = tx.send(ExecEvent::Finished {
                        block_id,
                        exit_code,
                        duration_ms: 0,
                    });
                    return;
                }
                initial_builtin_input = Some(stdout);
                start_idx = 1;
            }
        }
    }

    std::thread::spawn(move || {
        let start = Instant::now();
        let cmds = &pipeline.commands[start_idx..];
        if cmds.is_empty() {
            let _ = tx.send(ExecEvent::Finished {
                block_id,
                exit_code: 0,
                duration_ms: 0,
            });
            return;
        }

        let (out_reader, out_writer) = match os_pipe::pipe() {
            Ok(p) => p,
            Err(e) => {
                let _ = tx.send(ExecEvent::Line {
                    block_id,
                    line: format!("pipe error: {e}"),
                });
                let _ = tx.send(ExecEvent::Finished {
                    block_id,
                    exit_code: 1,
                    duration_ms: 0,
                });
                return;
            }
        };

        let mut prev_reader: Option<os_pipe::PipeReader> = None;
        if let Some(builtin_text) = initial_builtin_input {
            if let Ok((r, mut w)) = os_pipe::pipe() {
                std::thread::spawn(move || {
                    let _ = w.write_all(builtin_text.as_bytes());
                });
                prev_reader = Some(r);
            }
        }

        let mut children = Vec::new();
        let mut pgid_raw: i32 = 0;
        let last_idx = cmds.len() - 1;

        for (idx, sc) in cmds.iter().enumerate() {
            let is_last = idx == last_idx;
            let mut next_reader = None;

            let stdin_stdio = if let Some(ref f) = sc.redirects.stdin_file {
                match std::fs::File::open(f) {
                    Ok(file) => Stdio::from(file),
                    Err(e) => {
                        let _ = tx.send(ExecEvent::Line {
                            block_id,
                            line: format!("{f}: {e}"),
                        });
                        let _ = tx.send(ExecEvent::Finished {
                            block_id,
                            exit_code: 1,
                            duration_ms: start.elapsed().as_millis(),
                        });
                        return;
                    }
                }
            } else if let Some(r) = prev_reader.take() {
                Stdio::from(r)
            } else {
                Stdio::null()
            };

            let stdout_stdio = if is_last {
                if let Some((ref path, append)) = sc.redirects.stdout_file {
                    match OpenOptions::new()
                        .create(true)
                        .write(true)
                        .append(append)
                        .truncate(!append)
                        .open(path)
                    {
                        Ok(f) => Stdio::from(f),
                        Err(e) => {
                            let _ = tx.send(ExecEvent::Line {
                                block_id,
                                line: format!("{path}: {e}"),
                            });
                            let _ = tx.send(ExecEvent::Finished {
                                block_id,
                                exit_code: 1,
                                duration_ms: start.elapsed().as_millis(),
                            });
                            return;
                        }
                    }
                } else {
                    Stdio::from(out_writer.try_clone().unwrap())
                }
            } else {
                let (r, w) = os_pipe::pipe().unwrap();
                next_reader = Some(r);
                Stdio::from(w)
            };

            let stderr_stdio = if is_last && sc.redirects.stderr_to_stdout && sc.redirects.stdout_file.is_some() {
                // Redirected to same file handled above if needed; fallback to pipe
                Stdio::from(out_writer.try_clone().unwrap())
            } else {
                Stdio::from(out_writer.try_clone().unwrap())
            };

            let mut cmd = Command::new(&sc.program);
            cmd.args(&sc.args)
                .current_dir(&cwd)
                .env_clear()
                .envs(&env)
                .stdin(stdin_stdio)
                .stdout(stdout_stdio)
                .stderr(stderr_stdio);

            let leader = pgid_raw;
            unsafe {
                cmd.pre_exec(move || {
                    let _ = setpgid(Pid::from_raw(0), Pid::from_raw(leader));
                    Ok(())
                });
            }

            match cmd.spawn() {
                Ok(child) => {
                    if pgid_raw == 0 {
                        pgid_raw = child.id() as i32;
                        active_pgid.store(pgid_raw, Ordering::SeqCst);
                    }
                    children.push(child);
                }
                Err(e) => {
                    let _ = tx.send(ExecEvent::Line {
                        block_id,
                        line: format!("{}: {e}", sc.program),
                    });
                    active_pgid.store(0, Ordering::SeqCst);
                    let _ = tx.send(ExecEvent::Finished {
                        block_id,
                        exit_code: 127,
                        duration_ms: start.elapsed().as_millis(),
                    });
                    return;
                }
            }

            prev_reader = next_reader;
        }

        drop(out_writer);

        let reader = BufReader::new(out_reader);
        for line in reader.lines().map_while(Result::ok) {
            let _ = tx.send(ExecEvent::Line { block_id, line });
        }

        let mut last_code = 0;
        for mut c in children {
            if let Ok(status) = c.wait() {
                last_code = status.code().unwrap_or(1);
            }
        }
        active_pgid.store(0, Ordering::SeqCst);
        let _ = tx.send(ExecEvent::Finished {
            block_id,
            exit_code: last_code,
            duration_ms: start.elapsed().as_millis(),
        });
    });
}
