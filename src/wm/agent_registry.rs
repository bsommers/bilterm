//! The one table of agent CLIs Bilterm recognises, with how each is shown.
//!
//! Detection (`pane_names::detect_agent`) and every badge surface (drawer, tray, pane title bar,
//! RPC, the GUI vector badge) read this table, so adding an agent is one row.
//!
//! Glyphs are generic Unicode symbols and letters picked for being single-cell and distinct;
//! they are not vendor logos or trademark artwork. Short or common words (`pi`, `amp`, `crush`)
//! are matched only as exact program names, never as title substrings.

use ratatui::style::Color;

use crate::config::agents::AgentProfile;

/// Outline of the GUI vector badge (the TUI uses the text glyph).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeShape {
    Circle,
    Square,
    Diamond,
    Hexagon,
}

/// GUI badge spec: a letter on a shape, tinted with the agent colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiBadge {
    pub letter: char,
    pub shape: BadgeShape,
}

/// One known agent.
#[derive(Clone, Copy, Debug)]
pub struct AgentSpec {
    /// Stable id (also the `<kind>` of automatic pane names).
    pub id: &'static str,
    /// Short label shown next to the glyph.
    pub label: &'static str,
    /// Exact lower-case program names (comm, argv0, argv1 of an interpreter).
    pub names: &'static [&'static str],
    /// The id and names may also be found as a word in the window title. Off for short words.
    pub title_words: bool,
    /// Single-cell Unicode glyph.
    pub glyph: &'static str,
    /// Single-cell ASCII fallback (ASCII / CP437 glyph packs).
    pub ascii: &'static str,
    pub color: (u8, u8, u8),
    pub gui: GuiBadge,
}

const fn gb(letter: char, shape: BadgeShape) -> GuiBadge {
    GuiBadge { letter, shape }
}

use BadgeShape::{Circle, Diamond, Hexagon, Square};

/// Every agent recognised without any `[agents.<name>]` profile.
pub const AGENTS: &[AgentSpec] = &[
    AgentSpec { id: "claude", label: "claude", names: &["claude", "claude-code"], title_words: true, glyph: "✺", ascii: "C", color: (217, 119, 87), gui: gb('C', Circle) },
    AgentSpec { id: "codex", label: "codex", names: &["codex"], title_words: true, glyph: "◈", ascii: "X", color: (16, 185, 129), gui: gb('X', Hexagon) },
    AgentSpec { id: "gemini", label: "gemini", names: &["gemini", "gemini-cli"], title_words: true, glyph: "✦", ascii: "G", color: (96, 165, 250), gui: gb('G', Diamond) },
    AgentSpec { id: "agy", label: "agy", names: &["agy", "antigravity"], title_words: true, glyph: "▲", ascii: "A", color: (167, 139, 250), gui: gb('A', Diamond) },
    AgentSpec { id: "cursor-agent", label: "cursor", names: &["cursor-agent"], title_words: true, glyph: "➤", ascii: "R", color: (148, 163, 184), gui: gb('R', Square) },
    AgentSpec { id: "grok", label: "grok", names: &["grok", "grok-cli", "grok-build"], title_words: true, glyph: "⊗", ascii: "K", color: (226, 232, 240), gui: gb('K', Square) },
    AgentSpec { id: "pi", label: "pi", names: &["pi", "pi-coding-agent"], title_words: false, glyph: "π", ascii: "P", color: (244, 114, 182), gui: gb('P', Circle) },
    AgentSpec { id: "opencode", label: "opencode", names: &["opencode"], title_words: true, glyph: "◧", ascii: "O", color: (56, 189, 248), gui: gb('O', Square) },
    AgentSpec { id: "aider", label: "aider", names: &["aider"], title_words: true, glyph: "⌘", ascii: "D", color: (132, 204, 22), gui: gb('D', Square) },
    AgentSpec { id: "goose", label: "goose", names: &["goose"], title_words: true, glyph: "❦", ascii: "J", color: (251, 191, 36), gui: gb('J', Circle) },
    AgentSpec { id: "amp", label: "amp", names: &["amp"], title_words: false, glyph: "∿", ascii: "M", color: (251, 113, 133), gui: gb('M', Hexagon) },
    AgentSpec { id: "qwen", label: "qwen", names: &["qwen", "qwen-code"], title_words: true, glyph: "◐", ascii: "Q", color: (129, 140, 248), gui: gb('Q', Circle) },
    AgentSpec { id: "crush", label: "crush", names: &["crush"], title_words: false, glyph: "❖", ascii: "H", color: (232, 121, 249), gui: gb('H', Hexagon) },
    AgentSpec { id: "copilot", label: "copilot", names: &["copilot", "gh-copilot"], title_words: true, glyph: "◉", ascii: "L", color: (45, 212, 191), gui: gb('L', Circle) },
    AgentSpec { id: "ollama", label: "ollama", names: &["ollama"], title_words: true, glyph: "◍", ascii: "Y", color: (214, 211, 209), gui: gb('Y', Circle) },
];

