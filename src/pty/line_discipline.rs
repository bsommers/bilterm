/// Semantic shell integration markers (`OSC 133;A/B/C/D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Osc133Phase {
    /// `OSC 133;A` — Shell prompt start.
    PromptStart,
    /// `OSC 133;B` — Command input start (shell waiting at prompt).
    CommandStart,
    /// `OSC 133;C` — Command execution started (foreground command running).
    CommandExecuted,
    /// `OSC 133;D[;exit_code]` — Command finished with optional exit status.
    CommandFinished(Option<i32>),
}

/// Routing target for keyboard events inside a `CompositePane`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputRoutingMode {
    /// Keyboard events edit the pane's `FloatingCommandPrompt` buffer and submit lines on Enter.
    CommandPrompt,
    /// Keyboard events are encoded as raw VT100/xterm bytes and written directly to the PTY master
    /// without echoing into the floating command prompt (used during `DECSET 47/1047/1049` alt-screen,
    /// `!ECHO` password prompts like `sudo`/`ssh`, foreground sub-REPLs, or manual raw override).
    RawPtyPassthrough,
}

/// Three-signal line-discipline telemetry for a `CompositePane` (`PTY-03`):
/// 1. `OSC 133` semantic shell prompt phase (`CommandExecuted` vs `PromptStart`/`CommandStart`)
/// 2. Foreground process group ID (`tcgetpgrp`) vs top-level shell process group ID
/// 3. Termios `ECHO` and `ICANON` flags (`!ECHO` indicates password prompt; `!ICANON` indicates raw/cbreak REPL)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineDisciplineState {
    pub echo_enabled: bool,
    pub canonical_mode: bool,
    pub foreground_pgid: Option<i32>,
    pub shell_pgid: Option<i32>,
    pub osc133_executing: bool,
}

impl Default for LineDisciplineState {
    fn default() -> Self {
        Self {
            echo_enabled: true,
            canonical_mode: true,
            foreground_pgid: None,
            shell_pgid: None,
            osc133_executing: false,
        }
    }
}

impl LineDisciplineState {
    /// Returns `true` when password prompt protection (`!ECHO`, either in canonical `getpass`/`read -s`
    /// mode or non-canonical `sudo`/`sudo-rs`/`ssh` foreground/executing command mode) is active.
    pub fn is_password_prompt(&self) -> bool {
        !self.echo_enabled
            && (self.canonical_mode || self.has_foreground_subcommand() || self.osc133_executing)
    }

    /// Returns `true` when a foreground child process group different from the shell owns the TTY.
    pub fn has_foreground_subcommand(&self) -> bool {
        match (self.foreground_pgid, self.shell_pgid) {
            (Some(fg), Some(sh)) if fg > 0 && sh > 0 => fg != sh,
            _ => false,
        }
    }

    /// Settles the `executing` flag of a shell WITHOUT `OSC 133` integration (`sh`, which on Arch and
    /// Fedora is Bash, or any shell bilterm does not instrument). Such a shell never reports that a
    /// submitted command finished, so the synthetic `CommandExecuted` recorded at submission sticks.
    /// While that shell itself owns the TTY in non-canonical no-echo mode it is its own line editor
    /// (Readline) back at a prompt, not a password read: `read -s` is canonical and `sudo` / `ssh`
    /// are foreground children. Without this the pane latched `!ECHO LOCK` (Raw PTY) after the
    /// first command and colon commands went to the shell.
    pub fn settle_unreported_command(&mut self) {
        let shell_owns_tty = self.foreground_pgid.is_some() && self.foreground_pgid == self.shell_pgid;
        if self.osc133_executing && shell_owns_tty && !self.canonical_mode {
            self.osc133_executing = false;
            self.echo_enabled = true;
        }
    }

