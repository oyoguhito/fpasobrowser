// Recent Rust toolchains surface successful macOS linker stderr as warnings.
// Servo's monolithic binary can exceed ld's compact-unwind encoding budget;
// the linker already falls back to DWARF unwind data and this is not a build
// or runtime failure. Suppress that platform-specific toolchain diagnostic
// without changing the application's panic or exception-handling behaviour.
#![cfg_attr(target_os = "macos", allow(linker_messages))]

use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use clap::Parser;
use fpasobrowser::{
    detailed_version_info,
    render::{kitty::fpasoterm_graphics_bridge_status, BackendChoice, TerminalCellPixels},
};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::{
    io::{self, Write},
    path::PathBuf,
};
use url::Url;

mod app;
#[cfg(feature = "cef-engine")]
#[path = "cef_browser.rs"]
mod browser;
#[cfg(all(not(feature = "cef-engine"), feature = "servo-engine"))]
#[path = "servo_browser.rs"]
mod browser;
#[cfg(not(any(feature = "cef-engine", feature = "servo-engine")))]
compile_error!("enable either the cef-engine or servo-engine feature");
mod input;
mod terminal;

use app::AppOptions;
use browser::{BrowserOptions, BrowserViewport};
pub use fpasobrowser::{render, version_info};
use terminal::UiChrome;

#[derive(Debug, Parser)]
#[command(author, version, about, long_version = detailed_version_info())]
struct Cli {
    /// Print detailed version/build information and exit.
    #[arg(long)]
    version_info: bool,

    /// Check the embedded Servo runtime files available to this binary and exit.
    /// For a source checkout that cannot build yet, use bin/fpasobrowser.ps1
    /// --doctor on Windows or bin/fpasobrowser --doctor on Unix instead.
    #[arg(long)]
    doctor: bool,

    /// Rendering backend to use. The default auto-detects Kitty Graphics and otherwise uses portable half-block.
    #[arg(long, value_enum, env = "FPASOBROWSER_BACKEND")]
    backend: Option<BackendChoice>,

    /// Terminal UI outside the page: "full" shows status, tabs, and mouse toolbar; "compact" keeps only status; "page" hides all text chrome.
    #[arg(long, value_enum, default_value_t = UiChrome::Full, env = "FPASOBROWSER_UI")]
    ui: UiChrome,

    /// Browser viewport in pixels, for example 1280x720.
    #[arg(long, value_parser = parse_viewport, env = "FPASOBROWSER_VIEWPORT")]
    viewport: Option<BrowserViewport>,

    /// Physical pixel size of one terminal cell for the SIXEL backend, for example 8x17.
    /// This keeps the SIXEL raster, Servo viewport, and mouse coordinates aligned.
    #[arg(
        long,
        value_parser = parse_terminal_cell_pixels,
        env = "FPASOBROWSER_SIXEL_CELL_SIZE",
        value_name = "WIDTHxHEIGHT"
    )]
    sixel_cell_size: Option<TerminalCellPixels>,

    /// Save the captured screenshot PNG to this path on each redraw.
    #[arg(long)]
    dump_screenshot: Option<PathBuf>,

    /// Capture one screenshot and exit without entering the terminal UI.
    #[arg(long)]
    capture_only: bool,

    /// Print diagnostic progress messages to stderr.
    #[arg(long)]
    debug: bool,

    /// Show a rolling POST/RECV operation timeline over the terminal page.
    /// `--debug` enables this overlay too; press D in normal mode to toggle it.
    #[arg(long)]
    debug_overlay: bool,

    /// URL to open. When omitted, show fpasobrowser's built-in start page.
    url: Option<Url>,
}

