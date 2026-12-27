// Interactive client-side demo backend for GitHub Pages (`VITE_DEMO=true`).
// Self-contained wire types match the Sensr v1.2.0 HTTP & SSE contract.

interface DemoCoreClock {
  id: string
  name: string
  mhz: number
}

interface DemoTempSensorRow {
  id: string
  hardware: string
  name: string
  value: number
  min: number | null
  max: number | null
}

interface DemoAudioSession {
  id: string
  name: string
  volume: number
  muted: boolean
}

interface DemoAudioOutput {
  id: string
  name: string
  active: boolean
}

interface DemoAudioState {
  volume: number
  muted: boolean
  micMuted: boolean
  hasMic: boolean
  outputs: DemoAudioOutput[]
  sessions: DemoAudioSession[]
}

interface DemoMediaSource {
  id: string
  name: string
  title: string
  playing: boolean
}

interface DemoMediaState {
  hasSession: boolean
  playing: boolean
  title: string
  artist: string
  app: string
  thumbVer: number
  sourceId: string
  sources: DemoMediaSource[]
}

interface DemoRtssInfo {
  active: boolean
  app: string
  fps: number
  frametimeMs: number
  min1PctFps: number | null
  api: string
}

interface DemoObsState {
  connected: boolean
  recording: boolean
  recordingPaused: boolean
  streaming: boolean
  replayBuffer: boolean
  scene: string
  scenes: string[]
}

interface DemoAiSubagent {
  id: string
  name: string
  status: "running" | "waiting"
}

interface DemoAiSession {
  id: string
  tool: string
  title: string
  project: string
  status: "active" | "background" | "done"
  updatedAgoSec: number
  cpuPct: number | null
  ramMb: number | null
  subagents?: DemoAiSubagent[]
}

interface DemoSnapshot {
  ts: number
  hardware: {
    cpu: string
    gpu: string
  }
  cpu: {
    tctl: number
    ccd: number
    load: number
    power: number
    fanRpm: number
    tjMax: number
    avgClockMhz: number
    clocks: DemoCoreClock[]
  }
  gpu: {
    core: number
    hotspot: number
    load: number
    power: number
    fanRpm: number
  }
  ram: {
    usedGb: number
    totalGb: number
    usedPct: number
  }
  network: {
    adapter: string
    downMbps: number
    upMbps: number
    downTotalGb: number
    upTotalGb: number
  }
  volumes: Array<{
    letter: string
    totalGb: number
    usedGb: number
    freeGb: number
    usedPct: number
  }>
  memory: Array<{ id: string; name: string; temp: number }>
  drives: Array<{ id: string; name: string; temp: number }>
  fans: Array<{ id: string; name: string; hardware: string; rpm: number }>
  mobo: Array<{ id: string; name: string; temp: number }>
  sensors: DemoTempSensorRow[]
  topProcesses: Array<{ name: string; cpuPct: number; ramMb: number; count: number }>
  spikes: Array<{
    ts: number
    peakTemp: number
    powerW: number
    cpuLoad: number
    topProcess: string
    topProcessCpu: number
    durationSec: number
  }>
  media: DemoMediaState
  audio: DemoAudioState
  alerts: Array<{ id: string; severity: "warning" | "critical"; title: string; detail: string }>
  foregroundApp: string | null
  rtss: DemoRtssInfo
  obs: DemoObsState
  aiSessions: DemoAiSession[]
}

interface DemoChartPoint {
  ts: number
  cpuTctl: number
  cpuTctlPeak?: number
  cpuCcd: number
  cpuPower: number
  cpuLoad: number
  gpuCore: number
  gpuHotspot: number
}

interface DemoMetricStats {
  min: number | null
  avg: number | null
  max: number | null
  p95: number | null
  count: number
}

interface DemoPanelWidgetItem {
  id: string
  col: number
  row: number
  colSpan: number
  rowSpan: number
}

interface DemoPanelPage {
  id: string
  name: string
  items: DemoPanelWidgetItem[]
  matchApps?: string[]
}

interface DemoPanelConfig {
  version: 2
  activePageId: string
  autoSwitch: boolean
  pages: DemoPanelPage[]
}

interface DemoTrack {
  title: string
  artist: string
  art: CoverVariant
}

interface DemoSourceSlot {
  id: string
  name: string
  playing: boolean
  trackIdx: number
  tracks: DemoTrack[]
}

type CoverVariant = "nightcall" | "sunset" | "neon" | "radio"

const DEMO_LAYOUT_STORAGE_KEY = "sensr-demo-layout-v3"

