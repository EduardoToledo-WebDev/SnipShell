use std::ffi::OsString;

use clap::{Args, Parser, Subcommand};

#[derive(Debug, Clone, Args, Default)]
pub struct SaveFlags {
    #[arg(short = 'a', long = "alias")]
    pub alias: Option<String>,
    #[arg(short = 'd', long = "desc")]
    pub desc: Option<String>,
    #[arg(short = 't', long = "tags")]
    pub tags: Vec<String>,
    #[arg(short = 's', long = "ssh")]
    pub ssh: bool,
    #[arg(short = 'k', long = "key")]
    pub key: Option<String>,
    #[arg(short = 'K', long = "select-key")]
    pub select_key: bool,
    #[arg(short = 'p', long = "port", default_value_t = 22)]
    pub port: u16,
    #[arg(short = 'e', long = "extra")]
    pub extra: Option<String>,
    #[arg(short = 'n', long = "note")]
    pub note: bool,
    #[arg(short = 'f', long = "force")]
    pub force: bool,
}

#[derive(Debug, Clone, Subcommand)]
pub enum SnipSubcommand {
    Run {
        alias: String,
        #[arg(long = "param")]
        params: Vec<String>,
    },
    Ssh {
        alias: Option<String>,
        #[arg(short = 'K', long = "select-key")]
        select_key: bool,
    },
    List {
        #[arg(short = 't', long = "tags")]
        tag: Option<String>,
        #[arg(long = "json")]
        json: bool,
    },
    Rm {
        alias: String,
    },
}

#[derive(Debug, Parser)]
#[command(name = "snip", about = "Snipnote — snippets, notas y hosts SSH", args_conflicts_with_subcommands = true)]
struct SnipCliRaw {
    #[command(subcommand)]
    subcommand: Option<SnipSubcommand>,

    /// Payload rápido o `""` para capturar el último comando
    payload: Option<String>,

    #[command(flatten)]
    flags: SaveFlags,
}

#[derive(Debug, Clone)]
pub enum SnipAction {
    InteractiveSearch { ssh_only: bool, tag: Option<String> },
    SaveFromHistory(SaveFlags),
    QuickSave { payload: String, flags: SaveFlags },
    Subcommand(SnipSubcommand),
}

/// Shared parser using `clap::try_parse_from` so `my-shell` never exits on bad flags.
pub fn parse_snip_args<I, T>(args: I) -> Result<SnipAction, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let raw = SnipCliRaw::try_parse_from(args)?;
    if let Some(sub) = raw.subcommand {
        return Ok(SnipAction::Subcommand(sub));
    }

    match raw.payload {
        Some(p) if p.is_empty() => Ok(SnipAction::SaveFromHistory(raw.flags)),
        Some(payload) => Ok(SnipAction::QuickSave {
            payload,
            flags: raw.flags,
        }),
        None => Ok(SnipAction::InteractiveSearch {
            ssh_only: raw.flags.ssh,
            tag: raw.flags.tags.into_iter().next(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quick_save_and_empty_history_capture() {
        let a = parse_snip_args(["snip", "docker ps", "-a", "dps", "-t", "docker,dev"]).unwrap();
        match a {
            SnipAction::QuickSave { payload, flags } => {
                assert_eq!(payload, "docker ps");
                assert_eq!(flags.alias.as_deref(), Some("dps"));
                assert_eq!(flags.tags, vec!["docker,dev"]);
            }
            _ => panic!("expected QuickSave"),
        }

        let b = parse_snip_args(["snip", "", "-a", "last"]).unwrap();
        match b {
            SnipAction::SaveFromHistory(flags) => {
                assert_eq!(flags.alias.as_deref(), Some("last"));
            }
            _ => panic!("expected SaveFromHistory"),
        }
    }

    #[test]
    fn parses_subcommands_without_exiting() {
        let c = parse_snip_args(["snip", "list", "-t", "prod"]).unwrap();
        assert!(matches!(c, SnipAction::Subcommand(SnipSubcommand::List { .. })));

        let err = parse_snip_args(["snip", "--help"]);
        assert!(err.is_err());
    }
}
