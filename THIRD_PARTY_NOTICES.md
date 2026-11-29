# Third-party notices

fpasobrowser distributes a Rust terminal client and a matching Chromium
Embedded Framework (CEF) runtime. Keep this file, `LICENSE`, `Cargo.lock`, the
generated `THIRD_PARTY_LICENSES/` directory, and the CEF notice files together
when redistributing an official binary archive.

## Rust crates

`Cargo.lock` is the exact dependency inventory. `scripts/collect-third-party-
licenses.sh` copies license, notice, copyright, and manifest material from the
crate sources used for each platform build into `THIRD_PARTY_LICENSES/`.

## Chromium Embedded Framework

CEF is BSD-licensed and its binary distribution includes Chromium and other
third-party components. Every fpasobrowser archive packages the version-matched
CEF runtime under `cef/`, including:

- `CEF_LICENSE.txt` (the CEF license), and
- `CEF_CREDITS.html` (Chromium and bundled-component credits).

The runtime must be staged only with `scripts/stage-cef-runtime.sh` or
`scripts/stage-cef-runtime.ps1`. Do not mix the host executable, `libcef`,
resources, or notice files from different CEF SDK versions.

## Release redistribution checklist

Each binary archive contains `LICENSE`, `Cargo.lock`, this file,
`THIRD_PARTY_LICENSES/`, and the complete matching `cef/` runtime directory.
The source archive contains the Rust and C++ host source plus the CEF staging
scripts, but not the downloaded SDK archive itself. Downloaded CEF SDKs are
verified against the publisher's SHA-1 sidecar before use.
