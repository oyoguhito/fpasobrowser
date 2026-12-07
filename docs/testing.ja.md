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

## source CEF build が中断した場合の復旧

初回の`bin/fpasobrowser`は、CEF SDK archiveのdownload、40 byteのSHA-1 fileの取得、archiveの
verify、extract、CEF hostのbuildとstageを順に実行します。そのため、`100 40` の表示で止まったように
見える場合、その40 byteはCEF archiveではなくchecksum fileです。ChromeOSや小型ARM machineではextractに
数分かかることがあり、通常はfileごとのprogressを表示しません。

machineがbusyな場合は、低負荷でbuildします。

```sh
CARGO_BUILD_JOBS=1 nice -n 15 bin/fpasobrowser --build
```

source launcherはCEF hostを既定で1 jobでbuildします。CPUとmemoryに余力がある場合だけ
`FPASOBROWSER_CEF_BUILD_JOBS=2`（またはより大きい正の整数）を設定してください。
`bin/fpasobrowser --doctor`でstage済みhostの準備状態を確認できます。

archive download後にbuildが中断した場合は、同じcommandを再実行してください。launcherはofficial SHA-1で
completeなtemporary archiveをverifyして再利用するため、再downloadは不要です。`checksum download`、
`verify`、`extract`、`validate`のphaseを表示します。retry前にtemporary
`.cef_binary_*.tar.bz2.*` archiveを削除しないでください。build成功後に残る`.cef-sdk.*` directoryは
中断したextractです。disk spaceを回収する場合は、そのexact directoryを確認し、`fpasobrowser`、`tar`、
`bzip2` processが動いていないことを確認してから削除してください。

activeなextract processがないのにretryで`reusing verified interrupted CEF archive`が表示されない場合は、
terminal outputを保持し、`bin/fpasobrowser --doctor`の結果と合わせてbug reportへ添付してください。

## 切断されたembedded browserの復旧

recovery viewに`browser disconnected`と表示された場合は、`r`を1回押してください。現在のbuildでは、
replacement hostごとにCEF cache root配下のprivate profileを使用するため、終了途中のsidecarと競合しません。
diagnostic viewに`unexpected CEF host readiness response: "Opening in existing browser session."`と表示される場合は、
shared profileを使用していた古いlauncherのため、このrevisionへrebuildしてからretryしてください。
`fpasobrowser-cef-host` processが動いている間はcache directoryを削除しないでください。