    /// Evaluates the 3-signal heuristic (`PTY-03`):
    /// - Signal 1: `is_password_prompt()` (`sudo`/`ssh`/`read -s` password prompt) -> always `RawPtyPassthrough`
    /// - Signal 2: `foreground_pgid != shell_pgid && !canonical_mode` (interactive raw/cbreak sub-REPL like `python`, `node`, `less`) -> `RawPtyPassthrough`
    /// - Signal 3: `shell_pgid.is_none() && osc133_executing && !canonical_mode` (headless/synthetic raw command under OSC 133) -> `RawPtyPassthrough`
    ///
    /// Crucially, when a foreground subcommand runs in normal cooked mode (`echo_enabled && canonical_mode`,
    /// such as `tail -f /dev/random`, `ping`, `watch`, `yes`, `cargo build`), `requires_raw_passthrough()`
    /// returns `false` so the `FloatingCommandPrompt` remains visible and floats smoothly over the
    /// scrolling `OutputCanvas`.
    pub fn requires_raw_passthrough(&self) -> bool {
        if self.is_password_prompt() {
            return true;
        }
        if !self.canonical_mode
            && (self.has_foreground_subcommand()
                || (self.shell_pgid.is_none() && self.osc133_executing))
        {
            return true;
        }
        false
    }
}

/// Inspects a live PTY file descriptor and combines OS termios/pgrp state with `OSC 133` phase.
#[cfg(unix)]
pub fn inspect_pty_fd(
    fd: std::os::fd::RawFd,
    shell_pid: Option<u32>,
    osc133_phase: Option<Osc133Phase>,
) -> LineDisciplineState {
    let osc133_executing = matches!(osc133_phase, Some(Osc133Phase::CommandExecuted));
    let shell_pgid = shell_pid.map(|pid| pid as i32);

    if fd < 0 {
        return LineDisciplineState {
            echo_enabled: true,
            canonical_mode: true,
            foreground_pgid: None,
            shell_pgid,
            osc133_executing,
        };
    }

    let mut termios_buf: libc::termios = unsafe { std::mem::zeroed() };
    let tc_ok = unsafe { libc::tcgetattr(fd, &mut termios_buf) } == 0;

    let (echo_enabled, canonical_mode) = if tc_ok {
        let echo = (termios_buf.c_lflag & libc::ECHO) != 0;
        let icanon = (termios_buf.c_lflag & libc::ICANON) != 0;
        (echo, icanon)
    } else {
        (true, true)
    };

    let fg_pgrp = unsafe { libc::tcgetpgrp(fd) };
    let foreground_pgid = if fg_pgrp > 0 { Some(fg_pgrp) } else { None };

    // If the foreground process group is the shell itself (e.g. bash readline or zsh ZLE) and
    // OSC 133 is not in CommandExecuted, treat shell line-editing raw/no-echo as normal prompt state
    // unless a foreground child process or explicit password prompt is active.
    let shell_owns_tty = match (foreground_pgid, shell_pgid) {
        (Some(fg), Some(sh)) => fg == sh,
        _ => false,
    };

    let effective_echo = if shell_owns_tty {
        if !osc133_executing {
            // Interactive shell line editors (Bash Readline, Zsh ZLE, Fish) disable ICANON and ECHO
            // while waiting at the prompt (!osc133_executing) or during .bashrc/.zshrc initialization.
            true
        } else {
            // A command is actively executing (osc133_executing == true): respect !ECHO
            // (whether canonical `read -s` or non-canonical `sudo` in a non-job-control subshell).
            echo_enabled
        }
    } else {
        // A foreground child process (`fg != sh`, such as `sudo`, `sudo-rs`, `ssh`, `su`, `passwd`, `gpg`)
        // owns the TTY (or `shell_pgid` is None). Respect the actual termios ECHO flag regardless of
        // whether the child password prompt uses canonical (`getpass`) or non-canonical (`sudo-rs`/`ssh`) mode.
        echo_enabled
    };

    LineDisciplineState {
        echo_enabled: effective_echo,
        canonical_mode,
        foreground_pgid,
        shell_pgid,
        osc133_executing,
    }
}

