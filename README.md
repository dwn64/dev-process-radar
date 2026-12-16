# Dev Process Radar

A fast, developer-first Windows background process, port, WSL2, and container manager written in **Rust + `egui`**.

Inspired by **System Informer** at the OS inspection layer and **Raycast / OrbStack** at the UX layer.

---

## Key Capabilities

- **Zero-Noise Developer View (Default)** — Automatically hides Windows OS plumbing (`System32`, `SysWOW64`, `SystemApps`, `WinSxS`, Defender, Microsoft-signed non-dev background services) and Linux kernel threads / `systemd`, while keeping developer tools (`VS Code`, `Windows Terminal`, `dotnet`, `pwsh`) and dev-port listeners visible. Toggle **Show System** anytime to inspect everything.
- **Developer Context Extraction** — Turns cryptic `node.exe` / `python.exe` / `java.exe` rows into clear developer cards with runtime pills, framework subcommands, and shortened project paths (e.g., `Node · next dev` · `~/work/admin-web` · `:3000`).
- **System Informer-Grade Windows Internals (`radar-win`)** — Single-syscall `NtQuerySystemInformation(SystemProcessInformation)` enumeration, remote PEB `CommandLine` & `CurrentDirectory` inspection (64-bit & 32-bit WoW64, PPL-safe graceful degradation), IPv4 + IPv6 TCP/UDP port ownership (`GetExtendedTcpTable`/`GetExtendedUdpTable`), cached Authenticode + version-info trust classification, and PID-reuse-guarded root-first-suspend / bottom-up process-tree termination.
- **Zero-Wake WSL2 & Container Radar (`radar-wsl-host` + `radar-wsl-agent`)** — Checks host processes for `vmmemWSL` / `vmmem` / `wslhost` first and **never invokes `wsl.exe`** when WSL is asleep. When active, attaches a single persistent JSONL stdin/stdout pipe per running distro to a ~1.1 MB static `musl` Linux agent reading `/proc` and Docker/Podman Unix domain sockets directly (zero CLI shelling).
- **Keyboard-First Raycast / OrbStack UI (`radar-ui` + `radar-app`)** — Instant fuzzy search (`/` or `Ctrl+K`), port lookup (`:3000`), PID lookup (`pid:1234`), WSL lookup (`wsl:ubuntu`), Flat & Tree process views, dedicated Port Radar & WSL/Containers tabs, Process Inspector drawer, Obsidian Dark & Daylight Light themes, Windows system tray, and global toggle hotkey.

---

## Architecture & Workspace Layout

```text
devprocessmgr/
├── .cargo/config.toml            # Cross-compilation linkers (MinGW-w64 & musl rust-lld)
├── .github/workflows/ci.yml      # Linux tests, musl agent, Windows GNU & MSVC builds
└── crates/
    ├── radar-core/               # Shared domain types, JSONL protocol, smart filter,
    │                             # fuzzy search, dev-context extractor, process tree, demo provider
    ├── radar-win/                # Native Windows collector (NT/PEB/IpHelper/WinTrust) & tree kill
    ├── radar-wsl-agent/          # Tiny static Linux (musl) agent: /proc + Docker/Podman UDS HTTP
    ├── radar-wsl-host/           # Zero-wake WSL2 detector & persistent single-pipe JSONL host
    ├── radar-ui/                 # Pure egui 0.33 UI (Processes, Ports, WSL/Containers, Inspector)
    └── radar-app/                # eframe desktop binary, tray icon, global hotkey, polling runtime
```

---

## Keyboard Shortcuts & Search Syntax

| Shortcut | Action |
|---|---|
| `Alt+Space` *(global, Windows)* | Show / hide Dev Process Radar from system tray |
| `/` or `Ctrl+K` | Focus search bar |
| `1` / `2` / `3` | Switch tabs: **Processes** / **Ports** / **WSL & Containers** |
| `↑` / `↓` | Navigate process rows |
| `F5` or `Ctrl+R` | Refresh snapshot immediately |
| `Esc` | Dismiss confirmation → clear search → close inspector → hide to tray |
| `Ctrl+Q` | Quit application |

**Search query tips**:
- `:3000` or `:51` — Filter by exact or prefix listening port
- `pid:12480` — Filter by PID
- `wsl:` or `wsl:ubuntu` — Filter to WSL2 processes (optionally by distro)
- `py bill` — Multi-token fuzzy search across title, runtime badge, project, CWD, command line, PID, and port

---

## Building & Running

### Prerequisites

- **Rust stable** (`rustup` — ensure `~/.cargo/bin` is on `PATH`):
  ```bash
  export PATH="$HOME/.cargo/bin:$PATH"
  # or: . "$HOME/.cargo/env"
  ```
- **For Windows cross-compilation from Linux**: `mingw-w64` (`x86_64-w64-mingw32-gcc`) + `rustup target add x86_64-pc-windows-gnu`
- **For static Linux WSL agent**: `rustup target add x86_64-unknown-linux-musl` (uses Rust's bundled `rust-lld` + self-contained musl CRT; `musl-tools` not required)

### Common Commands

```bash
# Run all workspace tests (Linux host)
cargo test --workspace

# Run interactive desktop preview in demo mode (Linux or Windows)
cargo run -p radar-app -- --demo

# Useful CLI flags:
#   --demo                    Run with rich interactive demo processes, ports, WSL & containers
#   --start-hidden            Start minimized to system tray (Windows)
#   --hotkey "Alt+Space"      Customize global toggle hotkey (Windows)
#   --interval-ms 1500        Polling interval in ms (500..=10000)
#   --tab processes|ports|wsl Initial tab
#   --theme dark|light        Initial theme
#   --view flat|tree          Initial process view mode
#   --show-system             Show OS/system processes at startup
#   --query ":3000"           Initial search query
#   --screenshot out.png      Render headlessly, save RGBA PNG, and exit

# Build Windows release executable from Linux (MinGW-w64 cross-compile)
cargo build --release -p radar-app --target x86_64-pc-windows-gnu

# Build tiny static Linux WSL2 agent (~1.1 MB)
cargo build --release -p radar-wsl-agent --target x86_64-unknown-linux-musl

# Run Clippy across Linux & Windows targets
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --exclude radar-wsl-agent --target x86_64-pc-windows-gnu -- -D warnings
```

Place the compiled `radar-wsl-agent` binary alongside `radar-app.exe` on Windows (or let `radar-wsl-host` auto-discover it) to enable live WSL2 & Docker/Podman monitoring whenever WSL2 is active.
