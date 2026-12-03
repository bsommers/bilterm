//! Where the thin client's host is and how the client reaches it (pure parsing, every platform):
//!
//! * `Local` (default): the per-user host `main` on this machine, found or started via [`super::ensure`].
//! * `--socket PATH`: an attach socket you name (for example the local end of `ssh -L`); no host is
//!   started and the local crash-loop bookkeeping does not apply.
//! * `--remote [USER@]HOST`: spawns `ssh ... HOST bilterm attach-proxy` and speaks the attach
//!   protocol over the child's stdin/stdout. The remote side finds or starts its own `main`.
//!
//! The remote command is an argv, never a shell line: `BILTERM_REMOTE_COMMAND` is split on
//! whitespace and the token `{dest}` is replaced by the destination (no `{dest}`: it is not added).
//! On a reconnect, `--no-start` is appended when the argv runs `attach-proxy` (default or template).

use std::path::PathBuf;

/// Overrides the default `ssh` command used by `--remote` (argv template, `{dest}` token).
pub const REMOTE_COMMAND_ENV: &str = "BILTERM_REMOTE_COMMAND";
/// Template token replaced by the `--remote` destination.
pub const DEST_TOKEN: &str = "{dest}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transport {
    Local,
    Socket(PathBuf),
    Remote(String),
}

/// Whether `args` name a transport flag (`--remote`, `--socket`, also in `--flag=value` form).
pub fn has_transport_flag(args: &[String]) -> bool {
    args.iter().any(|a| ["--remote", "--socket"].iter().any(|f| a == f || a.strip_prefix(f).is_some_and(|r| r.starts_with('='))))
}

fn flag_value(args: &[String], flag: &str) -> Result<Option<String>, String> {
    let mut found = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let v = if a == flag {
            i += 1;
            Some(args.get(i).cloned().ok_or_else(|| format!("{flag} needs a value"))?)
        } else {
            a.strip_prefix(flag).and_then(|r| r.strip_prefix('=')).map(str::to_string)
        };
        if let Some(v) = v {
            if found.is_some() {
                return Err(format!("{flag} given more than once"));
            }
            found = Some(v);
        }
        i += 1;
    }
    Ok(found)
}

/// Checks a `--remote` destination: non-empty, no leading `-` (it would be read as an `ssh`
/// option), no whitespace or control characters.
pub fn validate_dest(dest: &str) -> Result<(), String> {
    crate::remote::validate_destination(dest).map_err(|e| e.to_string().trim_start_matches("Configuration error: ").to_string())
}

/// Parses `--remote DEST` / `--socket PATH` (mutually exclusive) from the launch arguments.
pub fn parse(args: &[String]) -> Result<Transport, String> {
    let remote = flag_value(args, "--remote")?;
    let socket = flag_value(args, "--socket")?;
    match (remote, socket) {
        (Some(_), Some(_)) => Err("--remote and --socket are mutually exclusive".into()),
        (Some(dest), None) => validate_dest(&dest).map(|()| Transport::Remote(dest)),
        (None, Some(p)) if p.is_empty() || p.starts_with('-') => Err("--socket needs a socket path".into()),
        (None, Some(p)) => Ok(Transport::Socket(PathBuf::from(p))),
        (None, None) => Ok(Transport::Local),
    }
}

