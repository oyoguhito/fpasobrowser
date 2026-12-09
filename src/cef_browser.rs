//! Chromium/CEF-backed browser client.
//!
//! CEF stays in the native `fpasobrowser-cef-host` sidecar.  This module owns
//! its stdin/stdout protocol and translates its packed BGRA frames into the
//! ordinary RGBA images used by all terminal renderers.  Keeping the boundary
//! process-based avoids binding CEF's multi-process lifetime to Rust FFI.

use crate::{
    input::BrowserModifiers,
    render::{RenderSize, TerminalCellPixels},
};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use image::{DynamicImage, RgbaImage};
use std::{
    env, fs,
    io::{BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::task;
use url::Url;

const DEFAULT_BROWSER_VIEWPORT_WIDTH: u32 = 960;
const DEFAULT_BROWSER_VIEWPORT_HEIGHT: u32 = 540;
const LOW_RESOURCE_BROWSER_VIEWPORT_WIDTH: u32 = 640;
const LOW_RESOURCE_BROWSER_VIEWPORT_HEIGHT: u32 = 360;
// fpasoterm's graphics titlebar exposes a 50% preset. Keep its visible label
// truthful for the Chromium renderer as well as the previous terminal-browser
// path. The viewport is still bounded by the host's 16k protocol limit.
const MIN_BROWSER_ZOOM_PERCENT: u16 = 50;
const MAX_BROWSER_ZOOM_PERCENT: u16 = 150;
const PROTOCOL_VERSION: &str = "v1";
const CEF_SESSION_CACHE_PREFIX: &str = "session-";
const CEF_SESSION_CACHE_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

pub const ENGINE_DISPLAY_NAME: &str = "Chromium/CEF";

#[derive(Debug, Clone, Default)]
pub struct BrowserOptions {
    /// Emit CEF host diagnostics to stderr.
    pub debug: bool,
    pub viewport: Option<BrowserViewport>,
    /// Physical terminal-cell pixels required by the selected renderer.
    pub terminal_cell_pixels: Option<TerminalCellPixels>,
    /// Use a smaller source surface when output is reduced to terminal cells.
    pub low_resource_viewport: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserViewport {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct PageState {
    pub url: Url,
    pub scroll_y: i64,
}

impl PageState {
    #[must_use]
    pub fn new(url: Url) -> Self {
        Self { url, scroll_y: 0 }
    }

    pub fn scroll_down_by(&mut self, delta_y: i64) {
        self.scroll_y = self.scroll_y.saturating_add(delta_y);
    }

    pub fn scroll_up_by(&mut self, delta_y: i64) {
        self.scroll_y = self.scroll_y.saturating_sub(delta_y).max(0);
    }
}

#[derive(Debug, Clone, Default)]
pub struct ClickOutcome {
    pub editable: bool,
    pub select: bool,
    /// Chromium accepted a native click and may complete focus after this
    /// protocol response. The terminal should keep page input ready without
    /// waiting for an unsafe synchronous DOM query.
    pub input_pending: bool,
    pub iframe: bool,
    pub suggestion: bool,
    pub cdp_fallback: bool,
    pub target_tag: Option<String>,
    pub active_tag: Option<String>,
    pub active_editable: bool,
    pub opened_popup_tabs: usize,
    pub navigation_started: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkHintOutcome {
    pub opened_popup_tabs: usize,
    pub active_index: usize,
    pub tab_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HoverOutcome {
    pub tag: Option<String>,
    pub href: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTabOutcome {
    Closed { active_index: usize },
    KeptLast { active_index: usize },
}

// Parses the input-state response emitted by the CEF host. Chromium applies
// native click focus asynchronously, so `pending` keeps page input ready
// without asking the renderer for an unsafe synchronous DOM snapshot.
fn focus_state(fields: &[String]) -> Result<(bool, bool, bool, Option<String>)> {
    if fields.get(1).is_none_or(|field| field != "ok") {
        bail!("unexpected CEF focus response")
    }
    let state = fields
        .get(2)
        .map(String::as_str)
        .context("CEF focus response is missing its state")?;
    let tag = fields.get(3).filter(|tag| !tag.is_empty()).cloned();
    match state {
        "editable" => Ok((true, false, false, tag)),
        "select" => Ok((false, true, false, tag)),
        "pending" => Ok((false, false, true, tag)),
        "other" => Ok((false, false, false, tag)),
        _ => bail!("unexpected CEF focus state {state:?}"),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabInfo {
    pub active_index: usize,
    pub labels: Vec<String>,
    pub active_url: Option<String>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_loading: bool,
}

pub struct BrowserClient {
    protocol: Arc<Mutex<CefProtocol>>,
    fixed_viewport: bool,
    terminal_cell_pixels: Option<TerminalCellPixels>,
    low_resource_viewport: bool,
    base_viewport: Mutex<BrowserViewport>,
    zoom_percent: Mutex<u16>,
}

struct CefProtocol {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    stdout: BufReader<ChildStdout>,
    next_request_id: u64,
    closed: bool,
}

impl CefProtocol {
    fn request(&mut self, command: &str, payload: Option<&str>) -> Result<Vec<String>> {
        if self.closed {
            bail!("CEF host has already exited");
        }
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        let request_id = self.next_request_id.to_string();
        let stdin = self
            .stdin
            .as_mut()
            .context("CEF host stdin is already closed")?;
        stdin
            .write_all(request_id.as_bytes())
            .context("write CEF protocol request id")?;
        stdin
            .write_all(b"\t")
            .context("write CEF protocol separator")?;
        stdin
            .write_all(command.as_bytes())
            .context("write CEF protocol command")?;
        if let Some(payload) = payload {
            stdin
                .write_all(b"\t")
                .context("write CEF protocol payload separator")?;
            stdin
                .write_all(payload.as_bytes())
                .context("write CEF protocol payload")?;
        }
        stdin
            .write_all(b"\n")
            .context("finish CEF protocol request")?;
        stdin.flush().context("flush CEF protocol request")?;

        loop {
            let mut line = String::new();
            let count = self
                .stdout
                .read_line(&mut line)
                .context("read CEF protocol response")?;
            if count == 0 {
                self.closed = true;
                let status = self.child.try_wait().ok().flatten();
                bail!("CEF host closed its protocol stream (status {status:?})");
            }
            let fields = line
                .trim_end_matches(['\n', '\r'])
                .split('\t')
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>();
            if fields.first() == Some(&request_id) {
                return Ok(fields);
            }
        }
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        let _ = self.request("quit", None);
        // Closing the writer wakes the host's line reader even if its CEF UI
        // callback is in the middle of teardown. Without this, a clean
        // --capture-only run can leave a Chromium sidecar behind indefinitely.
        self.stdin.take();
        self.closed = true;
        for _ in 0..20 {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        // A child that ignored `quit` must never keep a terminal in raw mode
        // or retain the CEF profile lock for the next launch. This target is
        // precisely the host process started by this BrowserClient.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for BrowserClient {
    fn drop(&mut self) {
        if Arc::strong_count(&self.protocol) != 1 {
            return;
        }
        if let Ok(mut protocol) = self.protocol.lock() {
            protocol.close();
        }
    }
}

impl BrowserClient {
    pub async fn launch(
        size: RenderSize,
        options: BrowserOptions,
        initial_url: Url,
    ) -> Result<Self> {
        let viewport = browser_viewport(
            size,
            options.viewport,
            options.terminal_cell_pixels,
            options.low_resource_viewport,
        );
        let debug = options.debug;
        let protocol = task::spawn_blocking(move || {
            let host = locate_cef_host()?;
            let runtime_dir = host.parent().context("locate CEF host runtime directory")?;
            let cache_path = cef_session_cache_path()?;
            let mut child = Command::new(&host)
                .current_dir(runtime_dir)
                .arg("--serve-stdio")
                .arg("--url")
                .arg(initial_url.as_str())
                .arg("--width")
                .arg(viewport.width.to_string())
                .arg("--height")
                .arg(viewport.height.to_string())
                .arg("--cache-path")
                .arg(&cache_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .with_context(|| format!("start CEF host {}", host.display()))?;
            let stdin = child.stdin.take().context("open CEF host stdin")?;
            let stdout = child.stdout.take().context("open CEF host stdout")?;
            let stderr = child.stderr.take().context("open CEF host stderr")?;
            drain_stderr(stderr, debug);
            let mut protocol = CefProtocol {
                child,
                stdin: Some(BufWriter::new(stdin)),
                stdout: BufReader::new(stdout),
                next_request_id: 0,
                closed: false,
            };
            let mut ready = String::new();
            let count = protocol
                .stdout
                .read_line(&mut ready)
                .context("wait for CEF host readiness")?;
            if count == 0 {
                let status = protocol.child.try_wait().ok().flatten();
                bail!("CEF host exited before readiness (status {status:?})");
            }
            let fields = ready
                .trim_end_matches(['\n', '\r'])
                .split('\t')
                .collect::<Vec<_>>();
            if fields.len() != 5
                || fields[0] != "0"
                || fields[1] != "ready"
                || fields[2] != PROTOCOL_VERSION
            {
                protocol.close();
                bail!("unexpected CEF host readiness response: {ready:?}");
            }
            let ready_width = fields[3]
                .parse::<u32>()
                .context("parse CEF readiness width")?;
            let ready_height = fields[4]
                .parse::<u32>()
                .context("parse CEF readiness height")?;
            if ready_width != viewport.width || ready_height != viewport.height {
                protocol.close();
                bail!(
                    "CEF host reported {ready_width}x{ready_height}, expected {}x{}",
                    viewport.width,
                    viewport.height
                );
            }
            wait_for_first_frame(&mut protocol)?;
            Ok(protocol)
        })
        .await
        .context("join CEF host startup task")??;

        Ok(Self {
            protocol: Arc::new(Mutex::new(protocol)),
            fixed_viewport: options.viewport.is_some(),
            terminal_cell_pixels: options.terminal_cell_pixels,
            low_resource_viewport: options.low_resource_viewport,
            base_viewport: Mutex::new(viewport),
            zoom_percent: Mutex::new(100),
        })
    }

    pub async fn shutdown(self) -> Result<()> {
        let protocol = self.protocol.clone();
        task::spawn_blocking(move || {
            let mut protocol = protocol
                .lock()
                .map_err(|_| anyhow::anyhow!("CEF protocol lock is unavailable"))?;
            protocol.close();
            Ok(())
        })
        .await
        .context("join CEF host shutdown task")?
    }

    pub async fn navigate(&self, url: Url) -> Result<()> {
        self.request_ok("navigate", Some(url.as_str())).await
    }

    pub async fn new_tab(&self, url: Url) -> Result<usize> {
        // The first CEF adapter intentionally owns one Chromium WebContents.
        // Retaining navigation here keeps the existing toolbar usable while
        // multi-WebContents tab lifecycle support is added to the sidecar.
        self.navigate(url).await?;
        Ok(0)
    }

    pub async fn close_tab(&self) -> Result<CloseTabOutcome> {
        Ok(CloseTabOutcome::KeptLast { active_index: 0 })
    }

    pub async fn next_tab(&self) -> Result<usize> {
        Ok(0)
    }

    pub async fn previous_tab(&self) -> Result<usize> {
        Ok(0)
    }

    pub async fn tab_info(&self) -> Result<TabInfo> {
        let fields = self.request("state", None).await?;
        if fields.len() != 6 || fields[1] != "state" {
            bail!("unexpected CEF state response")
        }
        let url = fields[2].clone();
        Ok(TabInfo {
            active_index: 0,
            labels: vec![tab_label(&url)],
            active_url: Some(url),
            can_go_back: fields[3] == "1",
            can_go_forward: fields[4] == "1",
            is_loading: fields[5] == "1",
        })
    }

    pub async fn select_tab(&self, index: usize) -> Result<usize> {
        if index != 0 {
            bail!("the CEF engine currently has one terminal tab")
        }
        Ok(0)
    }

    pub async fn reload(&self) -> Result<()> {
        self.request_ok("reload", None).await
    }

    pub async fn go_back(&self) -> Result<()> {
        self.request_ok("back", None).await
    }

    pub async fn go_forward(&self) -> Result<()> {
        self.request_ok("forward", None).await
    }

    pub async fn screenshot(&self, _size: RenderSize) -> Result<DynamicImage> {
        let fields = self.request("screenshot", None).await?;
        if fields.len() != 6 || fields[1] != "frame" || fields[4] != "bgra" {
            bail!("unexpected CEF screenshot response")
        }
        let width = fields[2].parse::<u32>().context("parse CEF frame width")?;
        let height = fields[3].parse::<u32>().context("parse CEF frame height")?;
        let mut bgra = STANDARD
            .decode(&fields[5])
            .context("decode CEF frame base64")?;
        let expected = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(4))
            .context("CEF frame dimensions overflow")?;
        if bgra.len() != expected {
            bail!(
                "CEF frame length {} does not match {width}x{height}",
                bgra.len()
            )
        }
        let (pixels, []) = bgra.as_chunks_mut::<4>() else {
            bail!("CEF frame does not contain complete BGRA pixels")
        };
        for pixel in pixels {
            pixel.swap(0, 2);
            // CEF's Linux OSR buffer may retain transparent alpha even for a
            // correctly painted opaque page. Terminal encoders require the
            // colour channels, so make the browser frame explicitly opaque.
            pixel[3] = 255;
        }
        let image = RgbaImage::from_raw(width, height, bgra)
            .context("construct RGBA image from CEF frame")?;
        Ok(DynamicImage::ImageRgba8(image))
    }

    pub async fn manual_verification_required(&self) -> Result<bool> {
        // Chromium displays site verification normally. Distinguishing every
        // provider needs DOM/devtools integration and must not make a failed
        // classification disconnect a working browser.
        Ok(false)
    }

    pub async fn scroll_by(&self, delta_y: i64) -> Result<()> {
        self.request_ok("scroll", Some(&delta_y.to_string())).await
    }

    pub async fn type_text(&self, text: String) -> Result<()> {
        if text.contains(['\t', '\n', '\r']) {
            bail!("CEF protocol text cannot contain tabs or line breaks")
        }
        self.request_ok("text", Some(&text)).await
    }

    pub async fn focus_first_editable(&self) -> Result<bool> {
        let fields = self.request("focus", None).await?;
        let (editable, _, _, _) = focus_state(&fields)?;
        Ok(editable)
    }

    pub async fn blur_active_element(&self) -> Result<()> {
        self.request_ok("blur", None).await
    }

    pub async fn press_key_with_modifiers(
        &self,
        key: String,
        modifiers: BrowserModifiers,
    ) -> Result<()> {
        if key.contains('\t') {
            bail!("CEF protocol key cannot contain a tab")
        }
        let modifier_bits = cef_modifier_bits(modifiers);
        self.request_ok("key", Some(&format!("{key}\t{modifier_bits}")))
            .await
    }

    pub async fn click_js(&self, column: u16, row: u16, size: RenderSize) -> Result<ClickOutcome> {
        let (x, y) = self.viewport_point(column, row, size)?;
        let fields = self.request("click", Some(&format!("{x}\t{y}"))).await?;
        let (editable, select, input_pending, active_tag) = focus_state(&fields)?;
        Ok(ClickOutcome {
            editable,
            select,
            input_pending,
            // CEF gives the focused node after its native click dispatch. It
            // cannot safely report an independent hit-test target from the
            // browser process, so expose the focused tag for both diagnostics
            // fields rather than claiming that the old CDP fallback ran.
            target_tag: active_tag.clone(),
            active_tag,
            active_editable: editable,
            ..ClickOutcome::default()
        })
    }

    pub async fn hover(&self, column: u16, row: u16, size: RenderSize) -> Result<HoverOutcome> {
        let (x, y) = self.viewport_point(column, row, size)?;
        self.request_ok("move", Some(&format!("{x}\t{y}"))).await?;
        Ok(HoverOutcome::default())
    }

    pub async fn current_url(&self) -> Result<String> {
        let fields = self.request("url", None).await?;
        fields
            .get(2)
            .filter(|_| fields.get(1).is_some_and(|field| field == "url"))
            .cloned()
            .context("unexpected CEF URL response")
    }

    pub async fn show_link_hints(&self) -> Result<usize> {
        Ok(0)
    }

    pub async fn activate_link_hint(&self, _hint: usize) -> Result<LinkHintOutcome> {
        Ok(LinkHintOutcome {
            opened_popup_tabs: 0,
            active_index: 0,
            tab_count: 1,
        })
    }

    pub async fn resize(&self, size: RenderSize) -> Result<()> {
        if self.fixed_viewport {
            return Ok(());
        }
        let viewport = self.viewport_for_size(size)?;
        self.request_ok(
            "resize",
            Some(&format!("{}\t{}", viewport.width, viewport.height)),
        )
        .await
    }

    pub async fn set_zoom(&self, size: RenderSize, requested_percent: u16) -> Result<u16> {
        let percent = requested_percent.clamp(MIN_BROWSER_ZOOM_PERCENT, MAX_BROWSER_ZOOM_PERCENT);
        let previous = {
            let mut zoom = self
                .zoom_percent
                .lock()
                .map_err(|_| anyhow::anyhow!("CEF zoom state is unavailable"))?;
            let previous = *zoom;
            *zoom = percent;
            previous
        };
        let viewport = self.viewport_for_size(size)?;
        if let Err(error) = self
            .request_ok(
                "resize",
                Some(&format!("{}\t{}", viewport.width, viewport.height)),
            )
            .await
        {
            if let Ok(mut zoom) = self.zoom_percent.lock() {
                *zoom = previous;
            }
            return Err(error);
        }
        Ok(percent)
    }

    async fn request_ok(&self, command: &'static str, payload: Option<&str>) -> Result<()> {
        let fields = self.request(command, payload).await?;
        if fields.get(1).is_some_and(|field| field == "ok") {
            Ok(())
        } else {
            let detail = fields.get(2).map_or("unknown CEF error", String::as_str);
            bail!("CEF {command} failed: {detail}")
        }
    }

    async fn request(&self, command: &'static str, payload: Option<&str>) -> Result<Vec<String>> {
        let command = command.to_owned();
        let payload = payload.map(ToOwned::to_owned);
        let protocol = self.protocol.clone();
        task::spawn_blocking(move || {
            let mut protocol = protocol
                .lock()
                .map_err(|_| anyhow::anyhow!("CEF protocol lock is unavailable"))?;
            let fields = protocol.request(&command, payload.as_deref())?;
            if fields.get(1).is_some_and(|field| field == "error") {
                let detail = fields.get(2).map_or("unknown CEF error", String::as_str);
                bail!("CEF {command} failed: {detail}")
            }
            Ok(fields)
        })
        .await
        .context("join CEF protocol request task")?
    }

    fn viewport_for_size(&self, size: RenderSize) -> Result<BrowserViewport> {
        let mut base = self
            .base_viewport
            .lock()
            .map_err(|_| anyhow::anyhow!("CEF viewport state is unavailable"))?;
        if !self.fixed_viewport {
            *base = browser_viewport(
                size,
                None,
                self.terminal_cell_pixels,
                self.low_resource_viewport,
            );
        }
        let zoom = *self
            .zoom_percent
            .lock()
            .map_err(|_| anyhow::anyhow!("CEF zoom state is unavailable"))?;
        Ok(scale_browser_viewport(*base, zoom))
    }

    fn viewport_point(&self, column: u16, row: u16, size: RenderSize) -> Result<(u32, u32)> {
        let viewport = self.viewport_for_size(size)?;
        let x = ((f32::from(column) + 0.5) / f32::from(size.columns.max(1)) * viewport.width as f32)
            .floor()
            .clamp(0.0, viewport.width.saturating_sub(1) as f32) as u32;
        let y = ((f32::from(row) + 0.5) / f32::from(size.rows.max(1)) * viewport.height as f32)
            .floor()
            .clamp(0.0, viewport.height.saturating_sub(1) as f32) as u32;
        Ok((x, y))
    }
}

fn cef_modifier_bits(modifiers: BrowserModifiers) -> u8 {
    u8::from(modifiers.shift)
        | (u8::from(modifiers.control) << 1)
        | (u8::from(modifiers.alt) << 2)
        | (u8::from(modifiers.meta) << 3)
}

fn wait_for_first_frame(protocol: &mut CefProtocol) -> Result<()> {
    // `ready` means CEF created its WebContents, not that Chromium has painted
    // the requested document. Waiting here makes --capture-only deterministic
    // and prevents the terminal UI from publishing a transient about:blank
    // or "no frame is available yet" error as its first state.
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let response = protocol.request("screenshot", None)?;
        if response.get(1).is_some_and(|field| field == "frame") {
            return Ok(());
        }
        let waiting_for_paint = response.get(1).is_some_and(|field| field == "error")
            && response
                .get(2)
                .is_some_and(|detail| detail == "no frame is available yet");
        if !waiting_for_paint {
            bail!("unexpected CEF startup frame response: {response:?}")
        }
        if Instant::now() >= deadline {
            bail!("CEF host did not paint its first frame within 12 seconds")
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn browser_viewport(
    size: RenderSize,
    explicit: Option<BrowserViewport>,
    terminal_cell_pixels: Option<TerminalCellPixels>,
    low_resource_viewport: bool,
) -> BrowserViewport {
    if let Some(viewport) = explicit {
        return viewport;
    }
    if let Some(pixels) = terminal_cell_pixels {
        return BrowserViewport {
            width: u32::from(size.columns.max(1)) * pixels.width,
            height: u32::from(size.rows.max(1)) * pixels.height,
        };
    }
    if low_resource_viewport {
        return BrowserViewport {
            width: LOW_RESOURCE_BROWSER_VIEWPORT_WIDTH,
            height: LOW_RESOURCE_BROWSER_VIEWPORT_HEIGHT,
        };
    }
    BrowserViewport {
        width: size.image_width().max(DEFAULT_BROWSER_VIEWPORT_WIDTH),
        height: size.image_height().max(DEFAULT_BROWSER_VIEWPORT_HEIGHT),
    }
}

fn scale_browser_viewport(viewport: BrowserViewport, zoom_percent: u16) -> BrowserViewport {
    let zoom = u32::from(zoom_percent.clamp(MIN_BROWSER_ZOOM_PERCENT, MAX_BROWSER_ZOOM_PERCENT));
    BrowserViewport {
        width: (viewport.width.saturating_mul(100) / zoom).max(160),
        height: (viewport.height.saturating_mul(100) / zoom).max(90),
    }
}

fn locate_cef_host() -> Result<PathBuf> {
    if let Some(value) = env::var_os("FPASOBROWSER_CEF_HOST") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Ok(path);
        }
        bail!("FPASOBROWSER_CEF_HOST is not a file: {}", path.display());
    }
    let executable_name = if cfg!(windows) {
        "fpasobrowser-cef-host.exe"
    } else {
        "fpasobrowser-cef-host"
    };
    let executable = env::current_exe().context("locate fpasobrowser executable")?;
    let executable_dir = executable
        .parent()
        .context("locate fpasobrowser executable directory")?;
    let candidates = [
        executable_dir.join(executable_name),
        executable_dir.join("cef").join(executable_name),
        env::current_dir()
            .context("locate current directory")?
            .join("target/cef-host/bin")
            .join(executable_name),
    ];
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .with_context(|| {
            format!(
                "CEF host was not found; set FPASOBROWSER_CEF_HOST or run scripts/test-cef-host.sh (looked beside {})",
                executable.display()
            )
        })
}

fn cef_cache_path() -> Result<PathBuf> {
    if let Some(value) = env::var_os("FPASOBROWSER_CEF_CACHE") {
        return Ok(PathBuf::from(value));
    }
    #[cfg(target_os = "windows")]
    if let Some(value) = env::var_os("LOCALAPPDATA") {
        return Ok(PathBuf::from(value).join("fpasobrowser").join("cef-cache"));
    }
    #[cfg(not(target_os = "windows"))]
    if let Some(value) = env::var_os("XDG_CACHE_HOME") {
        return Ok(PathBuf::from(value).join("fpasobrowser").join("cef-cache"));
    }
    let home = env::var_os("HOME").map(PathBuf::from);
    if let Some(home) = home {
        return Ok(home.join(".cache").join("fpasobrowser").join("cef-cache"));
    }
    Ok(env::temp_dir().join("fpasobrowser-cef-cache"))
}

// Chromium permits only one process per profile directory. A terminal browser
// can briefly overlap a crashed sidecar and its recovery replacement, so a
// shared profile turns a recoverable disconnect into Chromium's "Opening in
// existing browser session" message. Treat the configured CEF cache path as a
// parent and give every host launch an owned session profile instead.
fn cef_session_cache_path() -> Result<PathBuf> {
    let root = cef_cache_path()?;
    create_cef_session_cache_path(&root)
}

fn create_cef_session_cache_path(root: &Path) -> Result<PathBuf> {
    fs::create_dir_all(&root)
        .with_context(|| format!("create CEF cache root {}", root.display()))?;
    prune_expired_cef_session_caches(&root);

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("read current time for CEF cache session")?
        .as_nanos();
    let process_id = std::process::id();
    for attempt in 0..64_u8 {
        let candidate = root.join(format!(
            "{CEF_SESSION_CACHE_PREFIX}{process_id}-{timestamp}-{attempt}"
        ));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("create isolated CEF cache session {}", candidate.display())
                });
            }
        }
    }
    bail!(
        "could not allocate an isolated CEF cache session in {}",
        root.display()
    )
}

fn prune_expired_cef_session_caches(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir()
            || !entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(CEF_SESSION_CACHE_PREFIX))
        {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|metadata| metadata.modified()) else {
            continue;
        };
        if modified
            .elapsed()
            .is_ok_and(|age| age > CEF_SESSION_CACHE_MAX_AGE)
        {
            // Session directories are owned by fpasobrowser. Cleanup is
            // best-effort only: an active or externally inspected directory
            // remains usable and a later launch will retry it.
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn drain_stderr(stderr: ChildStderr, debug: bool) {
    std::thread::Builder::new()
        .name("fpasobrowser-cef-stderr".to_owned())
        .spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if debug && should_print_cef_stderr(&line) {
                    eprintln!("fpasobrowser CEF: {line}");
                }
            }
        })
        .ok();
}

/// Chromium emits this advisory repeatedly when no usable GPU is available.
/// CEF continues to render through its configured ANGLE/SwiftShader path, and
/// opting into Chromium's alternative `--enable-unsafe-swiftshader` flag only
/// to silence it would weaken the security posture for untrusted pages.
///
/// Keep other host stderr visible with `--debug`, especially crashes and
/// protocol failures, while avoiding terminal-image corruption caused by this
/// known, non-fatal line being written over a Kitty frame.
fn should_print_cef_stderr(line: &str) -> bool {
    const NON_FATAL_REMOTE_RENDERING_NOTICES: &[&str] = &[
        // Chromium 154's WebGL fallback advisory. Do not enable its unsafe
        // alternative merely to make this line disappear.
        "Automatic fallback to software WebGL has been deprecated",
        // WebGPU capability reduction while the software adapter is active.
        "maxDynamicUniformBuffersPerPipelineLayout artificially reduced",
        "maxDynamicStorageBuffersPerPipelineLayout artificially reduced",
        // On-device model support is unrelated to normal web rendering. It
        // has no GPU adapter in remote/container sessions and retries its
        // optional model backend noisily.
        "services/on_device_model/gpu_blocklist.cc",
        "services/on_device_model/public/cpp/service_client.cc",
    ];
    !NON_FATAL_REMOTE_RENDERING_NOTICES
        .iter()
        .any(|notice| line.contains(notice))
}

fn tab_label(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(ToOwned::to_owned))
        .or_else(|| {
            Path::new(url)
                .file_name()
                .and_then(|name| name.to_str())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| String::from("CEF"))
}

#[cfg(test)]
mod tests {
    use super::{
        cef_modifier_bits, create_cef_session_cache_path, focus_state, scale_browser_viewport,
        should_print_cef_stderr, BrowserViewport,
    };
    use crate::input::BrowserModifiers;
    use std::{
        env, fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn focus_state_preserves_editable_and_select_modes() {
        let editable = vec![
            String::from("7"),
            String::from("ok"),
            String::from("editable"),
            String::from("textarea"),
        ];
        assert_eq!(
            focus_state(&editable).expect("editable focus response"),
            (true, false, false, Some(String::from("textarea")))
        );

        let select = vec![
            String::from("8"),
            String::from("ok"),
            String::from("select"),
            String::from("select"),
        ];
        assert_eq!(
            focus_state(&select).expect("select focus response"),
            (false, true, false, Some(String::from("select")))
        );
    }

    #[test]
    fn focus_state_preserves_pending_native_click_mode() {
        let pending = vec![
            String::from("9"),
            String::from("ok"),
            String::from("pending"),
            String::new(),
        ];
        assert_eq!(
            focus_state(&pending).expect("pending focus response"),
            (false, false, true, None)
        );
    }

    #[test]
    fn focus_state_rejects_unknown_host_protocols() {
        let unknown = vec![
            String::from("10"),
            String::from("ok"),
            String::from("legacy"),
        ];
        assert!(focus_state(&unknown).is_err());
    }

    #[test]
    fn cef_protocol_preserves_shift_for_reverse_tab_navigation() {
        assert_eq!(
            cef_modifier_bits(BrowserModifiers {
                shift: true,
                ..BrowserModifiers::default()
            }),
            1
        );
    }

    #[test]
    fn suppresses_only_the_known_nonfatal_software_webgl_advisory() {
        assert!(!should_print_cef_stderr(
            "Automatic fallback to software WebGL has been deprecated. Please use the --enable-unsafe-swiftshader flag to opt in to lower security guarantees for trusted content."
        ));
        assert!(should_print_cef_stderr(
            "*** stack smashing detected ***: terminated"
        ));
    }

    #[test]
    fn suppresses_only_remote_rendering_notices_from_debug_stderr() {
        assert!(!should_print_cef_stderr(
            "Warning: maxDynamicUniformBuffersPerPipelineLayout artificially reduced from 1000000 to 16"
        ));
        assert!(!should_print_cef_stderr(
            "ERROR:services/on_device_model/gpu_blocklist.cc:120 Unable to get gpu adapter"
        ));
        assert!(!should_print_cef_stderr(
            "ERROR:services/on_device_model/public/cpp/service_client.cc:37 Unexpected on device model service disconnect"
        ));
        assert!(should_print_cef_stderr(
            "ERROR:gpu/command_buffer/service/gles2_cmd_decoder_passthrough.cc:1210 unexpected renderer failure"
        ));
    }

    #[test]
    fn fpasoterm_fifty_percent_preset_is_not_clamped() {
        assert_eq!(
            scale_browser_viewport(
                BrowserViewport {
                    width: 960,
                    height: 540,
                },
                50,
            ),
            BrowserViewport {
                width: 1920,
                height: 1080,
            }
        );
    }

    #[test]
    fn cef_sessions_never_share_a_profile_directory() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after Unix epoch")
            .as_nanos();
        let root = env::temp_dir().join(format!("fpasobrowser-cef-session-test-{unique}"));
        let first = create_cef_session_cache_path(&root).expect("first session profile");
        let second = create_cef_session_cache_path(&root).expect("second session profile");
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(root.as_path()));
        assert_eq!(second.parent(), Some(root.as_path()));
        fs::remove_dir_all(root).expect("remove owned CEF session test root");
    }
}
