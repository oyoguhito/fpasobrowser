# Changelog

All notable changes to fpasobrowser are documented in this file.

## 0.2.0 - 2026-12-09

### Fixed

- Restored reliable page input focus, typed-frame refreshes, reverse Tab focus,
  delayed click redraws, and zoom persistence for the Chromium/CEF backend.
- Avoided the Linux CEF helper-process stack-guard abort that could repeatedly
  print `stack smashing detected` into the terminal.
- Reused verified CEF SDKs and isolated build products per worktree, including
  recovery guidance for interrupted source builds.

### Changed

- Made keyboard input state and terminal graphics diagnostics clearer, and
  aligned fpasoterm graphics zoom controls with fpasobrowser.
