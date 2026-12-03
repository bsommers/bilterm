use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::*;
use crate::action::Action;
use crate::colon_command::parse_colon_command;
use crate::ui::tab_bar::{TabHit, layout_tabs, tab_at};
use crate::wm::split_tree::SplitDirection;
use crate::wm::SavedWorkspaceSession;

fn wm_with(n: usize, rows: u16, cols: u16) -> WindowManager {
    let mut wm = WindowManager::new_headless(rows, cols);
    for _ in 1..n {
        wm.split_focused(SplitDirection::Vertical).unwrap();
    }
    wm
}

fn row_text(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect()
}

fn click(wm: &mut WindowManager, button: MouseButton, col: u16, row: u16, area: Rect) {
    let ev = MouseEvent { kind: MouseEventKind::Down(button), column: col, row, modifiers: KeyModifiers::NONE };
    crate::input::handle_wm_mouse_event(wm, ev, area).unwrap();
}

#[test]
fn layout_names_parse_and_cycle_through_all_three_modes() {
    for m in WorkspaceLayoutMode::ALL {
        assert_eq!(WorkspaceLayoutMode::parse(m.label()), Some(m));
    }
    assert_eq!(WorkspaceLayoutMode::parse("Tabs"), Some(WorkspaceLayoutMode::Tabbed));
    assert_eq!(WorkspaceLayoutMode::parse("spiral"), None);

    let mut wm = wm_with(2, 24, 80);
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tiled);
    let mut seen = Vec::new();
    for _ in 0..3 {
        wm.apply(Action::LayoutCycle).unwrap();
        seen.push(wm.layout_mode());
    }
    assert_eq!(seen, [WorkspaceLayoutMode::Stacked, WorkspaceLayoutMode::Tabbed, WorkspaceLayoutMode::Tiled]);
}

#[test]
fn colon_commands_reach_tabbed_and_tab_select() {
    for (line, want) in [
        (":layout tabbed", Action::LayoutMode(WorkspaceLayoutMode::Tabbed)),
        (":layout tabs", Action::LayoutMode(WorkspaceLayoutMode::Tabbed)),
        (":layout stacked", Action::LayoutMode(WorkspaceLayoutMode::Stacked)),
        (":tab 3", Action::TabSelect(3)),
        (":tab select 2", Action::TabSelect(2)),
    ] {
        assert_eq!(parse_colon_command(line).unwrap().unwrap(), want, "{line}");
    }
    assert!(parse_colon_command(":tab 0").unwrap().is_err());
    assert_eq!(Action::TabSelect(4).colon_form_or_summary(), ":tab 4");
}

#[test]
fn tabbed_shows_only_the_active_window_below_a_one_row_bar() {
    let mut wm = wm_with(3, 24, 80);
    let area = Rect::new(0, 0, 80, 24);
    assert_eq!(wm.compute_workspace_rects(area).len(), 3);

    wm.apply(Action::LayoutMode(WorkspaceLayoutMode::Tabbed)).unwrap();
    let rects = wm.compute_workspace_rects(area);
    assert_eq!(rects, vec![(wm.active_pane_id(), Rect::new(0, 1, 80, 23))]);
    assert_eq!(wm.tab_bar_rect(area), Some(Rect::new(0, 0, 80, 1)));

    // Zoom hides the bar; leaving tabbed restores the tiled arrangement.
    wm.apply(Action::ZoomToggle).unwrap();
    assert_eq!(wm.tab_bar_rect(area), None);
    wm.apply(Action::ZoomToggle).unwrap();
    wm.apply(Action::LayoutMode(WorkspaceLayoutMode::Tiled)).unwrap();
    assert_eq!(wm.tab_bar_rect(area), None);
    assert_eq!(wm.compute_workspace_rects(area).len(), 3);
}

#[test]
fn hidden_tabs_keep_the_content_size() {
    let mut wm = wm_with(3, 24, 80);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    wm.resize_all(Rect::new(0, 0, 80, 24)).unwrap();
    let sizes: Vec<_> = wm.tab_order().iter().map(|id| wm.pane(*id).unwrap().vt().size()).collect();
    assert!(sizes.windows(2).all(|w| w[0] == w[1]), "{sizes:?}");
    // Switching tabs does not resize anything.
    let before: Vec<u64> = wm.tab_order().iter().map(|id| wm.pane(*id).unwrap().resize_events()).collect();
    wm.apply(Action::DeckNext).unwrap();
    wm.resize_all(Rect::new(0, 0, 80, 24)).unwrap();
    let after: Vec<u64> = wm.tab_order().iter().map(|id| wm.pane(*id).unwrap().resize_events()).collect();
    assert_eq!(before, after);
}

