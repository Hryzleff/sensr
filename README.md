<div align="center">

# Sensr

**Standalone Windows hardware monitor & desk companion.**  
One `~14 MB` executable · `~25 MB` total RAM · Zero external apps · Opens on any tablet or phone over local Wi-Fi.

[![Release](https://img.shields.io/github/v/release/Hryzleff/sensr?style=flat-square&color=f97316)](https://github.com/Hryzleff/sensr/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0ea5e9?style=flat-square)](https://github.com/Hryzleff/sensr/releases)
[![License](https://img.shields.io/github/license/Hryzleff/sensr?style=flat-square)](LICENSE)

<br />

![Sensr Interactive Demo](docs/demo.webp)

<sub>Panel mode · 120fps volume fader · Dynamic Pill · iOS-style drag-swap &amp; elastic resize · 12 widgets · Dark / OLED / Light · Full analytics · LAN QR setup</sub>

</div>

---

## Why Sensr

Turn an old tablet or phone under your monitor into a crisp, zero-chrome hardware dashboard and media deck — without Electron bloat, cloud accounts, or installing separate monitoring suites.

- **True single-file standalone (`~14 MB`)** — Rust HTTP/SSE/Tray host, React frontend, and a headless `LibreHardwareMonitorLib` sensor engine compiled into one `sensr.exe`. No Node.js, no .NET runtime, no external LibreHardwareMonitor required.
- **~25 MB total RAM** — native Win32/WinRT server (`~4–7 MB`) + trimmed headless probe (`~17 MB`), roughly 4× lighter than running a full desktop hardware monitor alongside a web server.
- **Built-in compact history logger** — writes lightweight daily CSVs (`~750 KB/day`) in `%APPDATA%\Sensr\history\` for instant `1h / 24h / 7d / 30d` charts.
- **12 pixel-adaptive widgets on a 12×6 grid** — long-press any tile to enter iOS-style edit mode, drag to swap, resize from `1×1` micro-tiles to full-screen panels. Every widget adapts by real pixel dimensions.
- **Live cross-device layout sync** — rearrange widgets on your PC and watch your tablet update instantly over SSE.
- **Built-in Media & Audio Deck** — Spotify/system media controls with album art, `<1 ms` Windows master volume fader (120fps GPU spring), audio & mic mute toggles.
- **Zero-chrome Dynamic Pill** — no permanent header bars. Hover top-center on desktop or tap top-center on touchscreens; auto-surfaces on thermal alerts.
- **LAN QR code & Windows System Tray** — right-click the tray icon to open the dashboard, elevate for full CPU/fan sensors, show a scannable Wi-Fi QR code (automatically skips VPN tunnels), copy the LAN URL, or toggle *Start with Windows* (uses Task Scheduler `/RL HIGHEST` when elevated — zero UAC popups on boot).
- **AMD, Intel & NVIDIA support** — auto-detects CPU/GPU sensors, fans, NVMe/DDR5 temps, per-core clocks, top CPU/RAM processes, and thermal spikes (`≥ 70 °C`).
- **Dark, Pure Black OLED & Light themes** — plus PWA manifest for full-screen installation on tablets.

---

## Quick Start

1. Download **`sensr.exe`** from the [latest release](https://github.com/Hryzleff/sensr/releases/latest) and run it.
2. When Windows Firewall prompts, allow **Private networks** so your tablet/phone on the same Wi-Fi can connect.
3. Hover the top-center edge (or right-click the tray icon) and click the **QR** icon to scan and open Sensr on your tablet or phone.

### Full CPU & Motherboard Fan Sensors

Without administrator rights, GPU temps/load/fan, CPU load, RAM, drives, network, processes, and the media/volume deck work immediately.

For **CPU temperature, package power, per-core clocks, DDR5 DIMM, and motherboard fans**:
- Click **Admin** in the top Dynamic Pill (or right-click the tray icon → **Run as Administrator**).
- On a fresh Windows 11 PC without the signed kernel driver, install [PawnIO](https://github.com/namazso/PawnIO.Setup/releases/latest) once (required by Windows Secure Boot / Defender for ring-0 sensor reads).
- Enable **Start with Windows** from the tray while running as Administrator to launch elevated automatically at logon without UAC prompts.

> **Firewall note:** If your tablet cannot reach `http://<PC-IP>:3845`, allow inbound TCP `3845` on Private networks in Windows Defender Firewall, or run once in an elevated PowerShell:
> ```powershell
> New-NetFirewallRule -DisplayName "Sensr (LAN 3845)" -Direction Inbound -Protocol TCP -LocalPort 3845 -Action Allow -Profile Private -RemoteAddress LocalSubnet
> ```

---

## Configuration & Storage

| Item | Default | Notes |
| --- | --- | --- |
| `--silent` / `--no-open` | off | Start directly in the tray without opening a browser tab (used by *Start with Windows*) |
| `PORT` env var | `3845` | HTTP + SSE listen port (`0.0.0.0`) |
| `SENSR_DIST_DIR` env var | *(embedded)* | Optional dev override to serve `dist/` from disk instead of embedded assets |
| User data | `%APPDATA%\Sensr\` | Stores `panel-layout.json`, `spikes.json`, `history\YYYY-MM-DD.csv`, and extracted `bin\sensr-probe-*.exe` |

---

## Build from Source

Requires **Node.js 20+**, **.NET 8 SDK**, and **Rust (stable MSVC toolchain on Windows)**.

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

The standalone binary is emitted at `server/target/release/sensr.exe`.

---

## Tech Stack

- **Host & Server:** Rust, raw HTTP/1.1 + SSE server, native Win32/WinRT (`windows-rs`) for Core Audio, SMTC media control, process CPU/RAM sampling, disk volumes, Win32 Job Objects, LAN adapter detection, and Windows System Tray.
- **Embedded Sensor Probe:** Trimmed self-contained .NET 8 headless worker wrapping [LibreHardwareMonitorLib](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor).
- **Frontend:** React 19, TypeScript, Vite, Tailwind CSS v4, shadcn/ui, Recharts, `uqr`.

## License

[MIT](LICENSE)