const DEFAULT_DEMO_LAYOUT: DemoPanelConfig = {
  version: 2,
  activePageId: "page-desk",
  autoSwitch: false,
  pages: [
    {
      id: "page-desk",
      name: "Desk",
      items: [
        { id: "cpu", col: 1, row: 1, colSpan: 4, rowSpan: 2 },
        { id: "gpu", col: 5, row: 1, colSpan: 4, rowSpan: 2 },
        { id: "system", col: 9, row: 1, colSpan: 4, rowSpan: 2 },
        { id: "chart", col: 1, row: 3, colSpan: 7, rowSpan: 4 },
        { id: "procs", col: 8, row: 3, colSpan: 5, rowSpan: 2 },
        { id: "deck", col: 8, row: 5, colSpan: 5, rowSpan: 2 },
      ],
    },
    {
      id: "page-mixer",
      name: "Mixer",
      items: [
        { id: "mixer", col: 1, row: 1, colSpan: 6, rowSpan: 4 },
        { id: "deck", col: 7, row: 1, colSpan: 6, rowSpan: 4 },
        { id: "cpu", col: 1, row: 5, colSpan: 3, rowSpan: 2 },
        { id: "gpu", col: 4, row: 5, colSpan: 3, rowSpan: 2 },
        { id: "ram", col: 7, row: 5, colSpan: 3, rowSpan: 2 },
        { id: "clock", col: 10, row: 5, colSpan: 3, rowSpan: 2 },
      ],
    },
    {
      id: "page-gaming-dev",
      name: "Gaming & Dev",
      items: [
        { id: "cpu", col: 1, row: 1, colSpan: 3, rowSpan: 2 },
        { id: "gpu", col: 4, row: 1, colSpan: 3, rowSpan: 2 },
        { id: "fps", col: 7, row: 1, colSpan: 3, rowSpan: 2 },
        { id: "network", col: 10, row: 1, colSpan: 3, rowSpan: 2 },
        { id: "actions", col: 1, row: 3, colSpan: 6, rowSpan: 2 },
        { id: "ai", col: 7, row: 3, colSpan: 6, rowSpan: 2 },
        { id: "deck", col: 1, row: 5, colSpan: 6, rowSpan: 2 },
        { id: "mixer", col: 7, row: 5, colSpan: 6, rowSpan: 2 },
      ],
    },
  ],
}

const COVER_PALETTES: Record<
  CoverVariant,
  { sky: [string, string, string, string]; sun: [string, string]; grid: string }
> = {
  nightcall: {
    sky: ["#0f172a", "#4c1d95", "#db2777", "#f97316"],
    sun: ["#fde047", "#f43f5e"],
    grid: "#22d3ee",
  },
  sunset: {
    sky: ["#1e1b4b", "#701a75", "#e11d48", "#fb923c"],
    sun: ["#fef08a", "#fb7185"],
    grid: "#38bdf8",
  },
  neon: {
    sky: ["#020617", "#1e3a8a", "#7c3aed", "#ec4899"],
    sun: ["#67e8f9", "#a855f7"],
    grid: "#f472b6",
  },
  radio: {
    sky: ["#09090b", "#164e63", "#0284c7", "#6366f1"],
    sun: ["#a5f3fc", "#818cf8"],
    grid: "#34d399",
  },
}

