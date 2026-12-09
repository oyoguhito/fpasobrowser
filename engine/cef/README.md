# CEF off-screen host

`fpasobrowser-cef-host` is the Chromium Embedded Framework (CEF) process that
owns Chromium's UI thread and its off-screen surface. The Rust terminal process
does not link against Chromium directly. It starts this host beside the normal
`fpasobrowser` executable and exchanges a deliberately small, versioned
line-oriented protocol with it.

Keeping Chromium in a native sidecar has three important properties:

- CEF's UI-thread and multi-process lifetime stays inside the C++ process CEF
  supports, instead of being forced through an unmaintained Rust binding.
- The Rust terminal renderer continues to accept ordinary RGBA frames, so the
  Kitty, fpasoterm, SIXEL and half-block paths stay independent of the browser
  engine.
- A stuck renderer subprocess cannot hold the terminal in raw mode. The Rust
  client can report a precise host-exit error and recover the terminal UI.

This directory intentionally contains source and build configuration only. CEF
SDK archives are large platform binaries and must **not** be committed. Fetch a
version-pinned SDK with `scripts/prepare-cef-sdk.sh`; that script checks the
publisher's SHA-1 sidecar before it exposes the SDK path to CMake.

## Build a host locally

```sh
./scripts/prepare-cef-sdk.sh
cmake -S engine/cef -B target/cef-host \
  -DCEF_ROOT="$(cat target/cef/SDK_ROOT)"
cmake --build target/cef-host --config Release
bash scripts/stage-cef-runtime.sh "$(cat target/cef/SDK_ROOT)" target/cef-host/bin
```

The SDK version is pinned in `scripts/prepare-cef-sdk.sh`. The build output
must be packaged with the matching CEF `Release/`, `Resources/`, `LICENSE.txt`,
and `CREDITS.html` files. Do not mix SDK versions: CEF requires the C++ wrapper
and `libcef` to share an API hash.

On Linux, `bash scripts/test-cef-host.sh` performs all of the above against a
local HTML fixture and checks that CEF returned a non-blank off-screen BMP
frame. The
host intentionally uses CEF's windowless compositor rather than Chromium's
separate `--headless` compositor: current Linux CEF builds can load a document
in `--headless` mode without ever delivering `CefRenderHandler::OnPaint`.
Use `--cache-path <absolute-directory>` to select an isolated Chromium profile.
The Rust client treats `FPASOBROWSER_CEF_CACHE` (or its per-user default) as a
cache *root* and creates one private `session-*` profile below it for each CEF
host launch. This prevents a recovery host from colliding with a sidecar that
is still closing after a disconnect. Expired session profiles are pruned on a
later launch.

## Native-host protocol

`fpasobrowser-cef-host --serve-stdio` exposes the first revision of the
sidecar protocol on standard input/output. Diagnostics remain on standard
error, so standard output is safe to parse. Each request is a single UTF-8
line with tab-separated fields:

```text
<request-id>\t<command>\t<payload-if-needed>\n
```

The host starts with `0\tready\tv1\t<width>\t<height>`. It currently accepts
`ping`, `screenshot`, `navigate`, `reload`, `back`, `forward`, `url`, `state`,
`focus`, `blur`, `text`, `key`, `click`, `move`, `scroll`, `resize`, and
`quit`. `focus` and `click` acknowledge immediately: Chromium completes native
focus dispatch asynchronously, and the Rust client enters its safe input-ready
mode without a direct DOM query that can crash during mouse dispatch.
Coordinates and resize dimensions are passed as two tab-separated
integers. `text` is UTF-8 without tabs or line breaks. `key` accepts a CEF/DOM
key name followed by an optional numeric modifier bitset (Ctrl=2, Alt=4,
Meta=8); current named keys are Enter, Backspace, Tab, Delete, and arrow keys.
A screenshot response is:

```text
<request-id>\tframe\t<width>\t<height>\tbgra\t<base64-pixels>\n
```

The pixels are a packed top-to-bottom BGRA buffer. The Rust adapter must make
alpha opaque while converting it to its RGBA renderer image; some correct CEF
Linux frames carry transparent alpha even when their colour channels contain a
fully rendered opaque page. This protocol is deliberately not a public plugin
API yet: it is the tested engine boundary used by the in-repository terminal
client.

## Distribution and licensing

CEF is BSD-licensed, but a usable CEF runtime also carries Chromium and other
third-party components. Each binary artifact must retain CEF's `LICENSE.txt`
and `CREDITS.html` together with the complete matching `Release/` and
`Resources/` directories. `scripts/stage-cef-runtime.sh` is the only supported
way to add those files to an fpasobrowser artifact; it checks the required
notice files before returning.

CEF is the fpasobrowser browser runtime. The Rust adapter and release pipeline
must continue to pass navigation, form-input, and terminal-frame tests on
Linux, macOS, and Windows before each release.
