# testing

Linuxでnative CEF smoke testを実行します。

```sh
bash scripts/test-cef-host.sh
```

SDK checksum、CMake build、runtime staging、document load、non-blank off-screen frameを検証します。

Rust format、renderer test、CEF feature checkは次で実行します。

```sh
cargo fmt --check
cargo test --locked --no-default-features --lib --tests
cargo check --locked
```

terminal UIなしでRust→CEFのimage pathを確認できます。

```sh
FPASOBROWSER_CEF_HOST="$PWD/target/cef-host/bin/fpasobrowser-cef-host" \
  cargo run -- --capture-only --dump-screenshot frame.png "file://$PWD/examples/interaction.html"
```
