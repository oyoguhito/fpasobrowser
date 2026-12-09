# fpasobrowser

[English README](README.md)

`fpasobrowser` は [Chromium Embedded Framework (CEF)](https://bitbucket.org/chromiumembedded/cef/)
を使用する terminal web viewer です。実browserの画面をoff-screenで描画し、Kitty
Graphics、SIXEL、またはportableなANSI truecolor half-blockでterminalへ表示します。

text browserではありません。Rust製terminal clientとnative CEF hostを別processにし、
ChromiumのUI/renderer lifecycleとterminalのraw mode・input・画像転送を安全に分離しています。

## 必要なもの

- `fpasobrowser` と同じversionのCEF runtime
- 高解像度の`kitty` backendにはKitty Graphics対応terminal。非対応時は`half-block`
  backendを使用できます。
- source buildにはRust stable、CMake、C++ compiler、curl、tar、bzip2

初回source buildはplatformに対応する固定versionのCEF SDKをdownloadするため、数GiBの
disk spaceが必要です。SDK archiveはchecksumを検証し、repositoryへは保存しません。

## release archiveの起動

`cef/` directoryを含むarchive全体を展開したまま起動してください。

```sh
./fpasobrowser https://example.com/
```

WindowsではPowerShellまたは`cmd.exe`で実行できます。

```powershell
.\fpasobrowser.cmd https://example.com/
```

`--doctor`でChromium/CEF runtimeとshared libraryの状態を確認できます。

## sourceからbuildする

Linux / macOS:

```sh
./install.sh
./bin/fpasobrowser https://example.com/
```

Windows:

```powershell
.\install.cmd
.\fpasobrowser.cmd https://example.com/
```

source launcherはRust binaryとCEF hostのどちらかが更新された場合にbuildし直します。
`--build`はUIを起動せずbuild、`--rebuild`は強制更新、`--doctor`はnative前提条件を確認します。
Git worktreeでは、globalに`CARGO_TARGET_DIR`が設定されていても各worktreeの`target/`を
使用します。`--rebuild`はそのworktreeの生成済みCEF host cacheとRust package outputだけを
resetし、checksum検証済みCEF SDK downloadは維持します。worktreeごとの別のbuild directoryを
明示する必要がある場合だけ`FPASOBROWSER_BUILD_DIR`を設定してください。

LinuxでCEF hostだけを確認するには次を実行します。

```sh
bash scripts/test-cef-host.sh
FPASOBROWSER_CEF_HOST="$PWD/target/cef-host/bin/fpasobrowser-cef-host" \
  cargo run -- --backend kitty "file://$PWD/examples/interaction.html"
```

## backend

```sh
fpasobrowser --backend kitty https://example.com/
fpasobrowser --backend half-block https://example.com/
fpasobrowser --backend sixel --sixel-cell-size 8x17 https://example.com/
```

既定ではfpasotermがgraphics bridgeをadvertiseしている場合はKitty Graphicsを選択し、
それ以外はhalf-blockを選択します。`--backend kitty`を明示したterminalがprotocolを
実装していない場合は、`--backend half-block`を使用してください。

## 操作

- `q`または`Ctrl+Q`: 終了
- `g`: URL入力、`r`: reload、`b`/`[`と`F`/`]`: 戻る/進む
- `i`またはpage click: page input mode。cyanの`[INPUT ON]` activity rowがpage textを
  echoせずkey forwarding中であることを示す。`Esc`: browser controlへ戻る
- `j`/`k`または矢印: scroll、`Tab`/`Shift+Tab`: page focus移動、`Enter`: 実行
- mouse click / move / wheelはChromiumへ転送
- `d`: terminal diagnostics、`C`: redacted support reportをcopy

## runtimeと配布

CEFのnotice fileは配布物の一部です。official archiveにはmatching `cef/` directory、
`CEF_LICENSE.txt`、`CEF_CREDITS.html`、Rust crate notices、LICENSEを含めます。詳細は
[engine/cef/README.md](engine/cef/README.md)と
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)を確認してください。

## 現在の制限

CEF sidecarは現在1つのterminal browser surfaceを扱います。multi-tab/popup lifecycle、
numbered link hint、hover target metadataは実装中です。navigation、scroll、click、text、
named key、screenshot、resizeとKitty/SIXEL/half-block表示はChromium pathを使用します。