fn main() -> Result<()> {
    // Clap owns the conventional `--version` / `-V` flags. `-v` is kept as a
    // fpasoterm-compatible alias, but must be handled before parsing so it
    // cannot become a required field or initialize the embedded Servo runtime.
    if std::env::args_os().skip(1).any(|argument| argument == "-v") {
        print_version_info_and_exit()?;
    }
    let cli = Cli::parse();
    if cli.version_info {
        print_version_info_and_exit()?;
    }
    if cli.doctor {
        return print_runtime_doctor();
    }
    let capture_only = cli.capture_only;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("create fpasobrowser async runtime")?;
    let result = runtime.block_on(run(cli));

    if capture_only {
        // Servo can leave process-global platform resources behind after an
        // otherwise successful offscreen capture. The PNG is already flushed
        // before run returns; bypassing Tokio/Servo's process-exit teardown
        // avoids a post-capture crash while retaining the conventional exit
        // status for this one-shot command.
        match result {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                eprintln!("Error: {error:#}");
                std::process::exit(1);
            }
        }
    }

    // The interactive path explicitly joins its Servo owner thread before
    // returning.  Let Rust/Tokio then unwind normally: forcing process exit
    // while Servo still owns Mozilla mutexes can race its native destructors
    // and crash at shutdown.
    result
}

fn print_version_info_and_exit() -> Result<()> {
    // Do not construct Tokio or enter Servo's linked runtime for a simple
    // metadata query. In particular, process termination after a Tokio
    // runtime had been created could wait indefinitely on this platform.
    // Flushing before the explicit exit preserves the expected CLI output.
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", version_info()).context("write version information")?;
    stdout.flush().context("flush version information")?;
    std::process::exit(0);
}

/// Report runtime files which are outside Cargo's dependency resolver.
///
/// Cargo can resolve Rust crates and invoke the native build, but it cannot
/// explain a missing DLL after an already-built Windows executable has been
/// copied elsewhere.  Keep this check in the binary for release artifacts;
/// the source-checkout launchers provide the earlier build prerequisite check.
fn print_runtime_doctor() -> Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "fpasobrowser doctor")?;
    writeln!(stdout, "version: {}", version_info())?;
    #[cfg(feature = "cef-engine")]
    writeln!(
        stdout,
        "engine: Chromium/CEF sidecar (requires matching staged CEF runtime)"
    )?;
    #[cfg(not(feature = "cef-engine"))]
    writeln!(
        stdout,
        "engine: embedded Servo (no external browser required)"
    )?;

    let executable = std::env::current_exe().context("locate fpasobrowser executable")?;
    writeln!(stdout, "executable: {}", executable.display())?;

    #[cfg(target_os = "windows")]
    {
        let directory = executable
            .parent()
            .context("locate fpasobrowser executable directory")?;
        let mut missing = Vec::new();
        for name in ["libEGL.dll", "libGLESv2.dll"] {
            let path = directory.join(name);
            if path.is_file() {
                writeln!(stdout, "runtime {name}: OK ({})", path.display())?;
            } else {
                writeln!(
                    stdout,
                    "runtime {name}: MISSING (expected beside fpasobrowser.exe)"
                )?;
                missing.push(name);
            }
        }
        if !missing.is_empty() {
            anyhow::bail!(
                "Windows ANGLE runtime is incomplete. Re-extract the complete release archive, or run scripts/prepare-windows-runtime.ps1 after a source build."
            );
        }
    }

    #[cfg(target_os = "linux")]
    {
        match Command::new("ldd").arg(&executable).output() {
            Ok(output) if output.status.success() => {
                let ldd_output = String::from_utf8_lossy(&output.stdout);
                let missing: Vec<_> = ldd_output
                    .lines()
                    .filter(|line| line.contains("=> not found"))
                    .collect();
                if missing.is_empty() {
                    writeln!(stdout, "runtime shared libraries: OK")?;
                } else {
                    for line in missing {
                        writeln!(stdout, "runtime shared library: MISSING ({line})")?;
                    }
                    anyhow::bail!(
                        "the embedded Servo binary has missing Linux shared libraries; see bin/fpasobrowser --doctor for source-build guidance"
                    );
                }
            }
            Ok(output) => writeln!(
                stdout,
                "runtime shared libraries: unable to inspect (ldd exited {})",
                output.status
            )?,
            Err(error) => writeln!(
                stdout,
                "runtime shared libraries: unable to run ldd ({error})"
            )?,
        }
    }

    #[cfg(target_os = "macos")]
    writeln!(
        stdout,
        "runtime shared libraries: macOS system frameworks are resolved by the operating system"
    )?;

    writeln!(stdout, "result: ready")?;
    stdout.flush().context("flush doctor output")?;
    Ok(())
}