#[test]
fn next_prev_select_and_arrows_walk_the_tab_order() {
    let mut wm = wm_with(3, 24, 80);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    let order = wm.tab_order();
    wm.apply(Action::TabSelect(1)).unwrap();
    assert_eq!(wm.active_pane_id(), order[0]);
    wm.apply(Action::DeckNext).unwrap();
    assert_eq!(wm.active_pane_id(), order[1]);
    wm.apply(Action::DeckNext).unwrap();
    wm.apply(Action::DeckNext).unwrap();
    assert_eq!(wm.active_pane_id(), order[0], "wraps");
    wm.apply(Action::DeckPrev).unwrap();
    assert_eq!(wm.active_pane_id(), order[2]);
    wm.apply(Action::PaneFocusDirection { dx: -1, dy: 0 }).unwrap();
    assert_eq!(wm.active_pane_id(), order[1]);
    wm.apply(Action::TabSelect(3)).unwrap();
    assert_eq!(wm.active_pane_id(), order[2]);
    // Out of range leaves focus alone.
    wm.apply(Action::TabSelect(9)).unwrap();
    assert_eq!(wm.active_pane_id(), order[2]);
}

#[test]
fn tab_bar_renders_numbered_titles_with_the_active_tab_highlighted() {
    let mut wm = wm_with(3, 12, 60);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    let order = wm.tab_order();
    for (i, id) in order.iter().enumerate() {
        wm.pane_mut(*id).unwrap().set_title(format!("job{}", i + 1));
    }
    wm.apply(Action::TabSelect(2)).unwrap();
    let area = Rect::new(0, 0, 60, 12);
    let mut buf = Buffer::empty(area);
    crate::ui::WorkspaceWidget::new(&wm).render(area, &mut buf);
    let bar = wm.tab_bar_rect(area).unwrap();
    let top = row_text(&buf, bar.y);
    assert!(top.contains("1:job1") && top.contains("2:job2") && top.contains("3:job3"), "{top:?}");
    let strip = layout_tabs(&wm, bar);
    let active: Vec<_> = strip.tabs.iter().filter(|t| t.active).collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].pane, order[1]);
    let inactive = strip.tabs.iter().find(|t| !t.active).unwrap();
    assert_ne!(buf[(active[0].x0, bar.y)].bg, buf[(inactive.x0, bar.y)].bg);
    // Only the active window's content is drawn: one frame, below the bar.
    assert!(row_text(&buf, bar.y + 1).contains("job2"), "{:?}", row_text(&buf, bar.y + 1));
}

#[test]
fn overflowing_tabs_scroll_to_keep_the_active_tab_visible() {
    let mut wm = wm_with(10, 30, 120);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    for id in wm.tab_order() {
        wm.pane_mut(id).unwrap().set_title("a-rather-long-window-title-here");
    }
    let bar = Rect::new(0, 0, 40, 1);
    for n in 1..=10 {
        wm.apply(Action::TabSelect(n)).unwrap();
        let strip = layout_tabs(&wm, bar);
        assert!(strip.tabs.iter().any(|t| t.active), "tab {n} visible");
        assert!(strip.tabs.iter().all(|t| t.x0 >= 1 && t.x1 <= 39), "inside the markers");
        assert_eq!(strip.prev.is_some(), n > 1, "left marker for tab {n}");
        assert_eq!(strip.next.is_some(), n < 10, "right marker for tab {n}");
    }
    // Clicking a marker steps one tab.
    assert_eq!(tab_at(&wm, bar, 0), Some(TabHit::Prev));
    // A label wider than the bar is cut with an ellipsis.
    let tiny = layout_tabs(&wm, Rect::new(0, 0, 12, 1));
    assert!(tiny.tabs.iter().all(|t| t.x1 <= 11 && t.label.ends_with('…')));
}

#[test]
fn mouse_click_selects_a_tab_and_middle_click_closes_it() {
    let mut wm = wm_with(3, 24, 80);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    let area = Rect::new(0, 0, 80, 24);
    let order = wm.tab_order();
    wm.apply(Action::TabSelect(1)).unwrap();
    let bar = wm.tab_bar_rect(area).unwrap();
    let third = layout_tabs(&wm, bar).tabs[2].clone();
    click(&mut wm, MouseButton::Left, third.x0 + 1, bar.y, area);
    assert_eq!(wm.active_pane_id(), order[2]);

    let first = layout_tabs(&wm, bar).tabs[0].clone();
    click(&mut wm, MouseButton::Middle, first.x0, bar.y, area);
    assert!(wm.pane(order[0]).is_none(), "middle click closed tab 1");
    assert_eq!(wm.tab_order(), vec![order[1], order[2]]);
    assert!(wm.is_tabbed());
}

#[test]
fn layout_mode_round_trips_through_session_files_and_tolerates_old_and_unknown_values() {
    let mut wm = wm_with(2, 24, 80);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    let text = toml::to_string(&wm.snapshot_session("tabs")).unwrap();
    assert!(text.contains("layout_mode = \"Tabbed\""), "{text}");
    let back: SavedWorkspaceSession = toml::from_str(&text).unwrap();
    assert_eq!(back.layout_mode, WorkspaceLayoutMode::Tabbed);

    let old = text.replace("layout_mode = \"Tabbed\"", "layout_mode = \"Stacked\"");
    assert_eq!(toml::from_str::<SavedWorkspaceSession>(&old).unwrap().layout_mode, WorkspaceLayoutMode::Stacked);
    let unknown = text.replace("layout_mode = \"Tabbed\"", "layout_mode = \"Spiral\"");
    assert_eq!(toml::from_str::<SavedWorkspaceSession>(&unknown).unwrap().layout_mode, WorkspaceLayoutMode::Tiled);
}

