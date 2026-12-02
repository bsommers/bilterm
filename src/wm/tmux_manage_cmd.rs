//! `:tmux ...` operations of the remote tmux manager (UNI-R01).
//!
//! One enum lowered to [`crate::action::Action::RemoteTmux`]; keys, menus, the manager window,
//! the colon grammar, `tmux.op` (RPC), MCP `bilterm_tmux` and `bilterm ctl` all reach
//! `WindowManager::apply` through it. See `docs/plans/remote-tmux-manager.md`.

/// Which remote link (and optionally session) an operation addresses. `None` remote means the
/// remote of the focused pane (or the only one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteRef {
    pub remote: Option<String>,
    pub session: Option<String>,
}

impl RemoteRef {
    pub fn new(remote: Option<&str>, session: Option<&str>) -> Self {
        Self { remote: remote.map(str::to_string), session: session.map(str::to_string) }
    }

    /// ` -r <remote> -s <session>` flags (empty parts omitted), used by the colon forms.
    pub fn flags(&self) -> String {
        let mut s = String::new();
        if let Some(r) = &self.remote {
            s.push_str(&format!(" -r {r}"));
        }
        if let Some(x) = &self.session {
            s.push_str(&format!(" -s {x}"));
        }
        s
    }
}

/// One remote tmux manager operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteTmuxOp {
    // ---- manager window (state lives in `Modal::TmuxManager`) ----
    /// `:tmux manager open`
    Open,
    /// `:tmux manager close`
    Close,
    /// `:tmux manager toggle` (leader `t`, menu, chord)
    Toggle,
    /// `:tmux manager up|down|first|last|page-up|page-down` (arrows); `i16::MIN` / `MAX` = ends.
    Move(i16),
    /// `:tmux manager select <row>` (click), 0-based.
    Select(usize),
    /// `:tmux manager activate` (Enter, double click): focus/attach the selected row.
    Activate,
    /// `:tmux manager new-window` (`n`): new window in the selected remote/session.
    NewWindowSel,
    /// `:tmux manager new-session` (`s`): prefill `:tmux new-session -r <remote> `.
    NewSessionSel,
    /// `:tmux manager detach` (`d`): stop the link of the selected row (session stays remote).
    DetachSel,
    /// `:tmux manager kill` (`x`, twice to confirm): kill the selected session/window.
    KillSel,
    /// `:tmux manager rename` (`r`): prefill the rename command for the selected row.
    RenameSel,
    /// `:tmux manager refresh` (`R`).
    RefreshSel,

    // ---- direct operations ----
    /// `:tmux list [-r remote]` - inventory as data + status line.
    List { remote: Option<String> },
    /// `:tmux refresh [-r remote]` - re-read sessions and windows (all remotes without `-r`).
    Refresh { remote: Option<String> },
    /// `:tmux new-window [-r R] [-s S] [-n NAME]`
    NewWindow { at: RemoteRef, name: Option<String> },
    /// `:tmux split [h|v]` - split the focused remote pane (`h` = side by side).
    Split { horizontal: bool },
    /// `:tmux new-session [-r R] [--detach] NAME` - create and attach (or only create).
    NewSession { remote: Option<String>, name: String, detach: bool },
    /// `:tmux attach <remote> [session]` - link to a remote session (same as `:ssh-tmux`).
    Attach { remote: String, session: Option<String> },
    /// `:tmux detach [-r R] [-s S]` - stop the link, leave the remote session running.
    Detach { at: RemoteRef },
    /// `:tmux kill-session [-r R] -s S`
    KillSession { at: RemoteRef },
    /// `:tmux kill-window [-r R] [-s S] -w @N`
    KillWindow { at: RemoteRef, window: usize },
    /// `:tmux rename-session [-r R] -s S NEW`
    RenameSession { at: RemoteRef, new: String },
    /// `:tmux rename-window [-r R] [-s S] -w @N NEW`
    RenameWindow { at: RemoteRef, window: usize, new: String },
    /// `:tmux select-window [-r R] [-s S] -w @N`
    SelectWindow { at: RemoteRef, window: usize },
}

impl RemoteTmuxOp {
    /// `true` for operations of the manager window itself (no remote command is sent directly).
    pub fn is_manager(&self) -> bool {
        matches!(
            self,
            Self::Open
                | Self::Close
                | Self::Toggle
                | Self::Move(_)
                | Self::Select(_)
                | Self::Activate
                | Self::NewWindowSel
                | Self::NewSessionSel
                | Self::DetachSel
                | Self::KillSel
                | Self::RenameSel
                | Self::RefreshSel
        )
    }

    /// Canonical colon form (round-trips through `parse_colon_command`).
    pub fn colon_form(&self) -> String {
        let m = ":tmux manager";
        match self {
            Self::Open => format!("{m} open"),
            Self::Close => format!("{m} close"),
            Self::Toggle => format!("{m} toggle"),
            Self::Move(n) if *n == i16::MIN => format!("{m} first"),
            Self::Move(n) if *n == i16::MAX => format!("{m} last"),
            Self::Move(n) if *n <= -2 => format!("{m} page-up"),
            Self::Move(n) if *n >= 2 => format!("{m} page-down"),
            Self::Move(n) if *n < 0 => format!("{m} up"),
            Self::Move(_) => format!("{m} down"),
            Self::Select(n) => format!("{m} select {n}"),
            Self::Activate => format!("{m} activate"),
            Self::NewWindowSel => format!("{m} new-window"),
            Self::NewSessionSel => format!("{m} new-session"),
            Self::DetachSel => format!("{m} detach"),
            Self::KillSel => format!("{m} kill"),
            Self::RenameSel => format!("{m} rename"),
            Self::RefreshSel => format!("{m} refresh"),
            Self::List { remote } => format!(":tmux list{}", RemoteRef::new(remote.as_deref(), None).flags()),
            Self::Refresh { remote } => {
                format!(":tmux refresh{}", RemoteRef::new(remote.as_deref(), None).flags())
            }
            Self::NewWindow { at, name } => {
                let n = name.as_ref().map(|n| format!(" -n {n}")).unwrap_or_default();
                format!(":tmux new-window{}{n}", at.flags())
            }
            Self::Split { horizontal } => format!(":tmux split {}", if *horizontal { "h" } else { "v" }),
            Self::NewSession { remote, name, detach } => format!(
                ":tmux new-session{}{} {name}",
                RemoteRef::new(remote.as_deref(), None).flags(),
                if *detach { " --detach" } else { "" }
            ),
            Self::Attach { remote, session } => match session {
                Some(s) => format!(":tmux attach {remote} {s}"),
                None => format!(":tmux attach {remote}"),
            },
            Self::Detach { at } => format!(":tmux detach{}", at.flags()),
            Self::KillSession { at } => format!(":tmux kill-session{}", at.flags()),
            Self::KillWindow { at, window } => format!(":tmux kill-window{} -w @{window}", at.flags()),
            Self::RenameSession { at, new } => format!(":tmux rename-session{} {new}", at.flags()),
            Self::RenameWindow { at, window, new } => {
                format!(":tmux rename-window{} -w @{window} {new}", at.flags())
            }
            Self::SelectWindow { at, window } => format!(":tmux select-window{} -w @{window}", at.flags()),
        }
    }
}