async fn run(cli: Cli) -> Result<()> {
    let backend_selection = select_backend(cli.backend);
    let backend = backend_selection.choice;
    let url = match cli.url {
        Some(url) => url,
        None => default_start_page_url()?,
    };
    if cli.sixel_cell_size.is_some() && backend != BackendChoice::Sixel {
        anyhow::bail!("--sixel-cell-size requires --backend sixel");
    }
    let options = AppOptions {
        browser: BrowserOptions {
            debug: cli.debug,
            viewport: cli.viewport,
            terminal_cell_pixels: None,
            low_resource_viewport: false,
        },
        dump_screenshot: cli.dump_screenshot,
        capture_only: cli.capture_only,
        sixel_cell_pixels: cli.sixel_cell_size,
        ui_chrome: cli.ui,
        initial_activity: backend_selection.initial_activity,
        debug_overlay: cli.debug_overlay,
    };
    app::run(url, backend, options).await
}

#[derive(Debug, PartialEq, Eq)]
struct BackendSelection {
    choice: BackendChoice,
    initial_activity: Option<String>,
}

/// Resolve the implicit and `auto` choices before entering raw terminal mode.
///
/// Kitty Graphics has no portable, side-effect-free capability query that can
/// be issued before a TUI takes ownership of terminal input. Use positive
/// identifiers that are inherited by child processes instead: Kitty exposes
/// `KITTY_WINDOW_ID`/an `xterm-kitty` TERM and fpasoterm sets
/// `TERM_PROGRAM=fpasoterm`. On Windows, a current fpasoterm also advertises
/// its authenticated graphics bridge through `FPASOTERM_GRAPHICS_TRANSPORT=ipc-v1`.
/// The bridge preserves Kitty PNG image/placement semantics while bypassing
/// ConPTY, which removes the public APC stream before the renderer can parse
/// it. Unknown terminals deliberately fall back rather than receiving opaque
/// graphics escape sequences.
fn select_backend(requested: Option<BackendChoice>) -> BackendSelection {
    select_backend_from_environment(requested, |name| std::env::var(name).ok())
}

fn select_backend_from_environment<F>(
    requested: Option<BackendChoice>,
    environment: F,
) -> BackendSelection
where
    F: Fn(&str) -> Option<String>,
{
    match requested {
        // An explicit Kitty request is an intentional diagnostic/compatibility
        // choice. Keep auto detection conservative for an old Windows
        // fpasoterm, but do not silently replace the requested backend: the
        // fpasoterm's compatible Kitty presentation even when a shell
        // inherited without its capability variable.
        Some(BackendChoice::Kitty) if legacy_windows_fpasoterm(&environment) => BackendSelection {
            choice: BackendChoice::Kitty,
            initial_activity: Some(String::from(
                "Windows fpasoterm graphics bridge is not advertised; forcing Kitty output (update fpasoterm if no image appears)",
            )),
        },
        Some(choice @ (BackendChoice::HalfBlock | BackendChoice::Sixel | BackendChoice::Kitty)) => {
            BackendSelection {
                choice,
                initial_activity: None,
            }
        }
        None | Some(BackendChoice::Auto) if kitty_graphics_is_advertised(&environment) => {
            BackendSelection {
                choice: BackendChoice::Kitty,
                initial_activity: None,
            }
        }
        None | Some(BackendChoice::Auto) => BackendSelection {
            choice: BackendChoice::HalfBlock,
            initial_activity: Some(String::from(
                "Kitty Graphics not detected; using half-block (use --backend kitty to force)",
            )),
        },
    }
}

