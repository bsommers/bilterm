//! Windows only: links `docs/assets/icons/bilterm.ico` into `bilterm.exe` as icon resource 1,
//! so Explorer, the taskbar and the Win32 GUI window show it. No build dependency: it runs
//! whichever resource compiler the toolchain already has.
//!
//! - `*-windows-gnu`: `windres` (`<arch>-w64-mingw32-windres`, `windres`, `llvm-windres`)
//!   writes a COFF object that the MinGW linker takes as an ordinary input.
//! - `*-windows-msvc`: `rc.exe` (on PATH, else the newest Windows 10/11 SDK), or `llvm-rc`
//!   for cross builds; `link.exe` / `lld-link` take the `.res` directly.
//!
//! Override the tool with `BILTERM_WINDRES` (gnu) or `BILTERM_RC` (msvc). When no tool is
//! found or it fails, the build continues with a `cargo:warning` and the exe gets the
//! default icon. Non-Windows targets never run any of this.
//!
//! Shared by `build.rs` and `tests/build_win_resource.rs` (pure planning functions).

use std::path::{Path, PathBuf};
use std::process::Command;

/// The resource-compiler flavour a target needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// GNU `windres` syntax, COFF object output.
    Windres,
    /// Microsoft `rc` syntax (also `llvm-rc`), `.res` output.
    Rc,
}

/// Which flavour (if any) `target_os` / `target_env` (`CARGO_CFG_TARGET_*`) need.
pub fn flavor_for(target_os: &str, target_env: &str) -> Option<Flavor> {
    match (target_os, target_env) {
        ("windows", "msvc") => Some(Flavor::Rc),
        ("windows", _) => Some(Flavor::Windres),
        _ => None,
    }
}

/// Icon group id (matches `bilterm::ui::app_icon::WIN_ICON_RESOURCE_ID`).
pub const ICON_ID: u16 = 1;

/// The `.rc` script: icon group [`ICON_ID`] from `ico` (forward slashes: rc accepts them and
/// they need no escaping).
pub fn rc_script(ico: &Path) -> String {
    let p = ico.to_string_lossy().replace('\\', "/").replace('"', "");
    format!("{ICON_ID} ICON \"{p}\"\n")
}

/// Output file name for a flavour.
pub fn output_name(flavor: Flavor) -> &'static str {
    match flavor {
        Flavor::Windres => "bilterm-icon.o",
        Flavor::Rc => "bilterm-icon.res",
    }
}

