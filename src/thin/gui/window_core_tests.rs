use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, KeyEventKind, KeyEventState};

use super::*;

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

#[test]
fn zoom_chords_are_the_in_process_ones_and_nothing_else() {
    for c in ['+', '='] {
        assert_eq!(zoom_key(&ctrl(c)), Some(ZoomStep::In), "{c}");
    }
    for c in ['-', '_', '\x1f'] {
        assert_eq!(zoom_key(&ctrl(c)), Some(ZoomStep::Out), "{c:?}");
    }
    for c in ['0', ')'] {
        assert_eq!(zoom_key(&ctrl(c)), Some(ZoomStep::Reset), "{c}");
    }
    assert_eq!(zoom_key(&KeyEvent::new(KeyCode::Char('='), KeyModifiers::NONE)), None, "plain = is typed");
    assert_eq!(zoom_key(&ctrl('a')), None);
    assert_eq!(zoom_key(&KeyEvent::new(KeyCode::Char('='), KeyModifiers::CONTROL | KeyModifiers::ALT)), None);
    assert_eq!(zoom_key(&KeyEvent::new(KeyCode::Char('='), KeyModifiers::CONTROL | KeyModifiers::SUPER)), None);
    let release = KeyEvent { code: KeyCode::Char('='), modifiers: KeyModifiers::CONTROL, kind: KeyEventKind::Release, state: KeyEventState::NONE };
    assert_eq!(zoom_key(&release), None);
}

#[test]
fn ctrl_wheel_zooms_plain_wheel_scrolls() {
    assert_eq!(zoom_wheel(KeyModifiers::CONTROL, true), Some(ZoomStep::In));
    assert_eq!(zoom_wheel(KeyModifiers::CONTROL, false), Some(ZoomStep::Out));
    assert_eq!(zoom_wheel(KeyModifiers::NONE, true), None);
    assert_eq!(zoom_wheel(KeyModifiers::CONTROL | KeyModifiers::ALT, true), None);
}

#[test]
fn zoom_steps_ten_percent_within_bounds_and_reports_change() {
    let mut z = ClientZoom::default();
    assert!(z.apply(ZoomStep::In));
    assert_eq!(z.pct, 110);
    assert!(z.apply(ZoomStep::Reset));
    assert_eq!(z.pct, 100);
    assert!(!z.apply(ZoomStep::Reset), "reset at 100 is no change");
    for _ in 0..40 {
        z.apply(ZoomStep::Out);
    }
    assert_eq!(z.pct, ClientZoom::MIN);
    assert!(!z.apply(ZoomStep::Out), "clamped at the floor");
    for _ in 0..40 {
        z.apply(ZoomStep::In);
    }
    assert_eq!(z.pct, ClientZoom::MAX);
    assert_eq!(ClientZoom::from_pct(20).pct, ClientZoom::MIN);
    assert_eq!(ClientZoom::from_pct(999).pct, ClientZoom::MAX);
}

#[test]
fn zoomed_point_size_rounds_and_stays_in_config_range() {
    let z = |pct| ClientZoom::from_pct(pct);
    assert_eq!(z(100).size_pt(14), 14);
    assert_eq!(z(110).size_pt(14), 15); // 15.4
    assert_eq!(z(150).size_pt(14), 21);
    assert_eq!(z(50).size_pt(6), 6, "never below 6 pt");
    assert_eq!(z(300).size_pt(72), 72, "never above 72 pt");
    assert_eq!(z(100).size_pt(0), 6, "a bad base is clamped first");
}

#[test]
fn font_pixels_follow_dpi() {
    assert_eq!(font_px_height(14, 96), 19, "the in-process X11 canvas size at 96 dpi");
    assert_eq!(font_px_height(14, 192), 37, "2x");
    assert_eq!(font_px_height(14, 144), 28, "1.5x");
    assert_eq!(font_px_height(6, 72), 11, "floor");
    assert_eq!(font_px_height(72, 384), 192, "ceiling");
    assert_eq!(font_px_height(14, 10_000), font_px_height(14, 384), "dpi is clamped");
}

#[test]
fn xft_dpi_resource_parses_or_is_ignored() {
    assert_eq!(parse_xft_dpi("96"), Some(96));
    assert_eq!(parse_xft_dpi(" 144.0 "), Some(144));
    assert_eq!(parse_xft_dpi("120.6"), Some(121));
    assert_eq!(parse_xft_dpi("1000"), Some(384));
    assert_eq!(parse_xft_dpi("10"), Some(72));
    for bad in ["", "abc", "0", "-96", "NaN", "inf"] {
        assert_eq!(parse_xft_dpi(bad), None, "{bad:?}");
    }
}

