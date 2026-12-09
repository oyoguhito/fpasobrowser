# Testing

Run the native CEF smoke test on Linux:

```sh
bash scripts/test-cef-host.sh
```

It verifies the SDK checksum path, CMake build, runtime staging, document load,
and a non-blank off-screen frame.

Run Rust formatting, renderer tests, and a CEF feature check:

```sh
cargo fmt --check
cargo test --locked --no-default-features --lib --tests
cargo check --locked
```

Verify the complete Rust-to-CEF image path without a terminal UI:

```sh
FPASOBROWSER_CEF_HOST="$PWD/target/cef-host/bin/fpasobrowser-cef-host" \
  cargo run -- --capture-only --dump-screenshot frame.png "file://$PWD/examples/interaction.html"
```

## Recovering an interrupted source CEF build

The first `bin/fpasobrowser` run downloads a CEF SDK archive, fetches its
40-byte SHA-1 file, verifies the archive, extracts it, then builds and stages
the CEF host. A progress display that ends after a `100 40` download therefore
means that the checksum file was downloaded; it is not the CEF archive itself.
Extraction can take several minutes on ChromeOS or small ARM machines and
does not normally print a per-file progress bar.

Use the low-resource build command when the machine is busy:

```sh
CARGO_BUILD_JOBS=1 nice -n 15 bin/fpasobrowser --build
```

The source launcher builds the CEF host with one job by default. Set
`FPASOBROWSER_CEF_BUILD_JOBS=2` (or a larger positive integer) only when the
machine has spare CPU and memory. `bin/fpasobrowser --doctor` reports whether
the staged host is ready.

If a build is interrupted after the archive download, rerun the same command.
The launcher verifies and reuses a complete temporary archive against the
official SHA-1 instead of downloading it again. It reports these phases:
`checksum download`, `verify`, `extract`, and `validate`. Do not delete the
temporary `.cef_binary_*.tar.bz2.*` archive before retrying. Once a build has
completed, an old `.cef-sdk.*` directory is only an interrupted extraction;
inspect that exact directory and confirm that no `fpasobrowser`, `tar`, or
`bzip2` process is running before removing it to reclaim disk space.

If there is no active extraction process and a retry does not print
`reusing verified interrupted CEF archive`, keep the terminal output and run
`bin/fpasobrowser --doctor`; include both in a bug report.

## Recovering a disconnected embedded browser

When the recovery view reports `browser disconnected`, press `r` once. Current
builds launch the replacement host with a private profile under the CEF cache
root, so it cannot conflict with a sidecar that is still shutting down. If the
diagnostic view instead reports `unexpected CEF host readiness response:
"Opening in existing browser session."`, rebuild from this revision before
retrying; that message identifies an older shared-profile launcher. Do not
delete a cache directory while a `fpasobrowser-cef-host` process is running.
