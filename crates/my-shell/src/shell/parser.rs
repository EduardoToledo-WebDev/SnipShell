use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainOp {
    Always,
    And,
    Or,
}

#[derive(Debug, Clone)]
pub struct Redirects {
    pub stdin_file: Option<String>,
    pub stdout_file: Option<(String, bool)>, // (path, append)
    pub stderr_to_stdout: bool,
}

impl Default for Redirects {
    fn default() -> Self {
        Self {
            stdin_file: None,
            stdout_file: None,
            stderr_to_stdout: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SimpleCommand {
    pub program: String,
    pub args: Vec<String>,
    pub redirects: Redirects,
}

#[derive(Debug, Clone)]
pub struct Pipeline {
    pub commands: Vec<SimpleCommand>,
}

#[derive(Debug, Clone)]
pub struct SequenceItem {
    pub op_before: Option<ChainOp>,
    pub pipeline: Pipeline,
}

#[derive(Debug, Clone)]
pub enum ParsedLine {
    Empty,
    SshSigil { alias: String, extra_args: Vec<String> },
    SnipSigil { alias: String, #[allow(dead_code)] extra_args: Vec<String> },
    Sequence(Vec<SequenceItem>),
}

/// Expands `~` and `$VAR` / `${VAR}` in unquoted/double-quoted tokens.
pub fn expand_vars(token: &str, env: &BTreeMap<String, String>) -> String {
    let home = env
        .get("HOME")
        .cloned()
        .or_else(|| std::env::var("HOME").ok())
        .unwrap_or_default();

    let mut s = if token == "~" {
        home.clone()
    } else if let Some(rest) = token.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        token.to_string()
    };

    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(end) = s[i + 2..].find('}') {
                    let var = &s[i + 2..i + 2 + end];
                    if let Some(val) = env.get(var) {
                        out.push_str(val);
                    }
                    i += 2 + end + 1;
                    continue;
                }
            } else {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                if end > start {
                    let var = &s[start..end];
                    if let Some(val) = env.get(var) {
                        out.push_str(val);
                    }
                    i = end;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    s = out;
    s
}

/// Splits input by `;`, `&&`, `||` outside quotes, then parses pipes and redirections.
pub fn parse_line(raw: &str, env: &BTreeMap<String, String>) -> Result<ParsedLine, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ParsedLine::Empty);
    }

    if let Some(rest) = trimmed.strip_prefix('@') {
        let mut parts = shlex::split(rest).unwrap_or_else(|| vec![rest.to_string()]);
        if let Some(alias) = parts.first().cloned() {
            if !alias.is_empty() {
                parts.remove(0);
                return Ok(ParsedLine::SshSigil {
                    alias,
                    extra_args: parts,
                });
            }
        }
    }

    if let Some(rest) = trimmed.strip_prefix('!') {
        let mut parts = shlex::split(rest).unwrap_or_else(|| vec![rest.to_string()]);
        if let Some(alias) = parts.first().cloned() {
            if !alias.is_empty() {
                parts.remove(0);
                return Ok(ParsedLine::SnipSigil {
                    alias,
                    extra_args: parts,
                });
            }
        }
    }

    let chunks = split_chain_ops(trimmed)?;
    let mut seq = Vec::new();
    for (op, chunk) in chunks {
        let pipe_parts = split_pipes(&chunk)?;
        let mut commands = Vec::new();
        for p in pipe_parts {
            commands.push(parse_simple_command(&p, env)?);
        }
        seq.push(SequenceItem {
            op_before: op,
            pipeline: Pipeline { commands },
        });
    }

    Ok(ParsedLine::Sequence(seq))
}

fn split_chain_ops(input: &str) -> Result<Vec<(Option<ChainOp>, String)>, String> {
    let mut res = Vec::new();
    let mut cur = String::new();
    let mut pending_op: Option<ChainOp> = None;
    let mut in_single = false;
    let mut in_double = false;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c == '\'' && !in_double {
            in_single = !in_single;
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '"' && !in_single {
            in_double = !in_double;
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '\\' && !in_single && i + 1 < chars.len() {
            cur.push(c);
            cur.push(chars[i + 1]);
            i += 2;
            continue;
        }

        if !in_single && !in_double {
            if c == '&' && i + 1 < chars.len() && chars[i + 1] == '&' {
                res.push((pending_op, cur.trim().to_string()));
                cur.clear();
                pending_op = Some(ChainOp::And);
                i += 2;
                continue;
            }
            if c == '|' && i + 1 < chars.len() && chars[i + 1] == '|' {
                res.push((pending_op, cur.trim().to_string()));
                cur.clear();
                pending_op = Some(ChainOp::Or);
                i += 2;
                continue;
            }
            if c == ';' {
                if !cur.trim().is_empty() {
                    res.push((pending_op, cur.trim().to_string()));
                    cur.clear();
                    pending_op = Some(ChainOp::Always);
                }
                i += 1;
                continue;
            }
        }
        cur.push(c);
        i += 1;
    }

    if in_single || in_double {
        return Err("Comillas sin cerrar en la línea".into());
    }
    if !cur.trim().is_empty() {
        res.push((pending_op, cur.trim().to_string()));
    }
    Ok(res)
}

fn split_pipes(input: &str) -> Result<Vec<String>, String> {
    let mut res = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c == '\'' && !in_double {
            in_single = !in_single;
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '"' && !in_single {
            in_double = !in_double;
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '\\' && !in_single && i + 1 < chars.len() {
            cur.push(c);
            cur.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '|' && !in_single && !in_double {
            if cur.trim().is_empty() {
                return Err("Pipe vacío inesperado".into());
            }
            res.push(cur.trim().to_string());
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }

    if cur.trim().is_empty() {
        return Err("Comando incompleto después de '|'".into());
    }
    res.push(cur.trim().to_string());
    Ok(res)
}

fn parse_simple_command(input: &str, env: &BTreeMap<String, String>) -> Result<SimpleCommand, String> {
    // Keep empty quoted strings like `snip ""` intact!
    let raw_tokens = shlex::split(input).ok_or_else(|| format!("Error de sintaxis en: {input}"))?;
    if raw_tokens.is_empty() {
        return Err("Comando vacío".into());
    }

    let mut tokens = Vec::new();
    let mut redirects = Redirects::default();
    let mut i = 0;

    while i < raw_tokens.len() {
        let tok = &raw_tokens[i];
        if tok == "2>&1" {
            redirects.stderr_to_stdout = true;
            i += 1;
        } else if tok == ">>" {
            let target = raw_tokens
                .get(i + 1)
                .ok_or_else(|| "Falta archivo tras '>>'".to_string())?;
            redirects.stdout_file = Some((expand_vars(target, env), true));
            i += 2;
        } else if tok == ">" {
            let target = raw_tokens
                .get(i + 1)
                .ok_or_else(|| "Falta archivo tras '>'".to_string())?;
            redirects.stdout_file = Some((expand_vars(target, env), false));
            i += 2;
        } else if tok == "<" {
            let target = raw_tokens
                .get(i + 1)
                .ok_or_else(|| "Falta archivo tras '<'".to_string())?;
            redirects.stdin_file = Some(expand_vars(target, env));
            i += 2;
        } else {
            tokens.push(expand_vars(tok, env));
            i += 1;
        }
    }

    if tokens.is_empty() {
        return Err("Falta el nombre del comando".into());
    }

    let program = tokens.remove(0);
    Ok(SimpleCommand {
        program,
        args: tokens,
        redirects,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pipes_and_sigils() {
        let env = BTreeMap::new();
        assert!(matches!(
            parse_line("@oci-arm -L 5432:localhost:5432", &env).unwrap(),
            ParsedLine::SshSigil { alias, .. } if alias == "oci-arm"
        ));

        let seq = match parse_line("ls -la | grep Cargo > out.txt", &env).unwrap() {
            ParsedLine::Sequence(s) => s,
            _ => panic!("expected sequence"),
        };
        assert_eq!(seq[0].pipeline.commands.len(), 2);
        assert_eq!(
            seq[0].pipeline.commands[1].redirects.stdout_file,
            Some(("out.txt".into(), false))
        );
    }

    #[test]
    fn preserves_empty_quotes_for_snip() {
        let env = BTreeMap::new();
        let seq = match parse_line(r#"snip "" -a test"#, &env).unwrap() {
            ParsedLine::Sequence(s) => s,
            _ => panic!("expected sequence"),
        };
        assert_eq!(seq[0].pipeline.commands[0].program, "snip");
        assert_eq!(seq[0].pipeline.commands[0].args, vec!["", "-a", "test"]);
    }
}