#[test]
fn grid_fits_the_window_within_attach_bounds() {
    assert_eq!(grid_for(800, 480, 8, 16), (100, 30));
    assert_eq!(grid_for(10, 10, 8, 16), (20, 6), "minimum grid");
    assert_eq!(grid_for(100_000, 100_000, 8, 16), (500, 200), "maximum grid");
    assert_eq!(grid_for(800, 480, 0, 0), (500, 200), "zero cell size never divides by zero");
}

#[test]
fn grid_text_is_one_trimmed_line_per_row_and_skips_wide_tails() {
    let mut g = GridSnapshot::empty(2, 6);
    for (x, c) in "ab".chars().enumerate() {
        g.grid_rows[0].cells[x].grapheme = c.to_string();
    }
    g.grid_rows[1].cells[0].grapheme = "\u{4e2d}".into();
    g.grid_rows[1].cells[0].width = 2;
    g.grid_rows[1].cells[1].width = 0;
    g.grid_rows[1].cells[2].grapheme = "x".into();
    assert_eq!(grid_text(&g), "ab\n\u{4e2d}x\n");
}

#[test]
fn wake_pipe_wakes_a_poll_and_drains() {
    let (w, rx) = wake_pair().unwrap();
    let (other, _keep) = UnixStream::pair().unwrap();
    let t = Instant::now();
    assert_eq!(wait_readable(other.as_raw_fd(), rx.as_raw_fd(), 50), Ready::default(), "nothing ready: times out");
    assert!(t.elapsed() >= Duration::from_millis(40));
    for _ in 0..100_000 {
        w.wake(); // never blocks, even when the pipe is full
    }
    assert_eq!(wait_readable(other.as_raw_fd(), rx.as_raw_fd(), 1000), Ready { display: false, wake: true });
    assert!(!rx.drain(), "peer alive");
    assert_eq!(wait_readable(other.as_raw_fd(), rx.as_raw_fd(), 0), Ready::default(), "drained");
    drop(w);
    assert!(wait_readable(other.as_raw_fd(), rx.as_raw_fd(), 1000).wake, "peer gone wakes too");
    assert!(rx.drain(), "peer gone");
}

#[test]
fn wake_from_another_thread_ends_a_blocking_wait() {
    let (w, rx) = wake_pair().unwrap();
    let (other, _keep) = UnixStream::pair().unwrap();
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        w.wake();
    });
    assert!(wait_readable(other.as_raw_fd(), rx.as_raw_fd(), -1).wake);
    h.join().unwrap();
}

#[test]
fn display_fd_readiness_is_reported() {
    let (w, rx) = wake_pair().unwrap();
    let (mut a, b) = UnixStream::pair().unwrap();
    a.write_all(b"x").unwrap();
    assert_eq!(wait_readable(b.as_raw_fd(), rx.as_raw_fd(), 1000), Ready { display: true, wake: false });
    drop(w);
}

#[test]
fn text_dump_writes_private_file_only_on_change() {
    let dir = std::env::temp_dir().join(format!("bt-dump-{}", crate::secure_fs::unique_suffix()));
    crate::secure_fs::create_private_dir_all(&dir).unwrap();
    let path = dir.join("dump.txt");
    let mut d = TextDump { path: Some(path.clone()), last: String::new() };
    assert!(d.enabled());
    let mut g = GridSnapshot::empty(1, 4);
    g.grid_rows[0].cells[0].grapheme = "Q".into();
    d.record(&g, "zoom=100\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Q\nzoom=100\n");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    std::fs::remove_file(&path).unwrap();
    d.record(&g, "zoom=100\n");
    assert!(!path.exists(), "unchanged text is not rewritten");
    assert!(!TextDump::default().enabled());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_host_font_notice_sets_family_base_size_and_zoom() {
    use crate::attach::gui_layer::FontNotice;
    let mut prefs = crate::ui::gui_font::prefs::GuiFontPrefs::from_config(&crate::config::BiltermConfig::default());
    prefs.family.clear();
    let (mut base, mut zoom) = (12, ClientZoom::default());
    let f = FontNotice { family: " IBM Plex Mono ".into(), size_pt: 14, scale_pct: 120 };
    assert!(apply_font_notice(&mut prefs, &mut base, &mut zoom, &f));
    assert_eq!((prefs.family.as_str(), base, zoom.pct), ("IBM Plex Mono", 14, 120));
    assert!(!apply_font_notice(&mut prefs, &mut base, &mut zoom, &f), "same notice: nothing to re-measure");
    // Out-of-range values are clamped to the window's own bounds.
    assert!(apply_font_notice(&mut prefs, &mut base, &mut zoom, &FontNotice { family: String::new(), size_pt: 500, scale_pct: 900 }));
    assert_eq!((prefs.family.as_str(), base, zoom.pct), ("", 72, ClientZoom::MAX));
}