/// Glyph of a configured profile with no registry entry and no `icon` override.
const GENERIC_AGENT: (&str, &str) = ("●", "*");

/// Normalised program name: lower-case, no `.exe`.
fn norm(word: &str) -> String {
    let w = word.to_ascii_lowercase();
    w.strip_suffix(".exe").unwrap_or(&w).to_string()
}

/// Spec with this id.
pub fn spec(id: &str) -> Option<&'static AgentSpec> {
    AGENTS.iter().find(|a| a.id == id)
}

/// Spec whose program names include exactly `word` (a basename).
pub fn by_program(word: &str) -> Option<&'static AgentSpec> {
    let w = norm(word);
    if w.is_empty() {
        return None;
    }
    AGENTS.iter().find(|a| a.id == w || a.names.contains(&w.as_str()))
}

/// Spec whose id or name is one of the (lower-case) title `words`; only `title_words` specs.
pub fn by_title_words(words: &[String]) -> Option<&'static AgentSpec> {
    AGENTS
        .iter()
        .filter(|a| a.title_words)
        .find(|a| words.iter().any(|w| w == a.id || a.names.contains(&w.as_str())))
}

/// How a pane's agent or process is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    /// Agent id, or `None` for a plain process.
    pub agent: Option<String>,
    pub glyph: String,
    pub label: String,
    pub color: (u8, u8, u8),
    pub gui: Option<GuiBadge>,
}

impl Badge {
    /// `<glyph> <label>`.
    pub fn text(&self) -> String {
        format!("{} {}", self.glyph, self.label)
    }

    pub fn color(&self) -> Color {
        Color::Rgb(self.color.0, self.color.1, self.color.2)
    }
}

/// A one-cell glyph from user config (`icon = "..."`): the first char when it is one cell wide.
fn one_cell(raw: &str) -> Option<String> {
    use unicode_width::UnicodeWidthChar;
    let c = raw.trim().chars().next()?;
    (c.width() == Some(1) && !c.is_control()).then(|| c.to_string())
}

/// `#rrggbb` (or `rrggbb`) to a colour.
pub fn parse_hex_color(raw: &str) -> Option<(u8, u8, u8)> {
    let h = raw.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some((p(0)?, p(2)?, p(4)?))
}

/// Badge of agent `id`, with the optional `[agents.<name>]` profile overriding label, icon, colour.
pub fn agent_badge(id: &str, profile: Option<&AgentProfile>, ascii: bool) -> Badge {
    let spec = spec(id);
    let (glyph, label, color) = match spec {
        Some(s) => (if ascii { s.ascii } else { s.glyph }, s.label, s.color),
        None => (if ascii { GENERIC_AGENT.1 } else { GENERIC_AGENT.0 }, id, (148, 163, 184)),
    };
    let mut b = Badge {
        agent: Some(id.to_string()),
        glyph: glyph.to_string(),
        label: label.to_string(),
        color,
        gui: spec.map(|s| s.gui),
    };
    if let Some(p) = profile {
        if let Some(l) = p.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            b.label = crate::vt::sanitize_display(l, 16);
        }
        if let Some(i) = p.icon.as_deref().and_then(one_cell) {
            // An ASCII look keeps its fallback unless the override is itself ASCII.
            if !ascii || i.is_ascii() {
                b.glyph = i;
            }
        }
        if let Some(c) = p.color.as_deref().and_then(parse_hex_color) {
            b.color = c;
        }
    }
    b
}

