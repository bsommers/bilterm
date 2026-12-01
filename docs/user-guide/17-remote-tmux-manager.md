# Chapter 17: The Remote tmux Manager

[← Chapter 5: tmux integration](05-tmux-integration.md) | [Index](index.md)

`:ssh-tmux` links a Bilterm workspace to a tmux session on a remote host. The remote tmux
manager adds three things on top of that link:

1. **Several remotes at once.** Every `dest/session` is its own link with its own state,
   reconnect timer, command queue and panes. A drop on one remote never touches another.
2. **More terminals on a remote.** New tmux windows, split panes and new sessions on a linked
   remote appear in Bilterm as ordinary panes.
3. **One place to manage it all.** The Remote tmux manager window lists remotes, their
   sessions and their windows, and creates, attaches, detaches, kills and renames them.

## 17.1 Identity: how remotes and links are named

| Term | Meaning |
|---|---|
| remote | an ssh destination (`user@host`) or a profile name from `:remote add` |
| link | one ssh + `tmux -CC` transport to one session of a remote; badge `dest/session` |
| session / window | tmux's own; windows are addressed by id `@N` |

Pane titles carry the link badge (`TMUX-SSH:me@alpha/main %3 [#4]`), so two remotes, or two
sessions of one remote, are never confused. `:ssh-tmux me@alpha main` twice is refused
(`already active`); `me@alpha one` and `me@alpha two` are two links. When a command does not name
a remote (`-r`), it uses the remote of the focused pane, or the only linked remote.

## 17.2 Commands (`:tmux`)

| Command | Effect |
|---|---|
| `:tmux` / `:tmux manager [open\|close\|toggle]` | the manager window |
| `:tmux list [-r R]` | remotes, sessions, windows (status line and structured data) |
| `:tmux refresh [-r R]` | re-read sessions and windows |
| `:tmux new-window [-r R] [-s S] [-n NAME]` | new tmux window; the new pane takes the focus |
| `:tmux split [h\|v]` | split the focused remote pane (`h` side by side) |
| `:tmux new-session [-r R] [--detach] NAME` | create a session and attach a link to it (or only create) |
| `:tmux attach REMOTE [SESSION]` | link another remote or session (same as `:ssh-tmux`) |
| `:tmux detach [-r R] [-s S]` | stop that link; the remote session keeps running |
| `:tmux kill-session -s S [-r R]` | kill a remote session |
| `:tmux kill-window -w @N [-r R] [-s S]` | kill a remote window |
| `:tmux rename-session -s S NEW [-r R]` | rename a session (an attached link follows the new name) |
| `:tmux rename-window -w @N NEW [-r R]` | rename a window |
| `:tmux select-window -w @N [-r R]` | select a window and focus its pane |

`-r` takes a destination, a profile name or `dest/session`; `-s` a session name. Session names
are `A-Z a-z 0-9 - _` (max 64); window names may also use space and `. + = , /`. Anything else is
refused before a command is sent, so a name can never smuggle a second tmux command.

Commands that change the remote need a **connected** link. A link that is reconnecting or
detached reports `link to ... is reconnecting, not connected`.

## 17.3 The manager window

Open it with `Ctrl+Alt+Q`, `:tmux`, or menu **Tmux > Remote tmux manager** (text and GUI).

```
 Remote tmux manager
 > me@alpha (1 link)                  [connected]
     main (2 win, 1 att)              [connected] *
       0:sh @1 (1 pane) *
       1:vim @4 (2 panes)
     scratch (1 win, 0 att)
   me@beta (1 link)                   [reconnecting]
     ops (1 win, 1 att)               [reconnecting] *
 Enter attach/focus  n window  s session  d detach  x kill  r rename  R refresh  Esc close
```

| Key | Action |
|---|---|
| `Up` `Down` `PageUp` `PageDown` `Home` `End` (or `k` `j`) | move |
| `Enter` | remote: focus its pane; session: focus its link or attach it; window: select it and focus its pane |
| `n` | new window on the selected remote / session |
| `s` | prompt `:tmux new-session -r <remote> ` |
| `d` | detach the selected link |
| `x`, `x` | kill the selected session or window (press twice to confirm) |
| `r` | prompt the matching `rename` command |
| `R` / `F5` | refresh |
| `Esc` / `q` / `Ctrl+Alt+Q` | close |

The mouse selects a row on click, activates it on double click and scrolls with the wheel. The
window looks the same in the terminal UI and in `--gui`.

Sessions and windows are only requested from a remote once something asks (the manager, a
`:tmux` command or the API); a plain `:ssh-tmux` link sends no extra commands.

## 17.4 Keys

| Chord | Action |
|---|---|
| `Ctrl+Alt+Q` | toggle the manager (also while a raw-passthrough app owns the pane) |
| `Ctrl+Alt+C` | new tmux window on the focused remote |

The `Ctrl+X` leader keyspace is full, so these are global chords. Everything else is a menu entry
or a `:tmux` command.

## 17.5 CLI, RPC and MCP

```
bilterm tmux list [--remote R]
bilterm tmux new-window --remote me@alpha --name logs
bilterm tmux new-session work --remote me@alpha --detach
bilterm tmux attach me@beta ops
bilterm tmux kill-window --remote me@alpha @4
bilterm tmux rename-window --remote me@alpha @4 build log
bilterm ctl tmux.list '{"remote":"me@alpha"}'
bilterm ctl tmux.op '{"op":"new_window","remote":"me@alpha","name":"logs"}'
```

RPC `tmux.list {remote?}` returns `data.remotes[]` (`remote`, `links[]`, `sessions[]` with
`windows_list[]`); the first call on a link also asks the remote, so call it again (or
`tmux.op refresh`) for fresh data. `tmux.op {op, remote?, session?, window?, name?, detach?,
horizontal?}` takes `op` = `refresh`, `new_window`, `split`, `new_session`, `attach`, `detach`,
`kill_session`, `kill_window`, `rename_session`, `rename_window`, `select_window`,
`manager_open|close|toggle`. MCP tool `bilterm_tmux` takes the same verbs as `action`. Every
call is the same `Action::RemoteTmux` as the colon command and returns the colon form it ran.

## 17.6 Limits and notes

- Each link is its own ssh connection (`ControlMaster` is not shared between links).
- At most 64 sessions and 256 windows per remote are kept; names from the remote are sanitised.
- A new window made from Bilterm shows up as a pane only in the session the link is attached to;
  windows of other sessions are listed and can be attached with `Enter`.
- Killing the session a link is attached to ends that link (`Remote tmux session ... ended`).
- Renaming the attached session updates the link, so a later reconnect attaches to the new name.
- The manager lists only remotes linked in this workspace; it does not discover ssh hosts.