function buildCoverSvg(variant: CoverVariant): string {
  const p = COVER_PALETTES[variant]
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 400">
  <defs>
    <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="${p.sky[0]}"/>
      <stop offset="52%" stop-color="${p.sky[1]}"/>
      <stop offset="78%" stop-color="${p.sky[2]}"/>
      <stop offset="100%" stop-color="${p.sky[3]}"/>
    </linearGradient>
    <linearGradient id="sun" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="${p.sun[0]}"/>
      <stop offset="100%" stop-color="${p.sun[1]}"/>
    </linearGradient>
  </defs>
  <rect width="400" height="400" fill="url(#sky)"/>
  <circle cx="200" cy="215" r="88" fill="url(#sun)"/>
  <rect x="0" y="250" width="400" height="150" fill="#09090b" opacity="0.88"/>
  <g stroke="${p.grid}" stroke-width="1.5" opacity="0.45">
    <line x1="0" y1="265" x2="400" y2="265"/><line x1="0" y1="286" x2="400" y2="286"/>
    <line x1="0" y1="314" x2="400" y2="314"/><line x1="0" y1="350" x2="400" y2="350"/>
    <line x1="200" y1="250" x2="20" y2="400"/><line x1="200" y1="250" x2="110" y2="400"/>
    <line x1="200" y1="250" x2="200" y2="400"/><line x1="200" y1="250" x2="290" y2="400"/>
    <line x1="200" y1="250" x2="380" y2="400"/>
  </g>
</svg>`
}

function round1(v: number): number {
  return Math.round(v * 10) / 10
}

function clampVolume(v: number): number {
  return Math.max(0, Math.min(100, Math.round(v)))
}

function computeStats(points: DemoChartPoint[], key: keyof DemoChartPoint): DemoMetricStats {
  const vals: number[] = []
  for (const pt of points) {
    const v = pt[key]
    if (typeof v === "number" && Number.isFinite(v)) vals.push(v)
  }
  if (vals.length === 0) return { min: null, avg: null, max: null, p95: null, count: 0 }
  vals.sort((a, b) => a - b)
  let sum = 0
  for (const v of vals) sum += v
  const p95 = vals[Math.min(vals.length - 1, Math.floor(vals.length * 0.95))]
  return {
    min: round1(vals[0]),
    avg: round1(sum / vals.length),
    max: round1(vals[vals.length - 1]),
    p95: round1(p95),
    count: vals.length,
  }
}

function makeHistoryPoints(count: number, stepMs: number): DemoChartPoint[] {
  const now = Date.now()
  const pts: DemoChartPoint[] = []
  for (let i = count - 1; i >= 0; i--) {
    const ts = now - i * stepMs
    const phase = (count - i) / Math.max(1, count)
    const wave = Math.sin(phase * 18) * 6 + Math.sin(phase * 47) * 3.5
    const burst = i % 29 === 0 || i % 37 === 0 ? 12 : i % 13 === 0 ? 6 : 0
    const cpu = round1(56 + wave + burst)
    const ccd = round1(cpu - 2.4 + Math.cos(phase * 25) * 1.1)
    const gpu = round1(46 + Math.sin(phase * 9) * 3.5 + (burst > 8 ? 4 : 0))
    const hot = round1(gpu + 8.5 + Math.sin(phase * 15) * 1.5)
    const power = round1(52 + wave * 3.2 + burst * 2.5)
    const load = round1(Math.max(8, Math.min(92, 24 + wave * 2.8 + burst * 2.4)))
    pts.push({
      ts,
      cpuTctl: cpu,
      cpuTctlPeak: round1(cpu + (burst > 0 ? 3.2 : 1.1)),
      cpuCcd: ccd,
      cpuPower: power,
      cpuLoad: load,
      gpuCore: gpu,
      gpuHotspot: hot,
    })
  }
  return pts
}

function isValidStoredLayout(val: unknown): val is DemoPanelConfig | DemoPanelWidgetItem[] {
  if (Array.isArray(val)) return val.length <= 32
  if (val && typeof val === "object" && "pages" in val) {
    const pages = (val as { pages?: unknown }).pages
    return Array.isArray(pages) && pages.length >= 1 && pages.length <= 12
  }
  return false
}

function loadDemoLayout(): DemoPanelConfig | DemoPanelWidgetItem[] {
  try {
    const raw = localStorage.getItem(DEMO_LAYOUT_STORAGE_KEY)
    if (!raw) return structuredClone(DEFAULT_DEMO_LAYOUT)
    const parsed: unknown = JSON.parse(raw)
    if (isValidStoredLayout(parsed)) return parsed
  } catch {
    // fall through to default layout
  }
  return structuredClone(DEFAULT_DEMO_LAYOUT)
}

function saveDemoLayout(val: unknown): unknown {
  try {
    if (val === null) {
      localStorage.removeItem(DEMO_LAYOUT_STORAGE_KEY)
      return null
    }
    localStorage.setItem(DEMO_LAYOUT_STORAGE_KEY, JSON.stringify(val))
  } catch {
    // ignore storage quota errors
  }
  return val
}

function extractApiPath(input: RequestInfo | URL): URL | null {
  try {
    const raw =
      typeof input === "string"
        ? input
        : input instanceof URL
          ? input.href
          : input.url
    const u = new URL(raw, window.location.href)
    if (u.origin !== window.location.origin) return null
    if (u.pathname.startsWith("/api/")) return u
    const idx = u.pathname.indexOf("/api/")
    if (idx >= 0) {
      const normalized = new URL(u.href)
      normalized.pathname = u.pathname.slice(idx)
      return normalized
    }
    return null
  } catch {
    return null
  }
}

function isStreamUrl(rawUrl: string | URL): boolean {
  const u = extractApiPath(rawUrl)
  return u?.pathname === "/api/stream"
}

function isThumbUrl(rawUrl: unknown): boolean {
  if (typeof rawUrl !== "string") return false
  const u = extractApiPath(rawUrl)
  return u?.pathname === "/api/media/thumb"
}

async function readJsonBody(input: RequestInfo | URL, init?: RequestInit): Promise<unknown> {
  try {
    if (typeof init?.body === "string") {
      return JSON.parse(init.body)
    }
    if (init?.body instanceof Uint8Array || init?.body instanceof ArrayBuffer) {
      return JSON.parse(new TextDecoder().decode(init.body))
    }
    if (input instanceof Request) {
      const text = await input.clone().text()
      return text ? JSON.parse(text) : {}
    }
  } catch {
    // ignore invalid json
  }
  return {}
}

function jsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
    },
  })
}

let installed = false

export function installDemoMode(): void {
  if (installed || typeof window === "undefined") return
  installed = true

  const startedAt = Date.now()
  let tickN = 0
  let downTotalGb = 128.4
  let upTotalGb = 24.1
  let currentLayout: unknown = loadDemoLayout()

  const audioState: DemoAudioState = {
    volume: 68,
    muted: false,
    micMuted: false,
    hasMic: true,
    outputs: [
      { id: "out-dac", name: "Headphones (DAC)", active: true },
      { id: "out-spk", name: "Desk Speakers", active: false },
    ],
    sessions: [
      { id: "spotify.exe", name: "Spotify", volume: 82, muted: false },
      { id: "discord.exe", name: "Discord", volume: 74, muted: false },
      { id: "cyberpunk2077.exe", name: "Cyberpunk 2077", volume: 64, muted: false },
      { id: "chrome.exe", name: "Chrome", volume: 48, muted: false },
    ],
  }

  const mediaSources: DemoSourceSlot[] = [
    {
      id: "spotify",
      name: "Spotify",
      playing: true,
      trackIdx: 0,
      tracks: [
        { title: "Nightcall", artist: "Kavinsky", art: "nightcall" },
        { title: "Running in the Night", artist: "FM-84 · Ollie Wride", art: "sunset" },
        { title: "A Real Hero", artist: "College & Electric Youth", art: "neon" },
      ],
    },
    {
      id: "chrome",
      name: "Chrome",
      playing: false,
      trackIdx: 0,
      tracks: [
        { title: "Synthwave Radio 24/7", artist: "Lofi Girl · Live", art: "radio" },
        { title: "Outrun Drive Mix", artist: "Synthwave Radio · Live", art: "sunset" },
        { title: "Midnight Tokyo FM", artist: "Synthwave Radio · Live", art: "neon" },
      ],
    },
  ]

  let activeSourceId = "spotify"
  let thumbVer = 1

  const obsState: DemoObsState = {
    connected: true,
    recording: false,
    recordingPaused: false,
    streaming: false,
    replayBuffer: true,
    scene: "Gameplay",
    scenes: ["Gameplay", "Desk Cam", "BRB"],
  }

  function cloneObsState(): DemoObsState {
    return {
      connected: obsState.connected,
      recording: obsState.recording,
      recordingPaused: obsState.recordingPaused,
      streaming: obsState.streaming,
      replayBuffer: obsState.replayBuffer,
      scene: obsState.scene,
      scenes: [...obsState.scenes],
    }
  }

  function getActiveSource(): DemoSourceSlot {
    return mediaSources.find((s) => s.id === activeSourceId) ?? mediaSources[0]
  }

  function getCurrentCoverSvg(): string {
    const src = getActiveSource()
    const track = src.tracks[src.trackIdx] ?? src.tracks[0]
    return buildCoverSvg(track.art)
  }

  function getCurrentCoverDataUrl(): string {
    return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(getCurrentCoverSvg())}`
  }

  function cloneAudioState(): DemoAudioState {
    return {
      volume: audioState.volume,
      muted: audioState.muted,
      micMuted: audioState.micMuted,
      hasMic: audioState.hasMic,
      outputs: audioState.outputs.map((o) => ({ ...o })),
      sessions: audioState.sessions.map((s) => ({ ...s })),
    }
  }

  function cloneMediaState(): DemoMediaState {
    const active = getActiveSource()
    const track = active.tracks[active.trackIdx] ?? active.tracks[0]
    return {
      hasSession: true,
      playing: active.playing,
      title: track.title,
      artist: track.artist,
      app: active.name,
      thumbVer,
      sourceId: active.id,
      sources: mediaSources.map((s) => {
        const t = s.tracks[s.trackIdx] ?? s.tracks[0]
        return {
          id: s.id,
          name: s.name,
          title: t.title,
          playing: s.playing,
        }
      }),
    }
  }

  function makeSnapshot(): DemoSnapshot {
    tickN += 1
    const ts = Date.now()
    const s = Math.sin(tickN * 0.55)
    const c = Math.cos(tickN * 0.4)
    const cpuT = round1(58.4 + s * 2.1 + Math.sin(tickN * 0.17) * 0.8)
    const gpuT = round1(47.2 + c * 1.2)
    const gpuHot = round1(gpuT + 9.4)
    const cpuPwr = round1(56.2 + s * 7.4)
    const cpuLd = round1(Math.max(6, Math.min(95, 28.5 + s * 5.2)))
    const downMbps = round1(14.2 + Math.abs(s) * 9.5)
    const upMbps = round1(3.4 + Math.abs(c) * 2.1)
    downTotalGb += downMbps / 8000
    upTotalGb += upMbps / 8000
    const ramUsed = round1(16.4 + c * 0.2)
    const fps = round1(141.0 + Math.sin(tickN * 0.6) * 5.2 + Math.cos(tickN * 1.15) * 1.8)
    const frametimeMs = round1(1000 / fps)
    const min1PctFps = round1(113.0 + Math.sin(tickN * 0.45) * 3.8 + Math.cos(tickN * 0.9) * 1.2)

    return {
      ts,
      hardware: {
        cpu: "AMD Ryzen 7 7800X3D",
        gpu: "NVIDIA GeForce RTX 4080",
      },
      cpu: {
        tctl: cpuT,
        ccd: round1(cpuT - 2.6),
        load: cpuLd,
        power: cpuPwr,
        fanRpm: Math.round(1180 + s * 35),
        tjMax: 89,
        avgClockMhz: Math.round(4920 + s * 80),
        clocks: Array.from({ length: 8 }, (_, i) => ({
          id: `/amdcpu/0/clock/${i}`,
          name: `Core #${i + 1}`,
          mhz: Math.round(4850 + ((i * 73 + tickN * 19) % 210)),
        })),
      },
      gpu: {
        core: gpuT,
        hotspot: gpuHot,
        load: Math.round(22 + c * 4),
        power: Math.round(44 + c * 5),
        fanRpm: Math.round(820 + c * 18),
      },
      ram: {
        usedGb: ramUsed,
        totalGb: 32.0,
        usedPct: Math.round((ramUsed / 32.0) * 100),
      },
      network: {
        adapter: "Ethernet",
        downMbps,
        upMbps,
        downTotalGb: round1(downTotalGb),
        upTotalGb: round1(upTotalGb),
      },
      volumes: [
        { letter: "C:", totalGb: 1000, usedGb: 480, freeGb: 520, usedPct: 48 },
        { letter: "D:", totalGb: 2000, usedGb: 620, freeGb: 1380, usedPct: 31 },
      ],
      memory: [
        { id: "dimm0", name: "DIMM #1", temp: round1(40.5 + c * 0.3) },
        { id: "dimm1", name: "DIMM #2", temp: round1(41.2 + c * 0.3) },
      ],
      drives: [
        { id: "nvme0", name: "NVMe SSD 1TB", temp: 41.0 },
        { id: "nvme1", name: "NVMe SSD 2TB", temp: 38.5 },
      ],
      fans: [
        { id: "f1", name: "CPU Fan", hardware: "Motherboard", rpm: Math.round(1180 + s * 35) },
        { id: "f2", name: "Front Intake", hardware: "Motherboard", rpm: Math.round(920 + c * 15) },
        { id: "f3", name: "Rear Exhaust", hardware: "Motherboard", rpm: Math.round(860 + c * 12) },
      ],
      mobo: [
        { id: "m1", name: "VRM MOS", temp: 44.0 },
        { id: "m2", name: "Chipset", temp: 49.5 },
        { id: "m3", name: "System", temp: 36.0 },
        { id: "m4", name: "PCIe x16", temp: 39.0 },
      ],
      sensors: [
        {
          id: "s1",
          hardware: "AMD Ryzen 7 7800X3D",
          name: "Core (Tctl/Tdie)",
          value: cpuT,
          min: 44.2,
          max: 75.8,
        },
        {
          id: "s2",
          hardware: "NVIDIA GeForce RTX 4080",
          name: "GPU Core",
          value: gpuT,
          min: 38.0,
          max: 66.5,
        },
        {
          id: "s3",
          hardware: "NVIDIA GeForce RTX 4080",
          name: "GPU Hot Spot",
          value: gpuHot,
          min: 45.0,
          max: 76.2,
        },
        {
          id: "s4",
          hardware: "NVMe SSD 1TB",
          name: "Composite",
          value: 41.0,
          min: 36.0,
          max: 46.0,
        },
      ],
      topProcesses: [
        { name: "Cyberpunk2077.exe", cpuPct: round1(16.4 + s * 2.4), ramMb: 4820, count: 1 },
        { name: "chrome.exe", cpuPct: round1(4.8 + Math.abs(c) * 1.1), ramMb: 2140, count: 14 },
        { name: "obs64.exe", cpuPct: 3.1, ramMb: 640, count: 1 },
        { name: "Discord.exe", cpuPct: 1.8, ramMb: 512, count: 4 },
        { name: "Spotify.exe", cpuPct: 1.2, ramMb: 420, count: 5 },
        { name: "Code.exe", cpuPct: 0.9, ramMb: 890, count: 6 },
        { name: "steamwebhelper.exe", cpuPct: 0.5, ramMb: 380, count: 4 },
        { name: "explorer.exe", cpuPct: 0.3, ramMb: 195, count: 1 },
      ],
      spikes: [
        {
          ts: ts - 180_000,
          peakTemp: 75.8,
          powerW: 84,
          cpuLoad: 78,
          topProcess: "Cyberpunk2077.exe",
          topProcessCpu: 48.2,
          durationSec: 9,
        },
        {
          ts: ts - 640_000,
          peakTemp: 72.4,
          powerW: 79,
          cpuLoad: 64,
          topProcess: "chrome.exe",
          topProcessCpu: 22.5,
          durationSec: 4,
        },
      ],
      media: cloneMediaState(),
      audio: cloneAudioState(),
      alerts: [],
      foregroundApp: "Cyberpunk2077",
      rtss: {
        active: true,
        app: "Cyberpunk2077",
        fps,
        frametimeMs,
        min1PctFps,
        api: "DX12",
      },
      obs: cloneObsState(),
      aiSessions: [
        {
          id: "antigravity-sensr",
          tool: "Antigravity",
          title: "Cross-Platform Host & Swipe Physics",
          project: "Cross-Platform Host & Swipe Physics",
          status: "active",
          updatedAgoSec: (tickN % 6) + 1,
          cpuPct: round1(4.2 + Math.abs(s) * 2.1),
          ramMb: 418,
          subagents: [
            { id: "sub-linux", name: "linux-v14", status: "running" },
            { id: "sub-macos", name: "macos-v14", status: "running" },
            { id: "sub-verifier", name: "verifier", status: "waiting" },
          ],
        },
        {
          id: "antigravity-ci-watch",
          tool: "Antigravity",
          title: "Release v1.4 CI Watch",
          project: "Release v1.4 CI Watch",
          status: "background",
          updatedAgoSec: 12 + (tickN % 9),
          cpuPct: 0.4,
          ramMb: 192,
        },
        {
          id: "opencode-shader",
          tool: "OpenCode",
          title: "Fix WebGPU shadow cascade bias",
          project: "Fix WebGPU shadow cascade bias",
          status: "done",
          updatedAgoSec: 48,
          cpuPct: null,
          ramMb: null,
        },
      ],
    }
  }

  function buildHistory(range: string) {
    let count = 120
    let stepMs = 30_000
    let files = 1
    let totalSamples = 720
    switch (range) {
      case "1h":
        count = 120
        stepMs = 30_000
        files = 1
        totalSamples = 720
        break
      case "24h":
        count = 144
        stepMs = 600_000
        files = 2
        totalSamples = 17_280
        break
      case "7d":
        count = 168
        stepMs = 3_600_000
        files = 7
        totalSamples = 120_960
        break
      case "30d":
        count = 180
        stepMs = 14_400_000
        files = 30
        totalSamples = 518_400
        break
      default:
        break
    }
    const points = makeHistoryPoints(count, stepMs)
    return {
      range,
      files,
      totalSamples,
      fromTs: points[0]?.ts ?? null,
      toTs: points[points.length - 1]?.ts ?? null,
      stats: {
        cpuTctl: computeStats(points, "cpuTctl"),
        cpuCcd: computeStats(points, "cpuCcd"),
        cpuPower: computeStats(points, "cpuPower"),
        gpuCore: computeStats(points, "gpuCore"),
        gpuHotspot: computeStats(points, "gpuHotspot"),
      },
      points,
    }
  }

  // --- SSE stream registry & mock EventSource ---
  const activeStreams = new Set<DemoEventSource>()

  function broadcastSse(eventType: string, payload: unknown): void {
    const serialized = JSON.stringify(payload)
    for (const stream of activeStreams) {
      if (stream.readyState === 1) {
        stream.dispatchEvent(new MessageEvent(eventType, { data: serialized }))
      }
    }
  }

  class DemoEventSource extends EventTarget {
    static readonly CONNECTING = 0
    static readonly OPEN = 1
    static readonly CLOSED = 2

    readonly CONNECTING = 0
    readonly OPEN = 1
    readonly CLOSED = 2
    readonly url: string
    readonly withCredentials: boolean

    readyState = 0
    onopen: ((this: EventSource, ev: Event) => unknown) | null = null
    onmessage: ((this: EventSource, ev: MessageEvent) => unknown) | null = null
    onerror: ((this: EventSource, ev: Event) => unknown) | null = null

    private initTimer: number | null = null
    private tickTimer: number | null = null

    constructor(url: string, init?: EventSourceInit) {
      super()
      this.url = url
      this.withCredentials = Boolean(init?.withCredentials)
      activeStreams.add(this)

      const buffer = makeHistoryPoints(60, 1000)
      this.initTimer = window.setTimeout(() => {
        if (this.readyState === 2) return
        this.readyState = 1
        const openEv = new Event("open")
        this.onopen?.call(this as unknown as EventSource, openEv)
        this.dispatchEvent(openEv)

        const initSnap = makeSnapshot()
        this.dispatchEvent(
          new MessageEvent("init", {
            data: JSON.stringify({ snapshot: initSnap, buffer }),
          })
        )
        this.dispatchEvent(
          new MessageEvent("layout", {
            data: JSON.stringify(currentLayout),
          })
        )

        this.tickTimer = window.setInterval(() => {
          if (this.readyState !== 1) return
          const snap = makeSnapshot()
          const point: DemoChartPoint = {
            ts: snap.ts,
            cpuTctl: snap.cpu.tctl,
            cpuCcd: snap.cpu.ccd,
            cpuPower: snap.cpu.power,
            cpuLoad: snap.cpu.load,
            gpuCore: snap.gpu.core,
            gpuHotspot: snap.gpu.hotspot,
          }
          this.dispatchEvent(
            new MessageEvent("tick", {
              data: JSON.stringify({ snapshot: snap, point }),
            })
          )
        }, 1000)
      }, 30)
    }

    close(): void {
      if (this.initTimer !== null) {
        window.clearTimeout(this.initTimer)
        this.initTimer = null
      }
      if (this.tickTimer !== null) {
        window.clearInterval(this.tickTimer)
        this.tickTimer = null
      }
      this.readyState = 2
      activeStreams.delete(this)
    }
  }

  const NativeEventSource = window.EventSource
  if (typeof NativeEventSource === "function") {
    window.EventSource = new Proxy(NativeEventSource, {
      construct(target, args: [string | URL, EventSourceInit?]) {
        const [rawUrl, init] = args
        if (isStreamUrl(rawUrl)) {
          return new DemoEventSource(String(rawUrl), init)
        }
        return new target(rawUrl, init)
      },
    }) as typeof EventSource
  } else {
    window.EventSource = DemoEventSource as unknown as typeof EventSource
  }

  // --- Intercept <img> requests for /api/media/thumb so static GitHub Pages shows crisp SVG cover art ---
  const origSetAttribute = Element.prototype.setAttribute
  Element.prototype.setAttribute = function (name: string, value: string): void {
    if (this instanceof HTMLImageElement && name.toLowerCase() === "src" && isThumbUrl(value)) {
      origSetAttribute.call(this, name, getCurrentCoverDataUrl())
      return
    }
    origSetAttribute.call(this, name, value)
  }

  const imgSrcDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "src")
  if (imgSrcDesc?.set && imgSrcDesc.get) {
    const origSet = imgSrcDesc.set
    const origGet = imgSrcDesc.get
    Object.defineProperty(HTMLImageElement.prototype, "src", {
      configurable: true,
      enumerable: imgSrcDesc.enumerable ?? true,
      get() {
        return origGet.call(this)
      },
      set(value: string) {
        origSet.call(this, isThumbUrl(value) ? getCurrentCoverDataUrl() : value)
      },
    })
  }

  // --- Intercept window.fetch for /api/* ---
  const nativeFetch = window.fetch.bind(window)
  window.fetch = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const apiUrl = extractApiPath(input)
    if (!apiUrl) {
      return nativeFetch(input, init)
    }

    const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase()
    const path = apiUrl.pathname

    if (method === "GET" && path === "/api/health") {
      return jsonResponse({
        ok: true,
        uptimeSec: 1842 + Math.floor((Date.now() - startedAt) / 1000),
        rssMb: 28.4,
        heapMb: 12.1,
        sseClients: Math.max(1, activeStreams.size),
        probeOk: true,
        elevated: true,
        pawnioInstalled: true,
        lastError: null,
        lanUrl: "http://192.168.1.42:3845",
        port: 3845,
        authEnabled: false,
      })
    }

    if (method === "POST" && path === "/api/pair-code") {
      return jsonResponse({
        ok: true,
        authEnabled: false,
        lanUrl: "http://192.168.1.42:3845",
      })
    }

    if (method === "POST" && path === "/api/auth/rotate") {
      return jsonResponse({ ok: true })
    }

    if (method === "GET" && path === "/api/current") {
      return jsonResponse(makeSnapshot())
    }

    if (method === "GET" && path === "/api/history") {
      const range = apiUrl.searchParams.get("range") || "1h"
      return jsonResponse(buildHistory(range))
    }

    if (method === "GET" && path === "/api/layout") {
      return jsonResponse(currentLayout)
    }

    if (method === "POST" && path === "/api/layout") {
      const body = await readJsonBody(input, init)
      if (body !== null && !isValidStoredLayout(body)) {
        return jsonResponse({ ok: false, error: "invalid layout" }, 400)
      }
      currentLayout = saveDemoLayout(body)
      broadcastSse("layout", currentLayout)
      return jsonResponse({ ok: true })
    }

    if (method === "GET" && path === "/api/media/thumb") {
      return new Response(getCurrentCoverSvg(), {
        status: 200,
        headers: {
          "Content-Type": "image/svg+xml; charset=utf-8",
          "Cache-Control": "no-store",
        },
      })
    }

    if (method === "POST" && path === "/api/control/audio") {
      const body = (await readJsonBody(input, init)) as {
        volume?: unknown
        mute?: unknown
        micMute?: unknown
        appId?: unknown
        outputId?: unknown
      }

      if (typeof body.outputId === "string" && body.outputId.length > 0) {
        const exists = audioState.outputs.some((o) => o.id === body.outputId)
        if (exists) {
          for (const out of audioState.outputs) {
            out.active = out.id === body.outputId
          }
        }
      }

      if (typeof body.appId === "string" && body.appId.length > 0) {
        const targetId = body.appId.toLowerCase()
        const session = audioState.sessions.find((s) => s.id.toLowerCase() === targetId)
        if (session) {
          if (typeof body.volume === "number" && Number.isFinite(body.volume)) {
            session.volume = clampVolume(body.volume)
            if (session.volume > 0) session.muted = false
          }
          if (typeof body.mute === "boolean") {
            session.muted = body.mute
          }
        }
      } else {
        if (typeof body.volume === "number" && Number.isFinite(body.volume)) {
          audioState.volume = clampVolume(body.volume)
          if (audioState.volume > 0) audioState.muted = false
        }
        if (typeof body.mute === "boolean") {
          audioState.muted = body.mute
        }
      }

      if (typeof body.micMute === "boolean") {
        audioState.micMuted = body.micMute
      }

      const nextAudio = cloneAudioState()
      broadcastSse("audio", nextAudio)
      return jsonResponse({ ok: true, audio: nextAudio })
    }

    if (method === "POST" && path === "/api/control/media") {
      const body = (await readJsonBody(input, init)) as {
        action?: unknown
        sourceId?: unknown
      }
      const action = typeof body.action === "string" ? body.action : ""
      const active = getActiveSource()

      switch (action) {
        case "toggle":
          active.playing = !active.playing
          break
        case "next":
          active.trackIdx = (active.trackIdx + 1) % active.tracks.length
          thumbVer += 1
          break
        case "prev":
          active.trackIdx = (active.trackIdx - 1 + active.tracks.length) % active.tracks.length
          thumbVer += 1
          break
        case "select": {
          if (typeof body.sourceId === "string" && body.sourceId.length > 0) {
            const found = mediaSources.find((s) => s.id === body.sourceId)
            if (found && found.id !== activeSourceId) {
              activeSourceId = found.id
              thumbVer += 1
            }
          }
          break
        }
        default:
          return jsonResponse({ ok: false, error: "unknown action" }, 400)
      }

      const nextMedia = cloneMediaState()
      broadcastSse("media", nextMedia)
      return jsonResponse({ ok: true, media: nextMedia })
    }

    if (method === "POST" && path === "/api/action") {
      const body = (await readJsonBody(input, init)) as {
        action?: unknown
        scene?: unknown
      }
      const action = typeof body.action === "string" ? body.action : ""

      switch (action) {
        case "obs_record": {
          obsState.recording = !obsState.recording
          if (!obsState.recording) obsState.recordingPaused = false
          const nextObs = cloneObsState()
          broadcastSse("obs", nextObs)
          return jsonResponse({ ok: true, obs: nextObs })
        }
        case "obs_stream": {
          obsState.streaming = !obsState.streaming
          const nextObs = cloneObsState()
          broadcastSse("obs", nextObs)
          return jsonResponse({ ok: true, obs: nextObs })
        }
        case "obs_replay": {
          obsState.replayBuffer = !obsState.replayBuffer
          const nextObs = cloneObsState()
          broadcastSse("obs", nextObs)
          return jsonResponse({ ok: true, obs: nextObs })
        }
        case "obs_save_replay": {
          const nextObs = cloneObsState()
          broadcastSse("obs", nextObs)
          return jsonResponse({ ok: true, obs: nextObs })
        }
        case "obs_scene": {
          if (typeof body.scene === "string" && obsState.scenes.includes(body.scene)) {
            obsState.scene = body.scene
          }
          const nextObs = cloneObsState()
          broadcastSse("obs", nextObs)
          return jsonResponse({ ok: true, obs: nextObs })
        }
        case "lock":
        case "monitor_off":
        case "sleep":
          return jsonResponse({ ok: true, obs: cloneObsState() })
        default:
          return jsonResponse({ ok: false, error: "unknown action" }, 400)
      }
    }

    if (method === "POST" && path === "/api/elevate") {
      return jsonResponse({ ok: true })
    }

    return jsonResponse({ ok: false, error: "not found" }, 404)
  }
}
