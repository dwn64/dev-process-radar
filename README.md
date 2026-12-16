# Dev Process Radar

A fast, developer-first Windows background process, port, WSL, and container manager written in Rust + `egui`.

Inspired by **System Informer** at the OS inspection layer and **Raycast / OrbStack** at the UX layer.

## Workspace Layout

- `crates/radar-core` — Shared domain types, WSL JSONL protocol, smart system-noise filter, fuzzy search, developer context extractor, process-tree builder, collector/action traits, and interactive demo data provider.
- `crates/radar-win` — Native Windows process/PEB/Authenticode/port collector and safe process-tree terminator (`windows-sys`, with non-Windows stubs).
- `crates/radar-wsl-agent` — Tiny static Linux (`x86_64-unknown-linux-musl`) agent reading `/proc` and Docker/Podman Unix sockets over JSONL stdin/stdout.
- `crates/radar-wsl-host` — Zero-wake WSL detector (`vmmemWSL` check) and persistent single-pipe JSONL host manager.
- `crates/radar-ui` — `egui` presentation layer (command-palette search, port badges, process tree, WSL & container drawer, detail inspector).
- `crates/radar-app` — `eframe` binary entrypoint, system tray, global hotkey, background polling loop, and `--demo` mode.

## Quick Commands

Ensure Rust is on `PATH`:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
# or: . "$HOME/.cargo/env"
```

```bash
# Run core unit tests
cargo test -p radar-core

# Run desktop preview in interactive demo mode (Linux or Windows)
cargo run -p radar-app -- --demo

# Cross-check / cross-build Windows target from Linux (requires x86_64-w64-mingw32-gcc)
cargo check --workspace --exclude radar-wsl-agent --target x86_64-pc-windows-gnu

# Build tiny static Linux WSL agent (uses rust-lld + self-contained musl CRT)
cargo build --release -p radar-wsl-agent --target x86_64-unknown-linux-musl
```