/// Generic glyph for a non-agent foreground program.
pub fn process_glyph(process: &str, ascii: bool) -> &'static str {
    let p = norm(process);
    let (uni, asc) = match p.as_str() {
        "bash" | "sh" | "dash" | "zsh" | "fish" | "ksh" | "csh" | "tcsh" | "nu" | "pwsh" | "powershell" | "cmd" => ("$", "$"),
        "vim" | "nvim" | "vi" | "nano" | "emacs" | "hx" | "helix" | "micro" => ("✎", "e"),
        "ssh" | "mosh" | "sftp" | "scp" => ("⇄", "~"),
        "git" | "lazygit" | "tig" | "gh" => ("±", "g"),
        "cargo" | "rustc" | "make" | "cmake" | "ninja" | "gcc" | "clang" | "go" | "npm" | "pnpm" | "yarn" => ("⚙", "#"),
        "htop" | "btop" | "top" | "atop" => ("▤", "="),
        "tmux" | "screen" | "zellij" => ("❐", "+"),
        _ => ("›", ">"),
    };
    if ascii { asc } else { uni }
}

/// Badge of a plain foreground process.
pub fn process_badge(process: &str, ascii: bool) -> Badge {
    Badge {
        agent: None,
        glyph: process_glyph(process, ascii).to_string(),
        label: process.to_string(),
        color: (148, 163, 184),
        gui: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn table_is_consistent() {
        for (i, a) in AGENTS.iter().enumerate() {
            assert_eq!(a.glyph.width(), 1, "{}", a.id);
            assert_eq!(a.ascii.len(), 1, "{}", a.id);
            assert!(a.ascii.is_ascii());
            assert!(a.names.contains(&a.id), "{} must list its own id", a.id);
            for b in &AGENTS[i + 1..] {
                assert_ne!(a.id, b.id);
                assert_ne!(a.glyph, b.glyph, "{} vs {}", a.id, b.id);
                assert_ne!(a.ascii, b.ascii, "{} vs {}", a.id, b.id);
                assert!(a.names.iter().all(|n| !b.names.contains(n)), "{} vs {}", a.id, b.id);
            }
        }
        for want in ["claude", "codex", "gemini", "agy", "cursor-agent", "grok", "pi", "opencode", "aider", "goose", "amp", "qwen", "crush", "copilot", "ollama"] {
            assert!(spec(want).is_some(), "{want}");
        }
    }

    #[test]
    fn process_glyphs_are_one_cell() {
        for p in ["bash", "vim", "ssh", "git", "cargo", "htop", "tmux", "whatever"] {
            assert_eq!(process_glyph(p, false).width(), 1);
            assert_eq!(process_glyph(p, true).len(), 1);
        }
    }

    #[test]
    fn profile_overrides_label_icon_color() {
        let p = AgentProfile { label: Some("Clod".into()), icon: Some("Z".into()), color: Some("#102030".into()), ..Default::default() };
        let b = agent_badge("claude", Some(&p), false);
        assert_eq!((b.label.as_str(), b.glyph.as_str(), b.color), ("Clod", "Z", (0x10, 0x20, 0x30)));
        let wide = AgentProfile { icon: Some("日".into()), color: Some("nope".into()), ..Default::default() };
        let b = agent_badge("claude", Some(&wide), false);
        assert_eq!(b.glyph, "✺", "wide icon refused");
        assert_eq!(b.color, spec("claude").unwrap().color, "bad colour refused");
        let b = agent_badge("claude", Some(&AgentProfile { icon: Some("é".into()), ..Default::default() }), true);
        assert_eq!(b.glyph, "C", "ascii look keeps its fallback for a non-ascii override");
    }

    #[test]
    fn unknown_profile_name_gets_generic_badge() {
        let b = agent_badge("mytool", None, false);
        assert_eq!((b.glyph.as_str(), b.label.as_str()), ("●", "mytool"));
        assert_eq!(agent_badge("mytool", None, true).glyph, "*");
    }
}
