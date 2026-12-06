//! Token loading (plan 5.5): only from files, read with [`secure_fs::read_private_secret`]
//! (owner-only mode, `O_NOFOLLOW`, size cap). Tokens are never printed: every `Debug` impl here
//! shows `***`, error messages name the file but never its content, and the buffers are wiped on
//! drop by [`PrivateSecret`].

use std::fmt;
use std::path::{Path, PathBuf};

use crate::bridge::config::{BridgeConfig, BridgePaths, Mode};
use crate::secure_fs::{self, PrivateSecret};

/// What a token file must hold (a cheap shape check so a swapped file is caught by `check`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    DiscordBot,
    SlackBot,
    SlackApp,
    Webhook,
}

impl TokenKind {
    fn check(self, s: &str) -> Result<(), &'static str> {
        let ok = match self {
            Self::DiscordBot => s.len() >= 20 && !s.chars().any(char::is_whitespace),
            Self::SlackBot => s.starts_with("xoxb-"),
            Self::SlackApp => s.starts_with("xapp-"),
            Self::Webhook => s.starts_with("https://") && !s.chars().any(char::is_whitespace),
        };
        if ok {
            return Ok(());
        }
        Err(match self {
            Self::DiscordBot => "does not look like a Discord bot token",
            Self::SlackBot => "is not a Slack bot token (xoxb-...)",
            Self::SlackApp => "is not a Slack app-level token (xapp-...)",
            Self::Webhook => "is not an https:// webhook URL",
        })
    }
}

/// A loaded token. `Debug` prints `***`.
pub struct Token {
    pub kind: TokenKind,
    secret: PrivateSecret,
}

impl Token {
    pub fn expose(&self) -> &str {
        self.secret.expose()
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Token({:?}, ***)", self.kind)
    }
}

/// Reads one token file and checks its shape. Errors never contain the file content.
pub fn load_token(path: &Path, kind: TokenKind) -> Result<Token, String> {
    let secret = secure_fs::read_private_secret(path).map_err(|e| format!("{}: {e}", path.display()))?;
    kind.check(secret.expose()).map_err(|why| format!("{}: content {why}", path.display()))?;
    Ok(Token { kind, secret })
}

/// Every token the configured modes need.
#[derive(Default)]
pub struct Secrets {
    pub discord_bot: Option<Token>,
    pub discord_webhook: Option<Token>,
    pub slack_bot: Option<Token>,
    pub slack_app: Option<Token>,
    pub slack_webhook: Option<Token>,
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = |t: &Option<Token>| if t.is_some() { "***" } else { "-" };
        f.debug_struct("Secrets")
            .field("discord_bot", &m(&self.discord_bot))
            .field("discord_webhook", &m(&self.discord_webhook))
            .field("slack_bot", &m(&self.slack_bot))
            .field("slack_app", &m(&self.slack_app))
            .field("slack_webhook", &m(&self.slack_webhook))
            .finish()
    }
}

/// `(config key, path, kind)` for every token file the config requires.
pub fn required_files(cfg: &BridgeConfig, paths: &BridgePaths) -> Vec<(&'static str, PathBuf, TokenKind)> {
    let mut out = Vec::new();
    let mut add = |key, v: &Option<String>, kind| {
        if let Some(p) = v.as_deref().filter(|p| !p.trim().is_empty()) {
            out.push((key, paths.expand(p), kind));
        }
    };
    if let Some(d) = &cfg.discord {
        match d.mode {
            Mode::Bot => add("discord.token_file", &d.token_file, TokenKind::DiscordBot),
            Mode::Webhook => add("discord.webhook_file", &d.webhook_file, TokenKind::Webhook),
        }
    }
    if let Some(s) = &cfg.slack {
        match s.mode {
            Mode::Bot => {
                add("slack.bot_token_file", &s.bot_token_file, TokenKind::SlackBot);
                add("slack.app_token_file", &s.app_token_file, TokenKind::SlackApp);
            }
            Mode::Webhook => add("slack.webhook_file", &s.webhook_file, TokenKind::Webhook),
        }
    }
    out
}

/// Loads every required token; all failures are reported together.
pub fn load_all(cfg: &BridgeConfig, paths: &BridgePaths) -> Result<Secrets, Vec<String>> {
    let mut s = Secrets::default();
    let mut errs = Vec::new();
    for (key, path, kind) in required_files(cfg, paths) {
        match load_token(&path, kind) {
            Ok(t) => {
                let slot = match key {
                    "discord.token_file" => &mut s.discord_bot,
                    "discord.webhook_file" => &mut s.discord_webhook,
                    "slack.bot_token_file" => &mut s.slack_bot,
                    "slack.app_token_file" => &mut s.slack_app,
                    _ => &mut s.slack_webhook,
                };
                *slot = Some(t);
            }
            Err(e) => errs.push(format!("{key}: {e}")),
        }
    }
    if errs.is_empty() { Ok(s) } else { Err(errs) }
}

/// Warning when `path` sits inside a git work tree (plan 5.7: a token could be committed).
pub fn git_worktree_warning(path: &Path) -> Option<String> {
    git_worktree_warning_below(path, None)
}

/// [`git_worktree_warning`] that stops searching at `stop` (exclusive of its parents).
pub fn git_worktree_warning_below(path: &Path, stop: Option<&Path>) -> Option<String> {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.join(".git").exists() {
            return Some(format!("{} is inside the git work tree {}; keep tokens outside repositories", path.display(), d.display()));
        }
        if Some(d) == stop {
            break;
        }
        dir = d.parent();
    }
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn write(dir: &Path, name: &str, body: &str, mode: u32) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    #[test]
    fn loads_owner_only_tokens_and_never_prints_them() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "b", "xoxb-SECRETVALUE\n", 0o600);
        let t = load_token(&p, TokenKind::SlackBot).unwrap();
        assert_eq!(t.expose(), "xoxb-SECRETVALUE");
        assert!(!format!("{t:?}").contains("SECRET"));
        let s = Secrets { slack_bot: Some(t), ..Secrets::default() };
        let dbg = format!("{s:?}");
        assert!(dbg.contains("***") && !dbg.contains("SECRET"), "{dbg}");
    }

    #[test]
    fn refuses_wide_mode_empty_symlink_and_wrong_shape() {
        let dir = tempfile::tempdir().unwrap();
        let wide = write(dir.path(), "w", "xoxb-SECRETVALUE", 0o644);
        let e = load_token(&wide, TokenKind::SlackBot).unwrap_err();
        assert!(!e.contains("SECRET"), "{e}");
        let empty = write(dir.path(), "e", "", 0o600);
        assert!(load_token(&empty, TokenKind::DiscordBot).is_err());
        let link = dir.path().join("l");
        std::os::unix::fs::symlink(dir.path().join("w"), &link).unwrap();
        assert!(load_token(&link, TokenKind::SlackBot).is_err());
        let swapped = write(dir.path(), "s", "xapp-SECRETVALUE", 0o600);
        let e = load_token(&swapped, TokenKind::SlackBot).unwrap_err();
        assert!(e.contains("xoxb") && !e.contains("SECRET"), "{e}");
        let hook = write(dir.path(), "h", "http://example.invalid/x", 0o600);
        assert!(load_token(&hook, TokenKind::Webhook).is_err());
    }

    #[test]
    fn git_tree_is_flagged() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        assert!(git_worktree_warning_below(&dir.path().join("repo/sub/t.token"), Some(dir.path())).is_some());
        assert!(git_worktree_warning_below(&dir.path().join("elsewhere/t.token"), Some(dir.path())).is_none());
    }
}
