//! Window icon and class for both X11 windows (legacy `--gui` and `--thin-gui`): sets
//! `_NET_WM_ICON` from the embedded rasters and `WM_CLASS` so docks, taskbars and Alt+Tab
//! show the bilterm icon and match the window to `bilterm.desktop` (`StartupWMClass`).
//! Call it before `XMapWindow`: some window managers read `WM_CLASS` only at map time.

use super::*;
use crate::ui::app_icon;

type FnChangeProperty = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_ulong,
    c_ulong,
    c_int,
    c_int,
    *const c_uchar,
    c_int,
) -> c_int;

/// Predefined atoms (X11/Xatom.h).
const XA_CARDINAL: c_ulong = 6;
const XA_STRING: c_ulong = 31;
const XA_WM_CLASS: c_ulong = 67;
const PROP_MODE_REPLACE: c_int = 0;

/// Best effort: a libX11 without `XChangeProperty` just leaves the default icon.
pub(super) fn apply_wm_icon_and_class(api: &X11Api, dpy: *mut c_void, win: c_ulong) {
    let Some(change) =
        // SAFETY: `_lib_x11` is the non-null libX11 handle from X11Api::load (never closed), and FnChangeProperty matches XChangeProperty's C signature; a missing symbol yields None.
        (unsafe { load_sym::<FnChangeProperty>(api._lib_x11, b"XChangeProperty\0") })
    else {
        return;
    };
    let class = app_icon::wm_class_property();
    // Format-32 property data is an array of C `long`s, whatever their width.
    let icon: Vec<c_ulong> = app_icon::net_wm_icon_cardinals()
        .into_iter()
        .map(|c| c as c_ulong)
        .collect();
    // SAFETY: `dpy` is the caller's open, non-null display; the atom name is a NUL-terminated C-string literal.
    let net_wm_icon = unsafe { (api.x_intern_atom)(dpy, c"_NET_WM_ICON".as_ptr(), 0) };
    // SAFETY: `dpy` is open and `win` lives on it; `class` holds `class.len()` bytes (format 8) and `icon` holds `icon.len()` C longs (format-32 data is an array of `long`), both alive across the calls.
    unsafe {
        change(
            dpy,
            win,
            XA_WM_CLASS,
            XA_STRING,
            8,
            PROP_MODE_REPLACE,
            class.as_ptr(),
            class.len() as c_int,
        );
        if net_wm_icon != 0 && !icon.is_empty() {
            change(
                dpy,
                win,
                net_wm_icon,
                XA_CARDINAL,
                32,
                PROP_MODE_REPLACE,
                icon.as_ptr().cast(),
                icon.len() as c_int,
            );
        }
    }
}
