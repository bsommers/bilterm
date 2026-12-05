use super::*;

const ICO: &[u8] = include_bytes!("../../docs/assets/icons/bilterm.ico");
const ICNS: &[u8] = include_bytes!("../../docs/assets/icons/bilterm.icns");
const DESKTOP: &str = include_str!("../../packaging/linux/bilterm.desktop");
const PLIST: &str = include_str!("../../packaging/macos/Info.plist");
const MAC_LAUNCHER: &str = include_str!("../../packaging/macos/bilterm-launcher");

fn alpha(rgba: &[u8], size: u32, x: u32, y: u32) -> u8 {
    rgba[((y * size + x) * 4 + 3) as usize]
}

/// `(width, height)` from a PNG's IHDR.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    assert_eq!(&png[12..16], b"IHDR");
    let be = |o: usize| u32::from_be_bytes([png[o], png[o + 1], png[o + 2], png[o + 3]]);
    (be(16), be(20))
}

#[test]
fn embedded_rgba_icons_have_expected_sizes_and_transparent_corners() {
    for size in ICON_RGBA_SIZES {
        let px = icon_rgba(size).expect("embedded");
        assert_eq!(px.len(), (size * size * 4) as usize, "{size}px byte length");
        let m = size - 1;
        for (x, y) in [(0, 0), (m, 0), (0, m), (m, m)] {
            assert_eq!(
                alpha(px, size, x, y),
                0,
                "{size}px corner ({x},{y}) must be fully transparent"
            );
        }
        assert_eq!(
            alpha(px, size, size / 2, size / 2),
            255,
            "{size}px centre is opaque"
        );
    }
    assert!(icon_rgba(64).is_none());
}

#[test]
fn net_wm_icon_layout_is_width_height_then_argb_pixels() {
    let red_half = [255u8, 0, 0, 128];
    let img: Vec<u8> = red_half.repeat(4);
    let v = net_wm_icon_from(&[(2, &img), (3, &img[..4])]);
    assert_eq!(
        v,
        vec![2, 2, 0x80FF_0000, 0x80FF_0000, 0x80FF_0000, 0x80FF_0000],
        "mismatched image skipped"
    );
    assert_eq!(rgba_to_argb([0x11, 0x22, 0x33, 0x44]), 0x4411_2233);

    let all = net_wm_icon_cardinals();
    let expected: usize = ICON_RGBA_SIZES.iter().map(|&s| 2 + (s * s) as usize).sum();
    assert_eq!(all.len(), expected);
    assert_eq!((all[0], all[1]), (16, 16));
    assert!(
        all.iter().all(|&c| c <= u64::from(u32::MAX)),
        "cardinals fit 32 bits"
    );
}

#[test]
fn wm_class_matches_desktop_startup_wm_class() {
    assert_eq!(wm_class_property(), b"bilterm\0bilterm\0");
    assert!(DESKTOP.contains(&format!("StartupWMClass={WM_CLASS_NAME}\n")));
}

#[test]
fn packaged_launch_files_match_their_generators() {
    assert_eq!(
        DESKTOP,
        crate::launcher::desktop_entry_contents("bilterm", "bilterm")
    );
    assert_eq!(
        PLIST,
        crate::launcher::macos_info_plist_contents("@VERSION@")
    );
    assert!(PLIST.contains("<key>CFBundleIconFile</key>\n<string>Bilterm</string>\n"));
    assert_eq!(
        MAC_LAUNCHER,
        crate::launcher::macos_launcher_script_contents("$(dirname \"$0\")/bilterm")
    );
}

#[test]
fn macos_dock_png_is_256_square() {
    assert_eq!(
        png_size(crate::ui::gui_font::EMBEDDED_APP_ICON_PNG),
        (256, 256)
    );
}

#[test]
fn ico_holds_small_and_large_png_entries() {
    assert_eq!(&ICO[..4], &[0, 0, 1, 0], "ICONDIR type 1");
    let count = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
    let mut sizes = Vec::new();
    for i in 0..count {
        let e = &ICO[6 + 16 * i..6 + 16 * (i + 1)];
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let dim = if e[0] == 0 { 256 } else { u32::from(e[0]) };
        assert_eq!(png_size(&ICO[off..off + len]), (dim, dim), "entry {i}");
        sizes.push(dim);
    }
    assert_eq!(sizes, [16, 24, 32, 48, 64, 256]);
}

#[test]
fn icns_holds_every_iconset_size() {
    assert_eq!(&ICNS[..4], b"icns");
    assert_eq!(
        u32::from_be_bytes([ICNS[4], ICNS[5], ICNS[6], ICNS[7]]) as usize,
        ICNS.len()
    );
    let mut pos = 8;
    let mut found = Vec::new();
    while pos < ICNS.len() {
        let kind = std::str::from_utf8(&ICNS[pos..pos + 4])
            .expect("ascii type")
            .to_string();
        let len = u32::from_be_bytes([ICNS[pos + 4], ICNS[pos + 5], ICNS[pos + 6], ICNS[pos + 7]])
            as usize;
        let (w, _) = png_size(&ICNS[pos + 8..pos + len]);
        found.push((kind, w));
        pos += len;
    }
    let want = [
        ("icp4", 16),
        ("icp5", 32),
        ("icp6", 64),
        ("ic07", 128),
        ("ic08", 256),
        ("ic09", 512),
        ("ic10", 1024),
        ("ic11", 32),
        ("ic12", 64),
        ("ic13", 256),
        ("ic14", 512),
    ];
    let want: Vec<(String, u32)> = want.iter().map(|(k, w)| (k.to_string(), *w)).collect();
    assert_eq!(found, want);
}

#[test]
fn dock_icon_is_left_to_the_bundle_inside_an_app() {
    assert!(!should_set_dock_icon(
        "/Applications/Bilterm.app/Contents/MacOS/bilterm"
    ));
    assert!(should_set_dock_icon("/Users/someone/.local/bin/bilterm"));
    assert!(should_set_dock_icon("/opt/homebrew/bin/bilterm"));
}