fn kitty_graphics_is_advertised<F>(environment: &F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    // Herdr creates panes from a background server, so its TERM_PROGRAM is
    // deliberately `herdr` rather than the fpasoterm that presents the pane.
    // On Windows, a live fpasoterm recovery record is the positive capability
    // signal for precisely that nested case.  Do not apply it to unrelated
    // consoles merely because fpasoterm happens to be open elsewhere.
    if cfg!(target_os = "windows")
        && environment("HERDR_ENV").is_some_and(|value| value == "1")
        && fpasoterm_graphics_bridge_status().is_ready()
    {
        return true;
    }
    if environment("TERM_PROGRAM").is_some_and(|value| value.eq_ignore_ascii_case("fpasoterm")) {
        return !cfg!(target_os = "windows") || fpasoterm_graphics_is_advertised(environment);
    }
    environment("KITTY_WINDOW_ID").is_some_and(|value| !value.trim().is_empty())
        || environment("TERM").is_some_and(|value| value.eq_ignore_ascii_case("xterm-kitty"))
}

fn legacy_windows_fpasoterm<F>(environment: &F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    cfg!(target_os = "windows")
        && environment("TERM_PROGRAM").is_some_and(|value| value.eq_ignore_ascii_case("fpasoterm"))
        && !fpasoterm_graphics_is_advertised(environment)
}

fn fpasoterm_graphics_is_advertised<F>(environment: &F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    environment("FPASOTERM_GRAPHICS_TRANSPORT")
        .is_some_and(|value| value.eq_ignore_ascii_case("ipc-v1"))
}

