//! Platform-neutral command grammar (plan 5.1), ported from the reference prototype's parser
//! together with its test vectors. Fixed verb list; anything else is ignored. Unprefixed text is
//! a prompt only when it replies to an alert this bridge posted.

use crate::bridge::transport::ReplyRef;

/// The fixed inbound verb list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Help,
    List,
    Coords,
    Last,
    Prompt,
    Approve,
    Interrupt,
    Send,
}

impl Verb {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::List => "list",
            Self::Coords => "coords",
            Self::Last => "last",
            Self::Prompt => "prompt",
            Self::Approve => "approve",
            Self::Interrupt => "interrupt",
            Self::Send => "send",
        }
    }

    /// Verbs that write to a pane (5.3 precision rule, 5.4 write policy).
    pub fn is_write(self) -> bool {
        matches!(self, Self::Prompt | Self::Approve | Self::Interrupt | Self::Send)
    }
}

/// Where the command's target comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetRef {
    None,
    /// Typed by the user.
    Explicit(String),
    /// The bridge alert this message replies to: reply-map `pane_key` first, else `fallback`
    /// (a coordinate or project recovered from the alert text).
    Reply { message_id: String, fallback: Option<String> },
}

/// A parsed command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub verb: Verb,
    pub target: TargetRef,
    /// Prompt/send text, approve answer (`yes`/`no`/`esc`), `all` for `!list all`, coordinate for `!coords`.
    pub text: String,
}

impl Command {
    pub fn from_reply(&self) -> bool {
        matches!(self.target, TargetRef::Reply { .. })
    }
}

/// Parser result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    Command(Command),
    /// A known verb used wrongly: reply with this usage line.
    Usage(&'static str),
    /// Not for the bridge (plain chat, unknown `!verb`).
    Ignore,
}

const PREFIX: char = '!';

/// Extracts a target coordinate or project name from an alert's text: a bracketed coordinate
/// (`[d0:w1:main:y2]`, `[w1:p2]`, `[bilterm:...]`) in the first two non-empty lines, else the
/// backticked project of a `**Title** · `project`` header line.
pub fn extract_target_from_alert(content: &str) -> Option<String> {
    let lines: Vec<&str> = content.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    for line in lines.iter().take(2) {
        if let Some(t) = bracket_coord(line) {
            return Some(t);
        }
    }
    webhook_header_project(lines.first()?)
}

fn bracket_coord(line: &str) -> Option<String> {
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        let inner = &after[..close];
        if !inner.is_empty() && !inner.chars().any(char::is_whitespace) && is_coord_like(inner) {
            return Some(inner.to_string());
        }
        rest = &after[close + 1..];
    }
    None
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_coord_like(s: &str) -> bool {
    if s.strip_prefix("bilterm:").or_else(|| s.strip_prefix("herdr:")).is_some_and(|r| !r.is_empty()) {
        return true;
    }
    let parts: Vec<&str> = s.split(':').collect();
    match parts.as_slice() {
        [w, p] => w.strip_prefix('w').is_some_and(digits) && p.strip_prefix('p').is_some_and(digits),
        [d, w, _, ..] => d.strip_prefix('d').is_some_and(digits) && w.strip_prefix('w').is_some_and(digits),
        _ => false,
    }
}

/// `**Title**( (detail))? [·•|-] `project``.
fn webhook_header_project(line: &str) -> Option<String> {
    let rest = line.strip_prefix("**")?;
    let end = rest.find("**")?;
    if end == 0 || rest[..end].contains('*') {
        return None;
    }
    let mut rest = rest[end + 2..].trim_start();
    if let Some(r) = rest.strip_prefix('(') {
        rest = r[r.find(')')? + 1..].trim_start();
    }
    let rest = rest.strip_prefix(['·', '•', '|', '-'])?.trim_start();
    let inner = rest.strip_prefix('`')?;
    let close = inner.find('`')?;
    let project = inner[..close].trim();
    (!project.is_empty() && !project.contains('\n')).then(|| project.to_string())
}

fn split_first(rest: &str) -> (&str, &str) {
    let rest = rest.trim();
    match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    }
}

fn cmd(verb: Verb, target: TargetRef, text: &str) -> Parsed {
    Parsed::Command(Command { verb, target, text: text.to_string() })
}

fn explicit(t: &str) -> TargetRef {
    TargetRef::Explicit(t.to_string())
}

/// Normalizes an approve answer; `None` when it is not one.
pub fn approve_answer(s: &str) -> Option<&'static str> {
    match s.to_ascii_lowercase().as_str() {
        "yes" | "y" => Some("yes"),
        "no" | "n" => Some("no"),
        "esc" => Some("esc"),
        _ => None,
    }
}