#[cfg(not(unix))]
pub fn inspect_pty_fd(
    _fd: i32,
    shell_pid: Option<u32>,
    osc133_phase: Option<Osc133Phase>,
) -> LineDisciplineState {
    LineDisciplineState {
        echo_enabled: true,
        canonical_mode: true,
        foreground_pgid: None,
        shell_pgid: shell_pid.map(|p| p as i32),
        osc133_executing: matches!(osc133_phase, Some(Osc133Phase::CommandExecuted)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreported_command_settles_only_for_the_shells_own_line_editor() {
        // Bash-as-`sh` at its Readline prompt after a submitted command: no OSC 133 ever clears the
        // synthetic executing flag, the shell owns the TTY, ECHO and ICANON are off.
        let mut readline = LineDisciplineState {
            echo_enabled: false,
            canonical_mode: false,
            foreground_pgid: Some(4100),
            shell_pgid: Some(4100),
            osc133_executing: true,
        };
        assert!(readline.is_password_prompt());
        readline.settle_unreported_command();
        assert!(!readline.is_password_prompt());
        assert!(!readline.requires_raw_passthrough());

        // `read -s` in the shell itself is canonical: still a password read.
        let mut read_s = LineDisciplineState { canonical_mode: true, ..readline };
        read_s.echo_enabled = false;
        read_s.osc133_executing = true;
        read_s.settle_unreported_command();
        assert!(read_s.is_password_prompt());

        // `sudo` as a foreground child, non-canonical: still a password read.
        let mut sudo = LineDisciplineState {
            echo_enabled: false,
            canonical_mode: false,
            foreground_pgid: Some(4200),
            shell_pgid: Some(4100),
            osc133_executing: true,
        };
        sudo.settle_unreported_command();
        assert!(sudo.is_password_prompt());
    }

    #[test]
    fn three_signal_detection_switches_to_raw_passthrough_on_no_echo_or_subcommand() {
        let normal = LineDisciplineState::default();
        assert!(!normal.requires_raw_passthrough());
        assert!(!normal.is_password_prompt());

        // Cooked-mode streaming command (e.g. `tail -f /dev/random`, `ping`) keeps floating prompt visible!
        let cooked_streaming = LineDisciplineState {
            echo_enabled: true,
            canonical_mode: true,
            foreground_pgid: Some(4200),
            shell_pgid: Some(4100),
            osc133_executing: true,
        };
        assert!(cooked_streaming.has_foreground_subcommand());
        assert!(!cooked_streaming.requires_raw_passthrough());

        // Signal 1: OSC 133;C command executing in non-canonical/cbreak mode
        let osc_running = LineDisciplineState {
            osc133_executing: true,
            canonical_mode: false,
            ..Default::default()
        };
        assert!(osc_running.requires_raw_passthrough());

        // Signal 2: Foreground process group differs from shell PGID in non-canonical mode (e.g. python REPL)
        let sub_repl = LineDisciplineState {
            foreground_pgid: Some(4200),
            shell_pgid: Some(4100),
            canonical_mode: false,
            ..Default::default()
        };
        assert!(sub_repl.has_foreground_subcommand());
        assert!(sub_repl.requires_raw_passthrough());

        // Signal 3: Termios !ECHO (e.g. sudo password prompt)
        let sudo_prompt = LineDisciplineState {
            echo_enabled: false,
            canonical_mode: true,
            ..Default::default()
        };
        assert!(sudo_prompt.is_password_prompt());
        assert!(sudo_prompt.requires_raw_passthrough());
    }

    #[cfg(unix)]
    #[test]
    fn inspect_pty_fd_detects_disabled_echo_on_unix_pty() {
        use portable_pty::{native_pty_system, PtySize};

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");

        let fd = pair.master.as_raw_fd().expect("master raw fd");
        let initial = inspect_pty_fd(fd, None, None);
        assert!(initial.echo_enabled);

        // Disable ECHO on the PTY descriptor as `sudo` or `ssh` does
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(fd, &mut t), 0);
            t.c_lflag &= !libc::ECHO;
            assert_eq!(libc::tcsetattr(fd, libc::TCSANOW, &t), 0);
        }

        let after_no_echo = inspect_pty_fd(fd, None, None);
        assert!(!after_no_echo.echo_enabled);
        assert!(after_no_echo.is_password_prompt());
        assert!(after_no_echo.requires_raw_passthrough());
    }
}
