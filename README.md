<div align="center">

# Sensr

**Lightweight Windows hardware monitor & desk companion.**  
One `~1.6 MB` executable · `~4 MB` RAM · Runs on your PC, opens on any tablet or phone over local Wi-Fi.

[![Release](https://img.shields.io/github/v/release/Hryzleff/sensr?style=flat-square&color=f97316)](https://github.com/Hryzleff/sensr/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0ea5e9?style=flat-square)](https://github.com/Hryzleff/sensr/releases)
[![License](https://img.shields.io/github/license/Hryzleff/sensr?style=flat-square)](LICENSE)

<br />

![Sensr Panel Mode](docs/panel.png)

</div>

---

## Why Sensr

Turn an old tablet or phone under your monitor into a crisp, zero-chrome hardware dashboard and media deck — without Electron bloat, cloud accounts, or multi-gigabyte vendor suites.

- **Single standalone `.exe` (~1.6 MB)** — frontend assets are compiled directly into the Rust binary. No Node.js, no runtime dependencies.
- **~4 MB RAM footprint** — native Win32/WinRT backend with dedicated Core Audio & SMTC threads, HTTP/1.1 keep-alive, and 1s SSE streaming.
- **12 pixel-adaptive widgets on a 12×6 grid** — long-press any tile to enter iOS-style edit mode, drag to swap, resize from `1×1` micro-tiles to full-screen panels. Every widget adapts by real pixel dimensions.
- **Live cross-device layout sync** — rearrange widgets on your PC and watch your tablet update instantly over SSE.
- **Built-in Media & Audio Deck** — Spotify/system media controls with album art, `<1 ms` Windows master volume fader (120fps GPU spring), audio & mic mute toggles.
- **Zero-chrome Dynamic Pill** — no permanent header bars. Hover top-center on desktop or tap top-center on touchscreens; auto-surfaces on thermal alerts.
- **LAN QR code & Windows System Tray** — right-click the tray icon to open the dashboard, show a scannable Wi-Fi QR code (automatically skips VPN tunnels), copy the LAN URL, or toggle *Start with Windows*.
- **AMD, Intel & NVIDIA support** — auto-detects CPU/GPU sensors, fans, NVMe/DDR5 temps, per-core clocks, top CPU/RAM processes, thermal spikes (`≥ 70 °C`), and multi-day CSV history (`Live / 1h / 24h / 7d / 30d`).
- **Dark, Pure Black OLED & Light themes** — plus PWA manifest for full-screen installation on tablets.

---

## Screenshots

<table>
  <tr>
    <td><img src="docs/edit-mode.png" alt="Edit Mode" /></td>
    <td><img src="docs/full.png" alt="Full Analytics Mode" /></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Edit Mode</b> — 12×6 elastic grid, drag-swap, corner resize, live sync</sub></td>
    <td align="center"><sub><b>Full Mode</b> — KPI cards, thermal/power charts, processes, spikes, per-core clocks, all sensors</sub></td>
  </tr>
</table>

<p align="center">
  <img src="docs/qr.png" alt="LAN QR Code" width="520" /><br />
  <sub><b>One-scan tablet setup</b> — open <code>Show LAN QR Code</code> from the tray or Dynamic Pill</sub>
</p>

---

## Quick Start

### 1. Start LibreHardwareMonitor

Sensr reads hardware sensors from [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases) (LHM):

1. Download and run **LibreHardwareMonitor** (as Administrator so it can read CPU/GPU sensors).
2. Enable **Options → Remote Web Server → Run** (default port `8085`).
3. *(Optional)* Enable **Options → Log Sensors** if you want `1h / 24h / 7d / 30d` historical charts.

### 2. Run `sensr.exe`

1. Download `sensr.exe` from the [latest release](https://github.com/Hryzleff/sensr/releases/latest).
2. Double-click `sensr.exe` — it sits in your Windows system tray and opens `http://127.0.0.1:3845`.
3. When Windows Firewall prompts for network access, allow **Private networks** so your tablet/phone on the same Wi-Fi can connect.
4. Click the QR icon in the top Dynamic Pill (or right-click the tray icon → **Show LAN QR Code**) and scan from your tablet.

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
| `LHM_DIR` env var | `%LOCALAPPDATA%\Programs\LibreHardwareMonitor` | Folder containing LHM daily CSV logs for historical ranges |
| `SENSR_DIST_DIR` env var | *(embedded)* | Optional dev override to serve `dist/` from disk instead of embedded assets |
| User data | `%APPDATA%\Sensr\` | Stores synced `panel-layout.json` and `spikes.json` |

---

## Build from Source

Requires **Node.js 20+** and **Rust (stable MSVC toolchain on Windows)**.

```powershell
git clone https://github.com/Hryzleff/sensr.git
cd sensr
npm ci
npm run build
cd server
cargo build --release
```

The standalone binary is emitted at `server/target/release/sensr.exe`.

---

## Tech Stack

- **Backend:** Rust, raw HTTP/1.1 + SSE server, native Win32/WinRT (`windows-rs`) for Core Audio, SMTC media control, process CPU/RAM sampling, disk volumes, LAN adapter detection, and Windows System Tray.
- **Frontend:** React 19, TypeScript, Vite, Tailwind CSS v4, shadcn/ui, Recharts, `uqr`.

## License

[MIT](LICENSE)
