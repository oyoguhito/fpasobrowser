# Usage

```sh
fpasobrowser [OPTIONS] [URL]
```

`--backend kitty` uses Kitty Graphics; `--backend half-block` uses portable
truecolor cells; `--backend sixel` uses SIXEL. `--capture-only` with
`--dump-screenshot PATH` writes one Chromium frame and exits. `--debug` writes
host diagnostics to stderr and `--debug-overlay` starts the in-terminal
operation timeline.

For source checkouts, use `bin/fpasobrowser` on Unix and `fpasobrowser.cmd` on
Windows. Both launchers build and stage the required CEF sidecar.
