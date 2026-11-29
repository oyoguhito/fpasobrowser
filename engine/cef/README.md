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
local HTML fixture and checks that CEF returned an off-screen BMP frame. The
host intentionally uses CEF's windowless compositor rather than Chromium's
separate `--headless` compositor: current Linux CEF builds can load a document
in `--headless` mode without ever delivering `CefRenderHandler::OnPaint`.
Use `--cache-path <absolute-directory>` to select an isolated Chromium profile;
the future Rust launcher will provide a per-user persistent path.

## Distribution and licensing

CEF is BSD-licensed, but a usable CEF runtime also carries Chromium and other
third-party components. Each binary artifact must retain CEF's `LICENSE.txt`
and `CREDITS.html` together with the complete matching `Release/` and
`Resources/` directories. `scripts/stage-cef-runtime.sh` is the only supported
way to add those files to an fpasobrowser artifact; it checks the required
notice files before returning.

The CEF host is currently an engine migration component. The Servo engine
remains the default until the host has passed the same navigation, form-input,
and terminal-frame tests on Linux, macOS, and Windows. This avoids replacing a
working release path with an unverified browser runtime.
