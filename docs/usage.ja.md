# usage

```sh
fpasobrowser [OPTIONS] [URL]
```

`--backend kitty`はKitty Graphics、`--backend half-block`はportable truecolor cell、
`--backend sixel`はSIXELを使用します。`--capture-only`と`--dump-screenshot PATH`は
Chromium frameを1枚保存して終了します。`--debug`はhost diagnosticsをstderrへ出力し、
`--debug-overlay`はterminal内operation timelineを表示します。

source checkoutではUnixは`bin/fpasobrowser`、Windowsは`fpasobrowser.cmd`を使います。
どちらも必要なCEF sidecarをbuild・stageします。
