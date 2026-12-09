# Runtime flow

```text
terminal input → Rust client → CEF host → Chromium
terminal renderer ← RGBA frame ← BGRA screenshot ← CEF host
```

The host reports readiness only after creating its browser surface. The Rust
client waits for the first painted frame before entering the normal terminal
loop. A screenshot request is explicit, so large Kitty and SIXEL transfers can
be debounced by the terminal client without stalling browser input.

On exit the Rust client sends `quit`, closes standard input, waits briefly, and
terminates only its own host process if it did not exit. Every launch owns a
private profile directory under the CEF cache root, so a recovery host never
shares a Chromium profile lock with a sidecar that is still closing. This
prevents profile-lock recovery failures and raw-terminal hangs after an
interrupted page operation.