/// Parses one message. `reply` is honoured only when it points at a bridge-posted message.
pub fn parse(content: &str, reply: Option<&ReplyRef>) -> Parsed {
    let body = content.trim();
    if body.is_empty() {
        return Parsed::Ignore;
    }
    let reply_target = reply.filter(|r| r.from_bridge).map(|r| TargetRef::Reply {
        message_id: r.message_id.clone(),
        fallback: extract_target_from_alert(&r.content),
    });
    let Some(without) = body.strip_prefix(PREFIX) else {
        return match reply_target {
            Some(t) => cmd(Verb::Prompt, t, body),
            None => Parsed::Ignore,
        };
    };
    let (raw_verb, rest) = split_first(without);
    if raw_verb.is_empty() {
        return Parsed::Ignore;
    }
    let verb = match raw_verb.to_ascii_lowercase().as_str() {
        "help" | "h" => return cmd(Verb::Help, TargetRef::None, ""),
        "list" | "ls" => {
            let all = rest.eq_ignore_ascii_case("all");
            return cmd(Verb::List, TargetRef::None, if all { "all" } else { "" });
        }
        "coords" => {
            let (c, _) = split_first(rest);
            return if c.is_empty() { Parsed::Usage("Usage: !coords <coord>") } else { cmd(Verb::Coords, TargetRef::None, c) };
        }
        "prompt" | "p" => Verb::Prompt,
        "send" => Verb::Send,
        "approve" => Verb::Approve,
        "interrupt" | "stop" | "int" => Verb::Interrupt,
        "last" => Verb::Last,
        _ => return Parsed::Ignore,
    };
    match verb {
        Verb::Prompt | Verb::Send => {
            let usage = if verb == Verb::Prompt { "Usage: !prompt <target> <text>" } else { "Usage: !send <target> <text>" };
            if rest.is_empty() {
                return Parsed::Usage(usage);
            }
            let (first, tail) = split_first(rest);
            if !tail.is_empty() {
                return cmd(verb, explicit(first), tail);
            }
            match reply_target {
                Some(t) => cmd(verb, t, rest),
                None => Parsed::Usage(usage),
            }
        }
        Verb::Approve => {
            const USAGE: &str = "Usage: !approve <target> [yes|no|esc]";
            if rest.is_empty() {
                return reply_target.map_or(Parsed::Usage(USAGE), |t| cmd(verb, t, "yes"));
            }
            let (first, tail) = split_first(rest);
            if let (Some(t), Some(a), true) = (reply_target, approve_answer(first), tail.is_empty()) {
                return cmd(verb, t, a);
            }
            let (answer, extra) = split_first(if tail.is_empty() { "yes" } else { tail });
            match approve_answer(answer) {
                Some(a) if extra.is_empty() => cmd(verb, explicit(first), a),
                _ => Parsed::Usage(USAGE),
            }
        }
        _ => {
            let usage = if verb == Verb::Last { "Usage: !last <target>" } else { "Usage: !interrupt <target>" };
            if rest.is_empty() {
                return reply_target.map_or(Parsed::Usage(usage), |t| cmd(verb, t, ""));
            }
            let (first, _) = split_first(rest);
            cmd(verb, explicit(first), "")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vectors ported from the prototype's parser tests.
    const FINISHED: &str = "**Claude finished** · `laser-cutter`\nI've updated `docs/CHECKPOINT.md`, committed it and pushed it.\n";
    const NEEDS_YOU: &str = "**Claude needs you** (permission_prompt) · `bilterm`\nAllow running cargo test?\n";
    const COORD_MSG: &str = "**Agent alert** [d0:w1:OR-Math:y2] · `solvers`\nBlocked on approval.\n";

    fn alert(content: &str) -> ReplyRef {
        ReplyRef { message_id: "a1".into(), from_bridge: true, content: content.into() }
    }

    fn reply_fb(p: &Parsed) -> Option<String> {
        match p {
            Parsed::Command(Command { target: TargetRef::Reply { fallback, .. }, .. }) => fallback.clone(),
            _ => None,
        }
    }

    fn c(p: Parsed) -> Command {
        match p {
            Parsed::Command(c) => c,
            other => panic!("not a command: {other:?}"),
        }
    }

    #[test]
    fn extracts_webhook_project() {
        assert_eq!(extract_target_from_alert(FINISHED).as_deref(), Some("laser-cutter"));
        assert_eq!(extract_target_from_alert(NEEDS_YOU).as_deref(), Some("bilterm"));
    }

    #[test]
    fn prefers_explicit_bracket_coord() {
        assert_eq!(extract_target_from_alert(COORD_MSG).as_deref(), Some("d0:w1:OR-Math:y2"));
        assert_eq!(extract_target_from_alert("**Alert** [herdr:w12:pC] · `bilterm`\n").as_deref(), Some("herdr:w12:pC"));
        assert_eq!(extract_target_from_alert("**claude done** · `p` · [d0:w1:main:y2] `w1:p2`").as_deref(), Some("d0:w1:main:y2"));
        assert_eq!(extract_target_from_alert("x [w1:p7] y").as_deref(), Some("w1:p7"));
        assert_eq!(extract_target_from_alert("[not a coord] plain").as_deref(), None);
    }

    #[test]
    fn native_reply_routes_plain_text_as_prompt() {
        let p = parse("run the A5 hardware check", Some(&alert(FINISHED)));
        assert_eq!(reply_fb(&p).as_deref(), Some("laser-cutter"));
        let c = c(p);
        assert_eq!((c.verb, c.text.as_str()), (Verb::Prompt, "run the A5 hardware check"));
        assert!(c.from_reply());
    }

    #[test]
    fn native_reply_with_prefixed_commands() {
        let last = parse("!last", Some(&alert(FINISHED)));
        assert_eq!(reply_fb(&last).as_deref(), Some("laser-cutter"));
        assert_eq!(c(last).verb, Verb::Last);
        let int = parse("!interrupt", Some(&alert(FINISHED)));
        assert_eq!((c(int.clone()).verb, reply_fb(&int).as_deref()), (Verb::Interrupt, Some("laser-cutter")));
        let app = parse("!approve yes", Some(&alert(NEEDS_YOU)));
        assert_eq!(reply_fb(&app).as_deref(), Some("bilterm"));
        assert_eq!(c(app).text, "yes");
        assert_eq!(c(parse("!approve", Some(&alert(NEEDS_YOU)))).text, "yes");
        assert_eq!(c(parse("!approve n", Some(&alert(NEEDS_YOU)))).text, "no");
    }

    #[test]
    fn explicit_commands() {
        assert_eq!(c(parse("!list", None)).verb, Verb::List);
        assert_eq!(c(parse("!ls all", None)).text, "all");
        let p = c(parse("!p d0:w1:OR-Math:y2 check parity", None));
        assert_eq!((p.verb, p.target, p.text.as_str()), (Verb::Prompt, explicit("d0:w1:OR-Math:y2"), "check parity"));
        let s = c(parse("!send w1:p3 cargo test", None));
        assert_eq!((s.verb, s.target, s.text.as_str()), (Verb::Send, explicit("w1:p3"), "cargo test"));
        let a = c(parse("!approve w1:p2 esc", None));
        assert_eq!((a.target, a.text.as_str()), (explicit("w1:p2"), "esc"));
        assert_eq!(c(parse("!approve w1:p2", None)).text, "yes");
        assert_eq!(c(parse("!stop @claude", None)).target, explicit("@claude"));
        assert_eq!(c(parse("!coords d0:w1:*:y2", None)).text, "d0:w1:*:y2");
        assert_eq!(c(parse("!HELP", None)).verb, Verb::Help);
        let multi = c(parse("!prompt w1:p2 line one\nline two", None));
        assert_eq!(multi.text, "line one\nline two");
    }

    #[test]
    fn ignores_plain_chat_and_unknown_verbs() {
        assert_eq!(parse("hello everyone", None), Parsed::Ignore);
        assert_eq!(parse("!rm -rf /", None), Parsed::Ignore);
        assert_eq!(parse("!", None), Parsed::Ignore);
        assert_eq!(parse("   ", None), Parsed::Ignore);
        // A reply to a message the bridge did not post is plain chat.
        let foreign = ReplyRef { message_id: "x".into(), from_bridge: false, content: FINISHED.into() };
        assert_eq!(parse("run it", Some(&foreign)), Parsed::Ignore);
        assert!(matches!(parse("!last", Some(&foreign)), Parsed::Usage(_)));
    }

    #[test]
    fn usage_for_incomplete_commands() {
        for t in ["!prompt", "!prompt w1:p2", "!send", "!last", "!interrupt", "!approve", "!approve w1:p2 maybe", "!coords"] {
            assert!(matches!(parse(t, None), Parsed::Usage(_)), "{t}");
        }
        // `!prompt <one word>` as a reply prompts the alert's pane with that word.
        let p = c(parse("!prompt continue", Some(&alert(COORD_MSG))));
        assert_eq!((p.verb, p.text.as_str()), (Verb::Prompt, "continue"));
        assert!(p.from_reply());
    }

    #[test]
    fn write_verbs() {
        assert!(Verb::Prompt.is_write() && Verb::Approve.is_write() && Verb::Interrupt.is_write() && Verb::Send.is_write());
        assert!(!Verb::Last.is_write() && !Verb::List.is_write() && !Verb::Coords.is_write() && !Verb::Help.is_write());
    }
}