/// The default remote command: `ssh -T` with keep-alives (a dead link is noticed in ~45 s),
/// `--` before the destination, then `bilterm attach-proxy` on the remote side. A `reconnect`
/// adds `BatchMode=yes` (the terminal is in raw mode: never prompt) and `--no-start` (only the
/// launch may start the remote host; after `:quit --end` nothing must bring it back).
pub fn default_remote_argv(dest: &str, reconnect: bool) -> Vec<String> {
    let mut v: Vec<String> = ["ssh", "-T", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"].map(String::from).to_vec();
    if reconnect {
        v.extend(["-o".to_string(), "BatchMode=yes".to_string()]);
    }
    v.extend(["--".to_string(), dest.to_string(), "bilterm".to_string(), "attach-proxy".to_string()]);
    if reconnect {
        v.push("--no-start".to_string());
    }
    v
}

/// Expands a whitespace-split argv template: each `{dest}` token becomes `dest`.
pub fn expand_template(template: &str, dest: &str) -> Result<Vec<String>, String> {
    let argv: Vec<String> = template.split_whitespace().map(|t| if t == DEST_TOKEN { dest.to_string() } else { t.to_string() }).collect();
    if argv.is_empty() {
        return Err(format!("{REMOTE_COMMAND_ENV} is empty"));
    }
    Ok(argv)
}

/// The command to run for `--remote dest`: the template (env) when set and non-blank, else ssh.
pub fn remote_argv(dest: &str, template: Option<&str>, reconnect: bool) -> Result<Vec<String>, String> {
    validate_dest(dest)?;
    match template.filter(|t| !t.trim().is_empty()) {
        Some(t) => expand_template(t, dest).map(|mut argv| {
            // A template that runs `attach-proxy` gets the same reconnect rule as the default.
            if reconnect && argv.iter().any(|a| a == "attach-proxy") && !argv.iter().any(|a| a == "--no-start") {
                argv.push("--no-start".to_string());
            }
            argv
        }),
        None => Ok(default_remote_argv(dest, reconnect)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn dest_validation_blocks_option_and_whitespace_injection() {
        for ok in ["host", "user@host", "user@host.example.com", "alias-1", "[::1]", "h:22"] {
            assert!(validate_dest(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-oProxyCommand=x", "-", "host name", "host\tx", "host\nx", "a\u{1b}b", " host"] {
            assert!(validate_dest(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn transport_flags_parse_and_are_mutually_exclusive() {
        assert_eq!(parse(&v(&["--thin"])), Ok(Transport::Local));
        assert_eq!(parse(&v(&["--remote", "u@h"])), Ok(Transport::Remote("u@h".into())));
        assert_eq!(parse(&v(&["--remote=h"])), Ok(Transport::Remote("h".into())));
        assert_eq!(parse(&v(&["--socket", "/x/y.sock"])), Ok(Transport::Socket("/x/y.sock".into())));
        assert_eq!(parse(&v(&["--socket=/s"])), Ok(Transport::Socket("/s".into())));
        assert!(parse(&v(&["--remote", "h", "--socket", "/s"])).unwrap_err().contains("mutually exclusive"));
        assert!(parse(&v(&["--remote"])).unwrap_err().contains("needs a value"));
        assert!(parse(&v(&["--socket"])).is_err());
        assert!(parse(&v(&["--socket", "--remote"])).is_err());
        assert!(parse(&v(&["--remote", "--socket", "/s"])).is_err(), "a flag is never taken as the destination");
        assert!(parse(&v(&["--remote", "-oProxyCommand=sh"])).is_err());
        assert!(parse(&v(&["--remote", "a", "--remote", "b"])).unwrap_err().contains("more than once"));
        assert!(has_transport_flag(&v(&["--remote", "h"])) && has_transport_flag(&v(&["--socket=/s"])));
        assert!(!has_transport_flag(&v(&["--thin", "--remotes"])));
    }

    #[test]
    fn template_expands_whole_dest_tokens_only() {
        assert_eq!(expand_template("ssh -p 2222 {dest} bilterm attach-proxy", "u@h").unwrap(), v(&["ssh", "-p", "2222", "u@h", "bilterm", "attach-proxy"]));
        assert_eq!(expand_template("  /opt/bilterm   attach-proxy ", "h").unwrap(), v(&["/opt/bilterm", "attach-proxy"]), "no {{dest}}: not appended");
        assert_eq!(expand_template("x u@{dest}", "h").unwrap(), v(&["x", "u@{dest}"]), "only a whole token is replaced");
        assert!(expand_template("   ", "h").is_err());
    }

    #[test]
    fn remote_argv_defaults_to_ssh_with_double_dash_before_the_dest() {
        let a = remote_argv("u@h", None, false).unwrap();
        assert_eq!(a, v(&["ssh", "-T", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "--", "u@h", "bilterm", "attach-proxy"]));
        let b = remote_argv("h", Some(" "), true).unwrap();
        assert!(b.windows(2).any(|w| w == ["-o", "BatchMode=yes"]) && b.iter().position(|x| x == "--") < b.iter().position(|x| x == "h"));
        assert_eq!(b.last().map(String::as_str), Some("--no-start"), "a reconnect never starts the remote host");
        assert_eq!(remote_argv("h", Some("relay {dest}"), true).unwrap(), v(&["relay", "h"]));
        assert_eq!(remote_argv("h", Some("ssh -p 2 {dest} bilterm attach-proxy"), true).unwrap().last().map(String::as_str), Some("--no-start"));
        assert_eq!(remote_argv("h", Some("ssh {dest} bilterm attach-proxy"), false).unwrap().last().map(String::as_str), Some("attach-proxy"), "the launch may start the host");
        assert_eq!(remote_argv("h", Some("bilterm attach-proxy --no-start"), true).unwrap().iter().filter(|a| *a == "--no-start").count(), 1);
        assert!(remote_argv("-x", Some("relay {dest}"), false).is_err(), "validated even with a template");
    }
}
