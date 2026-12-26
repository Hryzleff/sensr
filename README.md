<div align="center">

# Sensr

**Cross-platform hardware monitor, audio mixer & stream deck companion.**  
Single native Rust binary (`~2 MB` on Linux/macOS · `~14 MB` on Windows) · Zero Electron · Opens on any tablet or phone over local Wi-Fi.

[![Live Demo](https://img.shields.io/badge/demo-Try%20Live%20Demo-10b981?style=flat-square)](https://hryzleff.github.io/sensr/)
[![Release](https://img.shields.io/github/v/release/Hryzleff/sensr?style=flat-square&color=f97316)](https://github.com/Hryzleff/sensr/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-0ea5e9?style=flat-square)](https://github.com/Hryzleff/sensr/releases)
[![License](https://img.shields.io/github/license/Hryzleff/sensr?style=flat-square)](LICENSE)

### **[Try the Interactive Live Demo in your browser &rarr;](https://hryzleff.github.io/sensr/)**

![Sensr Interactive Demo](docs/demo.webp)

<sub>16 pixel-adaptive widgets · Multi-page swipe &amp; app auto-switch · Per-app mixer &amp; output switch · RTSS FPS · OBS v5 &amp; hold-to-confirm controls · AI Agents · Mobile portrait PWA</sub>

</div>

---

## Quick Start

### One-Line Installers (SHA-256 Verified)

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/Hryzleff/sensr/main/setup.ps1 | iex
```

**Linux (`x86_64`) & macOS (`arm64`):**
```sh
curl -fsSL https://raw.githubusercontent.com/Hryzleff/sensr/main/setup.sh | sh
```

Both installers fetch the latest GitHub Release, strictly verify the binary against `SHA256SUMS.txt` before installing, and abort on any mismatch.

### Manual Release Downloads

Download from the [latest release](https://github.com/Hryzleff/sensr/releases/latest) and verify with `SHA256SUMS.txt`:

| Platform | Asset | Size | Notes |
| --- | --- | --- | --- |
| Windows (`x64`) | `sensr.exe` / `sensr-windows-x64.exe` | ~14 MB | Standalone binary with embedded sensor probe & tray icon |
| Linux (`x64`) | `sensr-linux-x64.tar.gz` | ~2 MB | Native `/sys/class/hwmon` + `/proc`, zero .NET, zero root |
| macOS (`arm64`) | `sensr-macos-arm64.tar.gz` | ~2 MB | Native Apple Silicon binary, zero .NET, zero root |

```sh
# Verify manually (Linux / macOS)
sha256sum -c --ignore-missing SHA256SUMS.txt
# or on macOS:
shasum -a 256 -c --ignore-missing SHA256SUMS.txt
```

Once running, open `http://127.0.0.1:3845` locally, or hover/tap the top-center Dynamic Pill and click the **QR** icon to open Sensr on your tablet or phone over Wi-Fi.

---

## Features

- **Cross-platform single binary** — Rust HTTP/1.1 + SSE server with embedded React frontend. Native `~2 MB` binary on Linux & macOS (zero .NET, zero root); `~14 MB` standalone binary on Windows with embedded headless sensor probe (`~25 MB` total RAM).
- **16 pixel-adaptive widgets on a 12&times;6 grid** — long-press any tile for iOS-style edit mode, drag to swap, elastic corner resize from `1&times;1` micro-tiles to full-screen panels:

| Widget | Highlights |
| --- | --- |
| **CPU** | Package/Tctl &amp; CCD temps, load, power (W), TjMax bar, clocks |
| **GPU** | Core &amp; hot spot temps, load, power, fan RPM (AMD / NVIDIA / Intel / Apple) |
| **System** | Combined RAM, live network throughput, and disk volumes |
| **Chart** | Live 1 Hz stream &amp; built-in CSV history (`1h / 24h / 7d / 30d`, `°C` / `W·%`) |
| **Processes** | Top CPU &amp; RAM processes grouped by app |
| **Media** | Playback transport, album art, master 120fps spring volume fader, mic mute &amp; **multi-player source picker** (SMTC / MPRIS2 / Spotify &amp; Apple Music) |
| **Mixer** | **Per-app volume faders &amp; mute** + **1-tap audio output switcher** (Windows Core Audio / PipeWire &amp; PulseAudio / macOS) |
| **FPS** | Live **RTSS** FPS, 1% Low, frametime (`ms`), 3D API badge (`DX12` / `Vulkan` / etc.), and rolling 40-sample frametime sparkline |
| **Controls** | Safety-gated **1.2s Hold-to-Confirm** system actions (`Lock`, `Display`, `Sleep`) + **OBS Studio WebSocket v5** (`Rec`, `Stream`, `Replay`, `Save Clip`, 1-tap scenes) |
| **AI Agents** | Live active/recent coding sessions across **Antigravity**, **Claude Code**, **Codex**, **OpenCode**, and **Cursor** |
| **Clock** | Adaptive digital clock &amp; date |
| **Memory** | RAM usage &amp; DDR DIMM temperatures |
| **Network** | Live down/up speed &amp; session traffic |
| **Storage** | Disk volumes &amp; NVMe temperatures |
| **Cooling** | Fan RPMs &amp; motherboard temperatures |
| **Spikes** | Recent CPU thermal spikes (`&ge; 70 °C`) with culprit process |

- **Multi-page panels, auto-switch &amp; 5 templates** — swipe horizontally (or `ArrowLeft` / `ArrowRight`) across up to 12 custom pages, auto-switch pages by foreground app, or load 1-click templates (**Default**, **Gaming**, **Mixer Desk**, **Minimal OLED**, **Creator &amp; Dev**). Changes sync live across all connected devices over SSE.
- **iOS / Mobile Portrait PWA** — viewports `< 640px` switch cleanly to a vertical scrollable card stack with safe-area insets (`viewport-fit=cover`, Add to Home Screen ready).
- **Zero-chrome Dynamic Pill &amp; Themes** — hover/tap top-center to reveal controls (auto-surfaces on thermal alerts), with **Dark**, **Pure Black OLED**, and **Light** themes.

---

## Platform Notes

### Windows
- Without admin rights, GPU sensors, CPU load, RAM, drives, network, processes, RTSS FPS, OBS, AI Agents, and the full Audio/Media Mixer work immediately.
- For **CPU temperature, package power, per-core clocks, DDR5 DIMM, and motherboard fans**: click **Admin** in the top Dynamic Pill (or right-click the tray icon &rarr; **Run as Administrator**) and install [PawnIO](https://github.com/namazso/PawnIO.Setup/releases/latest) once on fresh Windows 11 machines.
- Toggle **Start with Windows** from the tray (or `sensr --install-autostart`) for silent boot startup.
- If your tablet cannot reach `http://<PC-IP>:3845`, allow inbound TCP `3845` on Private networks in Windows Defender Firewall (`setup.ps1` adds this automatically when run elevated).

### Linux
- Reads `/sys/class/hwmon`, `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`, `/sys/class/powercap` (RAPL), and optional `nvidia-smi` directly — zero root privileges required.
- Per-app Mixer and output switching use `pactl` (PipeWire/PulseAudio); Media controls use `playerctl` (MPRIS2); foreground app detection checks `hyprctl` / `xdotool` / `xprop` when present.
- Run `sensr --install-autostart` to install a `systemd --user` service (or XDG desktop autostart fallback).

### macOS
- Native Apple Silicon (`arm64`) binary using `sysctl`, `vm_stat`, `netstat`, `ioreg`, and `osascript` — zero root required.
- Media controls detect running **Spotify** and **Apple Music** without auto-launching closed apps; optional `SwitchAudioSource` enables 1-tap audio output switching and `smctemp` / `osx-cpu-temp` enables CPU temperature reads if installed.
- Run `sensr --install-autostart` to install a `LaunchAgent` (`~/Library/LaunchAgents/dev.sensr.agent.plist`).

---

## Configuration & Storage

| Item | Default | Notes |
| --- | --- | --- |
| `PORT` env var | `3845` | HTTP + SSE listen port (`0.0.0.0`); non-default ports use a port-scoped singleton lock |
| `SENSR_DATA_DIR` env var | *(OS default)* | Override directory for layouts, history CSVs, spikes, and `obs.json` |
| `SENSR_DIST_DIR` env var | *(embedded)* | Optional dev override to serve `dist/` from disk instead of embedded assets |
| `obs.json` | `<data_dir>/obs.json` | Optional OBS WebSocket v5 config: `{ "host": "127.0.0.1", "port": 4455, "password": "" }` |
| `--silent` / `--no-open` | off | Start without opening a browser tab (used by autostart) |
| `--install-autostart` | — | Register Sensr to start at user login and exit |
| `--uninstall-autostart` | — | Remove autostart registration and exit |
| `--version` | — | Print version (`sensr 1.4.0`) and exit |
| Windows data dir | `%APPDATA%\Sensr\` | Stores `panel-layout.json`, `spikes.json`, `obs.json`, `history\YYYY-MM-DD.csv`, extracted probe |
| Linux data dir | `$XDG_CONFIG_HOME/sensr` | Defaults to `~/.config/sensr/` |
| macOS data dir | `~/Library/Application Support/Sensr` | Stores layouts, history CSVs, spikes, and `obs.json` |

---

## Build from Source

### Linux & macOS (Node.js 22+ & Rust stable — no .NET required)

```sh
git clone https://github.com/Hryzleff/sensr.git
cd sensr
npm ci
npm run build
cd server
cargo build --release
```

Binary output: `server/target/release/sensr`

### Windows (Node.js 22+, .NET 8 SDK & Rust stable MSVC)

```powershell
git clone https://github.com/Hryzleff/sensr.git
cd sensr
npm ci
npm run build
cd probe
dotnet publish -c Release -o publish
cd ..\server
cargo build --release
```

Binary output: `server/target/release/sensr.exe`

---

## Tech Stack

- **Host & Server:** Pure std Rust HTTP/1.1 + SSE server, built-in RFC 6455 OBS WebSocket v5 client (zero async runtime bloat), native OS platform backends (Win32/WinRT via `windows-rs`, Linux `/sys` + `/proc` + `libc`, macOS `sysctl` + `libc` + AppleScript).
- **Windows Sensor Probe:** Trimmed self-contained .NET 8 headless worker wrapping [LibreHardwareMonitorLib](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) (Windows only).
- **Frontend:** React 19, TypeScript, Vite, Tailwind CSS v4, shadcn/ui, Recharts, `uqr`.

## License

[MIT](LICENSE)
