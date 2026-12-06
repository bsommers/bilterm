//! The Windows icon-resource planning in `build.rs` (`build_support/win_resource.rs`):
//! target gating, tool choice and arguments. Pure functions; no compiler is run.

#[allow(dead_code)]
#[path = "../build_support/win_resource.rs"]
mod win_resource;

use std::path::Path;
use win_resource::*;

#[test]
fn only_windows_targets_get_a_resource() {
    assert_eq!(flavor_for("windows", "msvc"), Some(Flavor::Rc));
    assert_eq!(flavor_for("windows", "gnu"), Some(Flavor::Windres));
    assert_eq!(flavor_for("windows", "gnullvm"), Some(Flavor::Windres));
    for (os, env) in [
        ("linux", "gnu"),
        ("linux", "musl"),
        ("macos", ""),
        ("freebsd", ""),
    ] {
        assert_eq!(flavor_for(os, env), None, "{os}/{env}");
    }
}

#[test]
fn rc_script_names_icon_one_with_forward_slashes() {
    assert_eq!(ICON_ID, bilterm::ui::app_icon::WIN_ICON_RESOURCE_ID);
    assert_eq!(
        rc_script(Path::new(r"C:\src\bilterm\docs\assets\icons\bilterm.ico")),
        "1 ICON \"C:/src/bilterm/docs/assets/icons/bilterm.ico\"\n"
    );
    assert_eq!(output_name(Flavor::Windres), "bilterm-icon.o");
    assert_eq!(output_name(Flavor::Rc), "bilterm-icon.res");
}

#[test]
fn windres_candidates_and_targets_per_arch() {
    let c = candidates(Flavor::Windres, "x86_64", None, false);
    assert_eq!(
        &c[..3],
        ["x86_64-w64-mingw32-windres", "windres", "llvm-windres"]
    );
    assert_eq!(
        candidates(Flavor::Windres, "x86", None, false)[0],
        "i686-w64-mingw32-windres"
    );
    assert_eq!(
        candidates(Flavor::Windres, "x86_64", Some(" /opt/w "), false),
        ["/opt/w"]
    );

    assert_eq!(
        windres_target("x86_64-w64-mingw32-windres", "x86_64"),
        None,
        "prefixed GNU windres"
    );
    assert_eq!(
        windres_target("/usr/bin/windres", "x86_64").as_deref(),
        Some("pe-x86-64")
    );
    assert_eq!(
        windres_target("llvm-windres-21", "aarch64").as_deref(),
        Some("aarch64-w64-mingw32")
    );
    let args = compile_args(
        Flavor::Windres,
        "llvm-windres",
        "x86_64",
        Path::new("in.rc"),
        Path::new("out.o"),
    );
    assert_eq!(
        args,
        [
            "--input",
            "in.rc",
            "--output",
            "out.o",
            "--output-format=coff",
            "--target=x86_64-w64-mingw32"
        ]
    );
}

#[test]
fn rc_is_only_tried_on_windows_hosts() {
    let linux = candidates(Flavor::Rc, "aarch64", None, false);
    assert!(!linux.contains(&"rc".to_string()), "Plan 9 rc is a shell");
    assert_eq!(linux[0], "llvm-rc");
    assert_eq!(candidates(Flavor::Rc, "aarch64", None, true)[0], "rc");
    let args = compile_args(
        Flavor::Rc,
        "rc",
        "x86_64",
        Path::new("in.rc"),
        Path::new("out.res"),
    );
    assert_eq!(args, ["/nologo", "/fo", "out.res", "in.rc"]);
    let llvm = compile_args(
        Flavor::Rc,
        "/usr/bin/llvm-rc-21",
        "aarch64",
        Path::new("/o/in.rc"),
        Path::new("/o/out.res"),
    );
    assert_eq!(
        llvm,
        ["-no-preprocess", "-fo", "/o/out.res", "--", "/o/in.rc"],
        "absolute Unix paths are not flags"
    );
}
