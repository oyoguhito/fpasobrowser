# Architecture

fpasobrowser has two processes:

1. The Rust terminal client owns terminal mode, key and mouse mapping, image
   encoding, diagnostics, and recovery UI.
2. `fpasobrowser-cef-host` owns CEF, Chromium subprocesses, browser history,
   and an off-screen browser surface.

The processes use the versioned line protocol documented in
[`engine/cef/README.md`](../engine/cef/README.md). Frames cross the boundary as
packed BGRA and become opaque RGBA images before presentation. This keeps the
Kitty, fpasoterm bridge, SIXEL, and half-block renderers independent of the
browser engine.

The host and its matching CEF `Release/` and `Resources/` runtime are staged
together under `cef/` in a binary archive. The Rust executable locates that
directory beside itself, or uses `FPASOBROWSER_CEF_HOST` for source builds.