#[test]
fn default_layout_mode_config_applies_at_startup() {
    let mut wm = wm_with(2, 24, 80);
    let mut cfg = wm.config().clone();
    cfg.default_layout_mode = "tabbed".into();
    wm.apply_config(cfg);
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tiled, "apply_config alone never changes the layout");
    wm.apply_default_layout_mode();
    assert!(wm.is_tabbed());
    let mut cfg = wm.config().clone();
    cfg.default_layout_mode = "nonsense".into();
    wm.apply_config(cfg);
    wm.apply_default_layout_mode();
    assert!(wm.is_tabbed(), "unknown names are ignored");
}

#[test]
fn host_composed_frame_for_thin_clients_carries_the_tab_bar() {
    let mut wm = wm_with(2, 20, 60);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    let frame = wm.compose_frame(60, 20).unwrap();
    let mut area_buf = Buffer::empty(Rect::new(0, 0, 60, 20));
    crate::ui::WorkspaceWidget::new(&wm).render(area_buf.area, &mut area_buf);
    let bar = wm.tab_bar_rect(Rect::new(0, 0, 60, 20)).unwrap();
    let row: String = (0..60).map(|x| frame.cells[usize::from(bar.y) * 60 + x].symbol().to_string()).collect();
    assert!(row.contains("1:") && row.contains("2:"), "{row:?}");
    assert_eq!(row, row_text(&area_buf, bar.y));
}

fn alt_digit(wm: &mut WindowManager, d: char) {
    use crossterm::event::{KeyCode, KeyEvent};
    crate::input::handle_wm_key_event(wm, KeyEvent::new(KeyCode::Char(d), KeyModifiers::ALT)).unwrap();
}

#[test]
fn alt_digit_selects_tab_position_in_tabbed_and_window_id_elsewhere() {
    let mut wm = wm_with(3, 24, 80);
    // Window order 3, 1, 2: tab positions differ from window ids.
    wm.reorder_window(Some(3), "top").unwrap();
    assert_eq!(wm.tab_order(), vec![3, 1, 2]);

    alt_digit(&mut wm, '1');
    assert_eq!(wm.active_pane_id(), 1, "tiled: Alt+1 focuses window #1");

    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    alt_digit(&mut wm, '1');
    assert_eq!(wm.active_pane_id(), 3, "tabbed: Alt+1 selects the first tab");
    alt_digit(&mut wm, '3');
    assert_eq!(wm.active_pane_id(), 2);

    wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
    alt_digit(&mut wm, '3');
    assert_eq!(wm.active_pane_id(), 3, "stacked: Alt+3 focuses window #3");
}

#[test]
fn navigator_pills_hide_while_tabbed_and_return_after() {
    use crate::ui::shell::TopBarKind;
    let mut wm = wm_with(3, 24, 80);
    wm.config_mut().appearance.profile = Some(crate::ui::design::AppearanceProfile::Obsidian);
    let area = Rect::new(0, 0, 80, 24);
    assert_eq!(wm.shell_layout(area).top_bar_kind, Some(TopBarKind::Pills));

    wm.apply(Action::LayoutMode(WorkspaceLayoutMode::Tabbed)).unwrap();
    let shell = wm.shell_layout(area);
    assert_eq!(shell.top_bar_kind, None);
    assert_eq!(wm.tab_bar_rect(shell.workspace).map(|r| r.y), Some(0), "tab bar takes the top row");
    let mut buf = Buffer::empty(area);
    crate::ui::WorkspaceWidget::new(&wm).render(area, &mut buf);
    assert!(row_text(&buf, 0).contains("1:"), "{:?}", row_text(&buf, 0));
    // Mouse on row 0 now reaches the tab bar, not the pills.
    let order = wm.tab_order();
    let second = layout_tabs(&wm, wm.tab_bar_rect(shell.workspace).unwrap()).tabs[1].clone();
    click(&mut wm, MouseButton::Left, second.x0, 0, area);
    assert_eq!(wm.active_pane_id(), order[1]);

    wm.apply(Action::LayoutMode(WorkspaceLayoutMode::Tiled)).unwrap();
    assert_eq!(wm.shell_layout(area).top_bar_kind, Some(TopBarKind::Pills));
}

#[test]
fn window_menu_offers_tabbed_and_cycle_layout() {
    let window = crate::ui::menu_model::MENUBAR_CATEGORIES.iter().find(|c| c.title == "Window").unwrap();
    let item = |label: &str| window.items.iter().find(|i| i.label == label).map(|i| i.command);
    assert_eq!(item("Tabbed"), Some(":layout tabbed"));
    assert_eq!(item("Cycle Layout"), Some(":layout cycle"));
    assert_eq!(item("Toggle Stack/Tile"), None);
    let tabbed = parse_colon_command(":layout tabbed").unwrap().unwrap();
    let mut wm = wm_with(2, 24, 80);
    wm.apply(tabbed).unwrap();
    assert!(wm.is_tabbed());
}
