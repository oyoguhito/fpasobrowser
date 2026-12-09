# fpasobrowser

[日本語 README](README.ja.md)

`fpasobrowser` is a terminal web viewer powered by Chromium through the
[Chromium Embedded Framework (CEF)](https://bitbucket.org/chromiumembedded/cef/).
It renders a real browser frame off-screen and presents it with Kitty Graphics,
SIXEL, or portable ANSI truecolor half-blocks.

It is not a text browser. The Rust terminal client and the native CEF host are
separate processes: Chromium owns its supported UI and renderer lifecycle,
while the terminal client owns raw mode, input mapping, and image transport.

## Requirements

- A matching CEF runtime staged beside `fpasobrowser`.
- Kitty Graphics-compatible terminal output for the high-resolution `kitty`
  backend. `half-block` remains the portable fallback.
- For a source build: Rust stable, CMake, a C++ compiler, curl, tar, and bzip2.

The first source build downloads a pinned CEF SDK for the current platform and
can require several gigabytes of disk space. SDK archives are checksum-verified
and are never committed to this repository.

## Run a release archive

Extract the complete archive without moving files out of its `cef/` directory:

```sh
./fpasobrowser https://example.com/
```

On Windows use either PowerShell or `cmd.exe`:

```powershell
.\fpasobrowser.cmd https://example.com/
```

`--doctor` reports the selected Chromium/CEF runtime and shared-library status.

## Build from source

Linux and macOS:

```sh
./install.sh
./bin/fpasobrowser https://example.com/
```

Windows:

```powershell
.\install.cmd
.\fpasobrowser.cmd https://example.com/
```

The source launchers rebuild both the Rust binary and CEF host when either
side changes. `--build` builds without starting the terminal UI;
`--rebuild` forces a refresh; `--doctor` checks the native prerequisites. Each
Git worktree uses its own `target/` directory even when `CARGO_TARGET_DIR` is
set globally. `--rebuild` resets only that worktree's generated CEF host cache
and Rust package output; its checksum-verified CEF SDK download is retained.
Set `FPASOBROWSER_BUILD_DIR` only when an explicit alternate per-worktree build
directory is required.

For an explicit CEF build and smoke test on Linux:

```sh
bash scripts/test-cef-host.sh
FPASOBROWSER_CEF_HOST="$PWD/target/cef-host/bin/fpasobrowser-cef-host" \
  cargo run -- --backend kitty "file://$PWD/examples/interaction.html"
```

## Backends

```sh
fpasobrowser --backend kitty https://example.com/
fpasobrowser --backend half-block https://example.com/
fpasobrowser --backend sixel --sixel-cell-size 8x17 https://example.com/
```

The default uses Kitty Graphics when fpasoterm advertises its graphics bridge;
otherwise it uses half-block. `--backend kitty` is explicit: if the terminal
does not implement the protocol, use `--backend half-block` instead.

## Controls

- `q` or `Ctrl+Q`: quit
- `g`: enter a URL; `r`: reload; `b`/`[` and `F`/`]`: back/forward
- `i` or a page click: page input mode; the cyan `[INPUT ON]` activity row
  confirms that keys are being forwarded without echoing page text; `Esc`:
  return to browser controls
- `j`/`k` or arrows: scroll; `Tab`/`Shift+Tab`: move page focus; `Enter`:
  activate the focused element
- Mouse: click, move, and wheel are forwarded to Chromium
- `d`: terminal diagnostics; `C`: copy a redacted support report

## Runtime and redistribution

CEF's notice files are part of the product. Official archives contain the
complete matching `cef/` directory, `CEF_LICENSE.txt`, `CEF_CREDITS.html`, the
Rust crate notices, and this repository's license. See
[engine/cef/README.md](engine/cef/README.md) and
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Current limitations

The CEF sidecar supports one terminal browser surface today. Multi-tab/popup
lifecycle, numbered link hints, and rich hover target metadata are being
completed. Navigation, scrolling, clicks, text, named keys, screenshots,
resize, Kitty, SIXEL, and half-block presentation use the Chromium path.
