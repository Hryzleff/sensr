<div align="center">

# Sensr

**Hardware monitor, per-app audio mixer &amp; desk companion for PC and tablets over local Wi-Fi.**  
Rust HTTP/SSE/tray host + embedded React UI · No Electron on your PC (runs in your tablet/phone browser) · One-time QR LAN pairing &amp; CSRF/DNS-rebinding protection built in.

[![Live Demo](https://img.shields.io/badge/demo-Try%20Live%20Demo-10b981?style=flat-square)](https://hryzleff.github.io/sensr/)
[![Release](https://img.shields.io/github/v/release/Hryzleff/sensr?style=flat-square&color=f97316)](https://github.com/Hryzleff/sensr/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-0ea5e9?style=flat-square)](https://github.com/Hryzleff/sensr/releases)
[![License](https://img.shields.io/github/license/Hryzleff/sensr?style=flat-square)](LICENSE)

### **[Try the Interactive Live Demo in your browser &rarr;](https://hryzleff.github.io/sensr/)** *(simulated data)*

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
*(Run as standard user to install to `%LOCALAPPDATA%\Sensr`, or as Administrator to install to `%ProgramFiles%\Sensr` with the TCP `3845` Firewall rule and elevated boot autostart support.)*

**Linux (`x86_64`) &amp; macOS (`arm64`):**
```sh
curl -fsSL https://raw.githubusercontent.com/Hryzleff/sensr/main/setup.sh | sh
```

Both installers fetch the latest GitHub Release over TLS, verify the binary against `SHA256SUMS.txt` immediately before atomic replacement, and abort on any mismatch.

### Manual Release Downloads

Download from the [latest release](https://github.com/Hryzleff/sensr/releases/latest) and verify with `SHA256SUMS.txt`:

| Platform | Asset | Size | Notes |
| --- | --- | --- | --- |
| Windows (`x64`) | `sensr.exe` / `sensr-windows-x64.exe` | ~15.6 MB | Rust host + embedded React UI + trimmed headless .NET 8 LHM probe &amp; tray icon |
| Linux (`x64`) *(experimental)* | `sensr-linux-x64.tar.gz` | ~1.3 MB | Native `/sys/class/hwmon` + `/proc`, zero .NET (CI-built &amp; unit-tested) |
| macOS (`arm64`) *(experimental)* | `sensr-macos-arm64.tar.gz` | ~1.3 MB | Apple Silicon `sysctl`/`vm_stat`/`osascript`, zero .NET (CI-built &amp; unit-tested) |

```sh
# Verify manually (Linux / macOS)
sha256sum -c --ignore-missing SHA256SUMS.txt
# or on macOS:
shasum -a 256 -c --ignore-missing SHA256SUMS.txt
```

Once running, open `http://127.0.0.1:3845` on the host PC, hover/tap the top-center Dynamic Pill and click the **QR** icon (or right-click the Windows tray icon &rarr; **Show LAN QR Code**) to pair your tablet or phone over Wi-Fi in one scan.

---

## Security (LAN Pairing, DNS Rebinding &amp; CSRF)

Sensr binds IPv4 `0.0.0.0:3845` so tablets on your local network can reach it, with authentication enabled by default:

- **One-time 5-minute QR pairing codes** — opening the QR modal on `localhost` (or clicking **Copy 5m Pair Link** in the Windows tray, excluded from Windows Clipboard History &amp; Cloud Sync) mints a single-use 128-bit CSPRNG code (`POST /api/pair-code`). Scanning `GET /?pair=<code>` burns the code immediately, sets a persistent `HttpOnly; SameSite=Lax` session cookie backed by `<data_dir>/auth.token` (`0600` on Unix), and `302`-redirects to `/`.
- **Zero credential leak in `/api/health` &amp; instant revocation** — `GET /api/health` never returns tokens or pairing links. Click **Revoke devices** in the QR modal or **Revoke Paired Devices** in the tray (`POST /api/auth/rotate`) at any time to rotate `auth.token` and invalidate all paired devices immediately.
- **Fail-closed on LAN + isolated connection pools** — unpaired LAN requests to `/api/*` (including SSE `/api/stream`) receive `401 Unauthorized` with immediate `Connection: close`, and `/` returns a minimal pairing page with a `POST /api/pair` manual fallback. Loopback connections have their own isolated slot pool separate from LAN (capped globally and per IP), with strict RFC 9112 framing and per-request deadlines.
- **DNS rebinding, framing &amp; CSRF protection** — enforces a strict `Host` header allowlist (`localhost`, the PC's own OS hostname &amp; `<hostname>.local`, and local RFC1918/link-local/CGNAT IPv4 literals matching the listening port), blocks cross-site `Sec-Fetch-Site` requests on all `/api/*` routes, requires matching `Origin`/`Referer` + `application/json` (or `X-Sensr-Requested: 1` on `/api/elevate`) on every `POST`, and sends `X-Frame-Options: DENY`, `Content-Security-Policy: frame-ancestors 'none'`, and `X-Content-Type-Options: nosniff`.
- **Loopback-only admin elevation &amp; Windows integrity boundary** — `POST /api/elevate` rejects non-loopback peers (`403`) and is single-flight guarded (`409`). Elevated `/RL HIGHEST` autostart via Task Scheduler (`System32\schtasks.exe`) is only created when `sensr.exe` is installed inside admin-ACL `%ProgramFiles%`.
- **Scripts &amp; opt-out** — LAN scripts can pass `Authorization: Bearer <token>` from `auth.token`. To disable LAN auth on a strictly private network, launch with `sensr --no-auth`.

---

## Features

- **Lightweight host footprint** — pure std Rust HTTP/1.1 + SSE server with embedded React UI and zero Electron process on your PC. On Windows, uses `~37 MB` total private memory (`~4.5 MB` Rust host + `~33 MB` headless `.NET 8` LibreHardwareMonitor worker — measured naturally with no artificial working-set trimming); a few MB on Linux/macOS where no `.NET` worker is used.
- **16 pixel-adaptive widgets on a 12&times;6 grid** — long-press any tile for iOS-style edit mode, drag to swap, corner-resize from `1&times;1` micro-tiles up to full-screen panels:

| Widget | Highlights |
| --- | --- |
| **CPU** | Package/Tctl &amp; CCD temps, load, power (W), TjMax bar, clocks |
| **GPU** | Core &amp; hot spot temps, load, power, fan RPM *(varies by OS/driver; see Platform Notes)* |
| **System** | Combined RAM, live network throughput, and local disk volumes |
| **Chart** | Live 1 Hz stream &amp; built-in CSV history (`1h / 24h / 7d / 30d`, `°C` / `W·%`) |
| **Processes** | Top CPU &amp; RAM processes grouped by app |
| **Media** | Playback transport, album art *(Windows SMTC &amp; Linux MPRIS2)*, GPU-composited spring master volume fader (~30 Hz throttled HTTP updates), mic mute &amp; **multi-player source picker** |
| **Mixer** | **Per-app volume faders &amp; mute** *(Windows Core Audio &amp; Linux PipeWire/PulseAudio)* + **1-tap audio output switcher** *(Windows / Linux / macOS with `SwitchAudioSource`)* |
| **FPS** | Optional **RTSS** live FPS, P99 frametime-derived 1% Low (1 Hz snapshots), frametime (`ms`), 3D API badge, and rolling 40-sample frametime sparkline |
| **Controls** | **1.2s Hold-to-Confirm** system actions (`Lock`, `Display`, `Sleep`) + optional **OBS Studio WebSocket v5** (`Rec`, `Stream`, `Replay`, `Save Clip`, 1-tap scenes) |
| **AI Agents** | Best-effort local status (`active`, `BG task`, unread `Done` that clears when viewed, nested subagents) across **Antigravity**, **Claude Code**, **Codex**, **OpenCode**, and **Cursor** *(reads private local session stores; upstream updates may require adjustments)* |
| **Clock** | Adaptive digital clock &amp; date |
| **Memory** | RAM usage &amp; DDR DIMM temperatures |
| **Network** | Live down/up speed &amp; session traffic |
| **Storage** | Local disk volumes &amp; NVMe temperatures |
| **Cooling** | Fan RPMs &amp; motherboard temperatures |
| **Spikes** | Recent CPU thermal spikes (`&ge; 70 °C`) with culprit process |

- **Multi-page panels, auto-switch &amp; 5 templates** — swipe horizontally (or `ArrowLeft` / `ArrowRight`) across up to 12 custom pages, auto-switch pages by foreground app, or load 1-click templates (**Default**, **Gaming**, **Mixer Desk**, **Minimal OLED**, **Creator &amp; Dev**). Changes sync live across paired devices over SSE.
- **iOS / Mobile Portrait PWA** — viewports `< 640px` switch to a vertical scrollable card stack with safe-area insets (`viewport-fit=cover`, `orientation: any`, Add to Home Screen ready).
- **Dynamic Pill &amp; Themes** — hover/tap top-center to reveal controls (auto-surfaces on thermal alerts), with **Dark**, **Pure Black OLED**, and **Light** themes.

---

## Platform Notes &amp; Optional Integrations

### Windows (Primary, Daily-Driven)
- Works out of the box without admin rights for GPU sensors, CPU load, RAM, local drives, network, processes, AI Agents, and the full Core Audio / SMTC Mixer.
- **Optional — Ring-0 CPU/Mobo sensors:** click **Admin** in the top Dynamic Pill on `localhost` (or right-click the tray icon &rarr; **Run as Administrator**) and install the signed [PawnIO](https://github.com/namazso/PawnIO.Setup/releases/latest) driver once for CPU temperature, package power, per-core clocks, DDR5 DIMM, and motherboard fan RPMs.
- **Optional — In-game FPS:** install RivaTuner Statistics Server (**RTSS**) for live FPS / frametime.
- **Optional — OBS Studio:** enable OBS WebSocket v5 (`Tools -> WebSocket Server Settings`) and optionally add `<data_dir>/obs.json`.
- **Autostart:** standard-user installs use `HKCU\Run`; elevated installs in `%ProgramFiles%\Sensr` can create an elevated logon Task Scheduler entry (`/RL HIGHEST`) via the tray or `sensr --install-autostart`.
- If your tablet cannot reach `http://<PC-IP>:3845`, allow inbound TCP `3845` on Private networks in Windows Defender Firewall (`setup.ps1` adds this when run as Admin).

### Linux *(Experimental — CI-Built &amp; Unit-Tested)*
- Built and unit-tested on GitHub Actions (`ubuntu-latest`), not yet soak-tested across every distro/hardware setup — bug reports and PRs welcome.
- Reads `/sys/class/hwmon`, `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`, optional `nvidia-smi` (temp/load/power), and `/sys/class/powercap` (RAPL). Note: on Linux 5.10+, reading RAPL `energy_uj` for CPU package power requires read permission (e.g., a udev rule or root).
- Optional CLI tools used if present: `pactl` (PipeWire/PulseAudio per-app mixer &amp; output switch), `playerctl` (MPRIS2 media controls &amp; local album art), `hyprctl` / `swaymsg` / `wlopm` / `xset` (display off), `hyprctl` / `xdotool` / `xprop` (foreground app).
- Run `sensr --install-autostart` to install a `systemd --user` service (or XDG desktop autostart fallback).

### macOS *(Experimental — CI-Built &amp; Unit-Tested)*
- Built and unit-tested on GitHub Actions (`macos-latest`, Apple Silicon `arm64`), not yet broadly tested on real Mac hardware — feedback welcome.
- Uses `sysctl`, `vm_stat`, `netstat`, `ioreg`, and `osascript` — zero root required.
- Supports **master volume, mic mute, and optional 1-tap output switching via `SwitchAudioSource`** (no per-app audio mixer or album art on macOS). Media controls detect running **Spotify** and **Apple Music** without auto-launching closed apps; optional `smctemp` / `osx-cpu-temp` enables CPU temperature reads. `Lock` uses `CGSession -suspend` / `Ctrl+Cmd+Q` (may require Accessibility permission).
- Run `sensr --install-autostart` to install a `LaunchAgent` (`~/Library/LaunchAgents/dev.sensr.agent.plist`).

---

## Configuration &amp; Storage

| Item | Default | Notes |
| --- | --- | --- |
| `PORT` env var | `3845` | HTTP + SSE listen port (IPv4 `0.0.0.0`); non-default ports use a port-scoped singleton lock |
| `SENSR_DATA_DIR` env var | *(OS default)* | Override directory for `auth.token`, layouts, history CSVs, spikes, and `obs.json` |
| `SENSR_DIST_DIR` env var | *(embedded)* | Optional dev override to serve `dist/` from disk instead of embedded assets |
| `auth.token` | `<data_dir>/auth.token` | Persistent 128-bit hex session secret (`0600` on Unix); rotate via **Revoke devices** or delete to revoke all paired devices |
| `obs.json` | `<data_dir>/obs.json` | Optional OBS WebSocket v5 config: `{ "host": "127.0.0.1", "port": 4455, "password": "" }` |
| `--no-auth` | off | Disable LAN pairing requirement (Host allowlist, CSRF checks, and localhost-only `/api/elevate` remain active) |
| `--silent` / `--no-open` | off | Start without opening a browser tab (used by autostart) |
| `--install-autostart` | — | Register Sensr to start at user login and exit |
| `--uninstall-autostart` | — | Remove autostart registration and exit |
| `--version` / `-V` | — | Print version (`sensr 1.5.0`) and exit |
| Windows data dir | `%APPDATA%\Sensr\` | Stores `auth.token`, `panel-layout.json`, `spikes.json`, `obs.json`, `history\YYYY-MM-DD.csv`, extracted probe |
| Linux data dir | `$XDG_CONFIG_HOME/sensr` | Defaults to `~/.config/sensr/` |
| macOS data dir | `~/Library/Application Support/Sensr` | Stores `auth.token`, layouts, history CSVs, spikes, and `obs.json` |

---

## Build from Source

### Linux &amp; macOS (Node.js 22+ &amp; Rust stable — no .NET required)

```sh
git clone https://github.com/Hryzleff/sensr.git
cd sensr
npm ci
npm run build
cd server
cargo build --release --locked
```

Binary output: `server/target/release/sensr`

### Windows (Node.js 22+, .NET 8 SDK &amp; Rust stable MSVC)

```powershell
git clone https://github.com/Hryzleff/sensr.git
cd sensr
npm ci
npm run build
cd probe
dotnet publish -c Release -o publish
cd ..\server
cargo build --release --locked
```

Binary output: `server/target/release/sensr.exe`

---

## Tech Stack

- **Host &amp; Server:** Pure std Rust HTTP/1.1 + SSE server, bundled SQLite reader (`rusqlite`) for read-only AI agent stores, built-in RFC 6455 OBS WebSocket v5 client (zero async runtime bloat), native OS backends (Win32/WinRT via `windows-rs`, Linux `/sys` + `/proc` + `libc`, macOS `sysctl` + `libc` + AppleScript).
- **Windows Sensor Probe:** Trimmed self-contained .NET 8 headless worker wrapping [LibreHardwareMonitorLib](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) (Windows only).
- **Frontend:** React 19, TypeScript, Vite, Tailwind CSS v4, shadcn/ui, Recharts, `uqr`.

## License

[MIT](LICENSE)
