//! Parser for `:quake` / `:guake` (`QT1`).

use super::ColonCommand;
use crate::wm::quick_terminal::{FloatRect, QuickOp, QuickPreset};

pub const QUAKE_USAGE: &str = "Usage: :quake [show|hide|focus|state|size <drop [<pct>]|full|half-h [bottom]|half-v [left]|tl|tr|bl|br|float [<x> <y> <w> <h>]>]";

/// Parses the arguments after `:quake` / `:guake`.
pub(super) fn parse(args: &[&str]) -> Result<ColonCommand, String> {
    let op = match args {
        [] | ["toggle"] => return Ok(ColonCommand::QuakeToggle),
        ["show" | "open"] => QuickOp::Show,
        ["hide" | "close"] => QuickOp::Hide,
        ["focus"] => QuickOp::Focus,
        ["state" | "status"] => QuickOp::State,
        ["size", "drop", pct] => QuickOp::DropHeight(pct.parse::<u16>().map_err(|_| QUAKE_USAGE.to_string())?),
        ["size", "float", x, y, w, h] => {
            let n = |s: &&str| s.parse::<u16>().map_err(|_| QUAKE_USAGE.to_string());
            QuickOp::SetFloatRect(FloatRect { x: n(x)?, y: n(y)?, w: n(w)?, h: n(h)? })
        }
        ["size", rest @ ..] => QuickOp::Size(QuickPreset::parse(rest).ok_or_else(|| QUAKE_USAGE.to_string())?),
        _ => return Err(QUAKE_USAGE.to_string()),
    };
    Ok(ColonCommand::QuickTerminal(op))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    #[test]
    fn parses_quake_verbs() {
        assert_eq!(parse_colon_command(":quake"), Some(Ok(ColonCommand::QuakeToggle)));
        assert_eq!(
            parse_colon_command(":quake size half-v left"),
            Some(Ok(ColonCommand::QuickTerminal(QuickOp::Size(QuickPreset::HalfLeft))))
        );
        assert_eq!(
            parse_colon_command(":quake size float 10 10 50 50"),
            Some(Ok(ColonCommand::QuickTerminal(QuickOp::SetFloatRect(FloatRect { x: 10, y: 10, w: 50, h: 50 }))))
        );
        assert!(parse_colon_command(":quake size bogus").is_some_and(|r| r.is_err()));
        for p in QuickPreset::ALL {
            let op = QuickOp::Size(p);
            assert_eq!(parse_colon_command(&op.colon_form()), Some(Ok(ColonCommand::QuickTerminal(op))));
        }
    }
}
