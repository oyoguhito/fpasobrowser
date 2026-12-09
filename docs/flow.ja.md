# runtime flow

```text
terminal input → Rust client → CEF host → Chromium
terminal renderer ← RGBA frame ← BGRA screenshot ← CEF host
```

hostはbrowser surface作成後にreadyを返します。Rust clientは最初のpainted frameを待ってから
通常のterminal loopへ入ります。screenshot requestは明示的なので、巨大なKitty/SIXEL transferを
debounceしてもbrowser inputを停止しません。

終了時はRust clientが`quit`を送信し、stdinを閉じ、短時間待機します。終了しない場合だけ自身が
起動したhost processを停止します。各起動はCEF cache root配下のprivate profile directoryを使用するため、
recovery hostが終了途中のsidecarとChromium profile lockを共有しません。これにより、profile lockによる
recovery失敗とraw terminalのhangを防ぎます。