/// Create a portable, self-contained start page for URL-less launches.
///
/// A `data:` URL avoids a path next to the executable, so the same entry point
/// works from a source checkout, a release archive, and an installed binary.
/// The page deliberately keeps navigation in the terminal viewer: `g` or the
/// visible `[URL]` toolbar opens the normal URL prompt.
fn default_start_page_url() -> Result<Url> {
    const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>fpasobrowser</title>
<style>
body { background:#10151d; color:#e6edf3; font:18px system-ui,sans-serif; margin:0; }
main { max-width:760px; margin:12vh auto; padding:0 2rem; }
h1 { color:#7dd3fc; margin-bottom:.2rem; } code { color:#facc15; }
a { color:#7dd3fc; } li { margin:.6rem 0; } .note { color:#a7b1c2; }
</style></head><body><main>
<h1>fpasobrowser</h1>
<p>Embedded Servo terminal web viewer</p>
<p>Press <code>g</code> or click <code>[URL]</code> in the toolbar to open an address.</p>
<ul>
<li><a href="https://example.com/">Open example.com</a></li>
<li><a href="https://www.google.com/">Open Google</a></li>
<li><a href="https://www.rust-lang.org/">Open rust-lang.org</a></li>
</ul>
<p class="note">Press <code>?</code> for controls. Use <code>i</code> before typing into a page field.</p>
</main></body></html>"#;
    let encoded = STANDARD.encode(PAGE);
    Url::parse(&format!("data:text/html;charset=utf-8;base64,{encoded}"))
        .context("construct built-in start page URL")
}

fn parse_viewport(value: &str) -> Result<BrowserViewport> {
    let (width, height) = value
        .split_once('x')
        .or_else(|| value.split_once('X'))
        .with_context(|| format!("viewport must be WIDTHxHEIGHT, got {value:?}"))?;
    let width = width
        .parse::<u32>()
        .with_context(|| format!("invalid viewport width in {value:?}"))?;
    let height = height
        .parse::<u32>()
        .with_context(|| format!("invalid viewport height in {value:?}"))?;
    if width == 0 || height == 0 {
        anyhow::bail!("viewport dimensions must be greater than zero");
    }
    Ok(BrowserViewport { width, height })
}

fn parse_terminal_cell_pixels(value: &str) -> Result<TerminalCellPixels> {
    let (width, height) = value
        .split_once('x')
        .or_else(|| value.split_once('X'))
        .with_context(|| {
            format!(
                "SIXEL cell size must be WIDTHxHEIGHT, got {value:?}; use the terminal cell's physical pixel dimensions"
            )
        })?;
    let width = width
        .parse::<u32>()
        .with_context(|| format!("invalid SIXEL cell width in {value:?}"))?;
    let height = height
        .parse::<u32>()
        .with_context(|| format!("invalid SIXEL cell height in {value:?}"))?;
    if width == 0 || height == 0 {
        anyhow::bail!("SIXEL cell dimensions must be greater than zero");
    }
    Ok(TerminalCellPixels { width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_backend_uses_the_platform_default() {
        let cli = Cli::try_parse_from(["fpasobrowser", "https://example.com/"])
            .expect("parse default CLI invocation");
        assert_eq!(cli.backend, None);
        let selection = select_backend_from_environment(cli.backend, |_| None);
        assert_eq!(selection.choice, BackendChoice::HalfBlock);
        assert!(selection.initial_activity.is_some());
    }

    #[test]
    fn auto_backend_prefers_kitty_in_fpasoterm() {
        let selection =
            select_backend_from_environment(Some(BackendChoice::Auto), |name| match name {
                "TERM_PROGRAM" => Some(String::from("fpasoterm")),
                "FPASOTERM_GRAPHICS_TRANSPORT" => Some(String::from("ipc-v1")),
                _ => None,
            });
        assert_eq!(selection.choice, BackendChoice::Kitty);
        assert_eq!(selection.initial_activity, None);
    }

    #[test]
    fn kitty_environment_is_enough_for_the_implicit_backend() {
        let selection = select_backend_from_environment(None, |name| {
            (name == "KITTY_WINDOW_ID").then(|| String::from("42"))
        });
        assert_eq!(selection.choice, BackendChoice::Kitty);
    }

    #[test]
    fn explicit_backend_is_never_rewritten_by_detection() {
        let selection = select_backend_from_environment(Some(BackendChoice::Kitty), |_| None);
        assert_eq!(selection.choice, BackendChoice::Kitty);
        assert_eq!(selection.initial_activity, None);
    }

    #[test]
    fn fpasoterm_graphics_capability_is_recognized() {
        assert!(fpasoterm_graphics_is_advertised(&|name| {
            (name == "FPASOTERM_GRAPHICS_TRANSPORT").then(|| String::from("ipc-v1"))
        }));
    }

    #[test]
    fn omitted_url_opens_the_embedded_start_page() {
        let cli = Cli::try_parse_from(["fpasobrowser"]).expect("parse URL-less invocation");
        assert!(cli.url.is_none());

        let url = default_start_page_url().expect("create start page URL");
        assert_eq!(url.scheme(), "data");
        assert!(url.as_str().contains("base64,"));
    }

    #[test]
    fn doctor_option_is_parsed_without_starting_servo() {
        let cli =
            Cli::try_parse_from(["fpasobrowser", "--doctor"]).expect("parse doctor invocation");
        assert!(cli.doctor);
        assert!(cli.url.is_none());
    }

    #[test]
    fn compact_ui_option_is_parsed() {
        let cli = Cli::try_parse_from(["fpasobrowser", "--ui", "compact"])
            .expect("parse compact terminal UI option");
        assert_eq!(cli.ui, UiChrome::Compact);
    }

    #[test]
    fn diagnostics_overlay_option_is_parsed() {
        let cli = Cli::try_parse_from(["fpasobrowser", "--debug-overlay"])
            .expect("parse diagnostics overlay option");
        assert!(cli.debug_overlay);
    }

    #[test]
    fn sixel_cell_size_accepts_physical_pixel_dimensions() {
        assert_eq!(
            parse_terminal_cell_pixels("8x17").expect("parse SIXEL cell size"),
            TerminalCellPixels {
                width: 8,
                height: 17
            }
        );
        assert_eq!(
            Cli::try_parse_from([
                "fpasobrowser",
                "--backend",
                "sixel",
                "--sixel-cell-size",
                "9X18",
                "https://example.com/"
            ])
            .expect("parse SIXEL override")
            .sixel_cell_size,
            Some(TerminalCellPixels {
                width: 9,
                height: 18
            })
        );
        assert!(parse_terminal_cell_pixels("0x17").is_err());
    }
}
