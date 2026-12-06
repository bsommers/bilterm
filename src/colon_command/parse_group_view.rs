//! Parser for `:groupview <verb>` and `:groups <verb>` (milestone AV, AV0).

use super::ColonCommand;
use crate::wm::group_view::NodeRef;
use crate::wm::group_view::op::{GroupViewMode, GroupViewOp as Op};

pub const GROUP_VIEW_USAGE: &str = "Usage: :groupview [open|close|toggle|dismiss|blur|focus|pin [toggle]|unpin|dock [toggle]|float|mode tree|select <node>|step <+n|-n>|page <+n|-n>|first|last|scroll <+n|-n>|expand [<node>]|collapse [<node>]|fold [<node>]|expand-all|collapse-all|activate|show [depth]|move <dx> <dy>|resize <dw> <dh>|rect <x> <y> <w> <h>|size auto]  (node = session:<name> | pane:<session>#<id> | #<id> | <session>)";

fn usage<T>() -> Result<T, String> {
    Err(GROUP_VIEW_USAGE.to_string())
}

fn flag(args: &[&str]) -> Result<Option<bool>, String> {
    match args {
        [] | ["on" | "true" | "1"] => Ok(Some(true)),
        ["off" | "false" | "0"] => Ok(Some(false)),
        ["toggle"] => Ok(None),
        _ => usage(),
    }
}

fn num<T: std::str::FromStr>(s: &str) -> Result<T, String> {
    s.trim_start_matches('+').parse::<T>().map_err(|_| GROUP_VIEW_USAGE.to_string())
}

fn node(rest: &[&str]) -> Result<NodeRef, String> {
    NodeRef::parse(&rest.join(" ")).ok_or_else(|| GROUP_VIEW_USAGE.to_string())
}

fn opt_node(rest: &[&str]) -> Result<Option<NodeRef>, String> {
    if rest.is_empty() { Ok(None) } else { node(rest).map(Some) }
}

/// Parses the arguments after `:groupview` / `:groups`.
pub(super) fn parse(args: &[&str]) -> Result<ColonCommand, String> {
    let op = match args {
        [] | ["toggle"] => Op::Toggle,
        ["open"] => Op::Open,
        ["close" | "hide"] => Op::Close,
        ["dismiss"] => Op::Dismiss,
        ["blur"] => Op::Blur,
        ["focus"] => Op::Focus,
        ["pin", rest @ ..] => Op::Pin(flag(rest)?),
        ["unpin"] => Op::Pin(Some(false)),
        ["dock", rest @ ..] => Op::Dock(flag(rest)?),
        ["float" | "undock"] => Op::Dock(Some(false)),
        ["mode", "tree"] => Op::Mode(GroupViewMode::Tree),
        ["select", rest @ ..] if !rest.is_empty() => Op::Select(node(rest)?),
        ["step", n] => Op::Step(num(n)?),
        ["page", n] => Op::Page(num(n)?),
        ["first"] => Op::First,
        ["last"] => Op::Last,
        ["scroll", n] => Op::Scroll(num(n)?),
        ["expand", rest @ ..] => Op::Expand(opt_node(rest)?),
        ["collapse", rest @ ..] => Op::Collapse(opt_node(rest)?),
        ["fold", rest @ ..] => Op::Fold(opt_node(rest)?),
        ["expand-all"] => Op::ExpandAll,
        ["collapse-all"] => Op::CollapseAll,
        ["activate" | "enter"] => Op::Activate,
        ["show"] => Op::Show(None),
        ["show", d] => Op::Show(Some(num(d)?)),
        ["move", dx, dy] => Op::Move { dx: num(dx)?, dy: num(dy)? },
        ["resize", dw, dh] => Op::Resize { dw: num(dw)?, dh: num(dh)? },
        ["rect", x, y, w, h] => Op::SetRect { x: num(x)?, y: num(y)?, w: num(w)?, h: num(h)? },
        ["size", "auto"] => Op::SizeAuto,
        _ => return usage(),
    };
    Ok(ColonCommand::GroupView(op))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    fn all_ops() -> Vec<Op> {
        let n = || NodeRef::Session("work 2".into());
        let p = || NodeRef::Pane("default".into(), 4);
        vec![
            Op::Toggle, Op::Open, Op::Close, Op::Blur, Op::Dismiss, Op::Focus,
            Op::Pin(Some(true)), Op::Pin(Some(false)), Op::Pin(None),
            Op::Dock(Some(true)), Op::Dock(Some(false)), Op::Dock(None),
            Op::Mode(GroupViewMode::Tree),
            Op::Select(n()), Op::Select(p()), Op::Select(NodeRef::Pane(String::new(), 9)),
            Op::Step(-1), Op::Step(3), Op::Page(1), Op::Page(-1), Op::First, Op::Last, Op::Scroll(-3), Op::Scroll(3),
            Op::Expand(None), Op::Expand(Some(n())), Op::Collapse(None), Op::Collapse(Some(p())),
            Op::Fold(None), Op::Fold(Some(n())), Op::ExpandAll, Op::CollapseAll, Op::Activate,
            Op::Show(None), Op::Show(Some(0)), Op::Show(Some(1)),
            Op::Move { dx: -2, dy: 1 }, Op::Resize { dw: 4, dh: -1 }, Op::SetRect { x: 1, y: 2, w: 60, h: 20 }, Op::SizeAuto,
        ]
    }

    #[test]
    fn colon_form_round_trips_for_every_variant() {
        for op in all_ops() {
            let form = op.colon_form();
            let parsed = parse_colon_command(&form).unwrap_or_else(|| panic!("no parse: {form}"));
            assert_eq!(parsed, Ok(ColonCommand::GroupView(op.clone())), "{form}");
        }
    }

    #[test]
    fn alias_and_bad_forms() {
        assert_eq!(parse_colon_command(":groupview").unwrap(), Ok(ColonCommand::GroupView(Op::Toggle)));
        assert_eq!(parse_colon_command(":groups").unwrap(), Ok(ColonCommand::GroupView(Op::Toggle)));
        for bad in [":groupview bogus", ":groupview mode graph", ":groupview step x", ":groupview select", ":groupview move 1", ":groupview select pane:x#zz"] {
            assert!(parse_colon_command(bad).unwrap().is_err(), "{bad}");
        }
    }
}
