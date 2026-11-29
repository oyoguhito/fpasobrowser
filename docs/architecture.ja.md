# architecture

fpasobrowserは2つのprocessで構成します。

1. Rust terminal clientはterminal mode、key/mouse mapping、image encoding、
   diagnostics、recovery UIを担当します。
2. `fpasobrowser-cef-host`はCEF、Chromium subprocess、browser history、
   off-screen browser surfaceを担当します。

process間は[`engine/cef/README.md`](../engine/cef/README.md)に記載したversioned
line protocolを使用します。frameはpacked BGRAで渡し、presentation前にopaque RGBAへ
変換します。このためKitty、fpasoterm bridge、SIXEL、half-block rendererはbrowser engineから
独立しています。

binary archiveではhostとmatching CEF `Release/` / `Resources/` runtimeを`cef/`へまとめます。
Rust executableは自身の横のdirectoryを検索し、source buildでは`FPASOBROWSER_CEF_HOST`を使用できます。
