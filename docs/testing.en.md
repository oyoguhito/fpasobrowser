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