fn tool_name(tool: &str) -> String {
    Path::new(tool)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The `--target` an unprefixed windres needs for `arch` (`CARGO_CFG_TARGET_ARCH`): a MinGW
/// triple for `llvm-windres`, a BFD name for GNU `windres` (`None` for a triple-prefixed
/// GNU windres, which already targets its arch).
pub fn windres_target(tool: &str, arch: &str) -> Option<String> {
    let name = tool_name(tool);
    let gnu_arch = if arch == "x86" { "i686" } else { arch };
    if name.contains("llvm-windres") {
        return Some(format!("{gnu_arch}-w64-mingw32"));
    }
    if name.contains("-w64-mingw32-") {
        return None;
    }
    match arch {
        "x86_64" => Some("pe-x86-64".into()),
        "x86" => Some("pe-i386".into()),
        "aarch64" => Some("pe-aarch64-little".into()),
        _ => None,
    }
}

/// Candidate tools, most specific first. `override_tool` (env) wins outright. `rc` is only
/// tried on a Windows host (elsewhere `rc` is usually the Plan 9 shell).
pub fn candidates(
    flavor: Flavor,
    arch: &str,
    override_tool: Option<&str>,
    host_windows: bool,
) -> Vec<String> {
    if let Some(t) = override_tool.filter(|t| !t.trim().is_empty()) {
        return vec![t.trim().to_string()];
    }
    let llvm = |base: &str| -> Vec<String> {
        std::iter::once(base.to_string())
            .chain((15..=22).rev().map(|v| format!("{base}-{v}")))
            .collect()
    };
    match flavor {
        Flavor::Windres => {
            let gnu_arch = if arch == "x86" { "i686" } else { arch };
            let mut v = vec![
                format!("{gnu_arch}-w64-mingw32-windres"),
                "windres".to_string(),
            ];
            v.extend(llvm("llvm-windres"));
            v
        }
        Flavor::Rc => {
            let mut v = if host_windows {
                vec!["rc".to_string()]
            } else {
                Vec::new()
            };
            v.extend(llvm("llvm-rc"));
            v
        }
    }
}

/// Arguments for compiling `rc` to `out` with `tool`.
pub fn compile_args(flavor: Flavor, tool: &str, arch: &str, rc: &Path, out: &Path) -> Vec<String> {
    let (rc, out) = (
        rc.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
    );
    match flavor {
        Flavor::Windres => {
            let mut a = vec![
                "--input".into(),
                rc,
                "--output".into(),
                out,
                "--output-format=coff".into(),
            ];
            a.extend(windres_target(tool, arch).map(|t| format!("--target={t}")));
            a
        }
        // llvm-rc on a Unix host would read an absolute `/path` as a `/flag`: use `-` options
        // and `--`; it also needs no preprocessor for this script.
        Flavor::Rc if tool_name(tool).contains("llvm-rc") => {
            vec!["-no-preprocess".into(), "-fo".into(), out, "--".into(), rc]
        }
        Flavor::Rc => vec!["/nologo".into(), "/fo".into(), out, rc],
    }
}

/// On a Windows host, `rc.exe` from the newest installed Windows SDK when it is not on PATH.
fn sdk_rc_exe() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let host = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };
    let root = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)?
        .join("Windows Kits")
        .join("10")
        .join("bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&root)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    versions.sort();
    versions
        .into_iter()
        .rev()
        .map(|v| v.join(host).join("rc.exe"))
        .find(|p| p.is_file())
}

fn runs(tool: &str, args: &[String]) -> Result<(), String> {
    match Command::new(tool).args(args).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!(
            "{tool} failed: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Err(format!("{tool}: {e}")),
    }
}

/// build.rs entry point.
pub fn embed_icon() {
    for k in ["BILTERM_WINDRES", "BILTERM_RC"] {
        println!("cargo:rerun-if-env-changed={k}");
    }
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let Some(flavor) = flavor_for(&env("CARGO_CFG_TARGET_OS"), &env("CARGO_CFG_TARGET_ENV")) else {
        return;
    };
    let manifest = PathBuf::from(env("CARGO_MANIFEST_DIR"));
    let ico = manifest.join("docs/assets/icons/bilterm.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let out_dir = PathBuf::from(env("OUT_DIR"));
    let rc = out_dir.join("bilterm-icon.rc");
    let out = out_dir.join(output_name(flavor));
    if let Err(e) = std::fs::write(&rc, rc_script(&ico)) {
        println!(
            "cargo:warning=app icon not embedded: cannot write {}: {e}",
            rc.display()
        );
        return;
    }
    let arch = env("CARGO_CFG_TARGET_ARCH");
    let override_tool = std::env::var(if flavor == Flavor::Rc {
        "BILTERM_RC"
    } else {
        "BILTERM_WINDRES"
    })
    .ok();
    let mut tools = candidates(flavor, &arch, override_tool.as_deref(), cfg!(windows));
    if flavor == Flavor::Rc && override_tool.is_none() {
        tools.extend(sdk_rc_exe().map(|p| p.to_string_lossy().into_owned()));
    }
    let mut errors = Vec::new();
    for tool in &tools {
        match runs(tool, &compile_args(flavor, tool, &arch, &rc, &out)) {
            Ok(()) if out.is_file() => {
                println!("cargo:rustc-link-arg-bins={}", out.display());
                return;
            }
            Ok(()) => errors.push(format!("{tool}: no output")),
            Err(e) => errors.push(e),
        }
    }
    let shown: Vec<&String> = errors
        .iter()
        .filter(|e| !e.contains("No such file") && !e.contains("not found"))
        .collect();
    println!(
        "cargo:warning=app icon not embedded in bilterm.exe (no working resource compiler; tried {}){}",
        tools.join(", "),
        shown.first().map(|e| format!(": {e}")).unwrap_or_default()
    );
}
