export type RangeKey = "live" | "1h" | "24h" | "7d" | "30d"
export type ThemeMode = "light" | "dark" | "oled"
export type ViewMode = "full" | "panel"

export interface CoreClock {
  id: string
  name: string
  mhz: number
}

export interface TempSensorRow {
  id: string
  hardware: string
  name: string
  value: number
  min: number | null
  max: number | null
}

export interface RamStats {
  usedGb: number
  totalGb: number
  usedPct: number
}

export interface NetworkInfo {
  adapter: string
  downMbps: number
  upMbps: number
  downTotalGb: number | null
  upTotalGb: number | null
}

export interface DiskVolume {
  letter: string
  totalGb: number
  usedGb: number
  freeGb: number
  usedPct: number
}

export interface ProcEntry {
  name: string
  cpuPct: number
  ramMb: number
  count: number
}

export interface SpikeEvent {
  ts: number
  peakTemp: number
  powerW: number | null
  cpuLoad: number | null
  topProcess: string
  topProcessCpu: number
  durationSec: number
}

export interface MediaSource {
  id: string
  name: string
  title: string
  playing: boolean
}

export interface MediaState {
  hasSession: boolean
  playing: boolean
  title: string
  artist: string
  app: string
  thumbVer: number
  sourceId?: string
  sources?: MediaSource[]
}

export interface AudioSession {
  id: string
  name: string
  volume: number
  muted: boolean
}

export interface AudioOutput {
  id: string
  name: string
  active: boolean
}

export interface AudioState {
  volume: number
  muted: boolean
  micMuted: boolean
  hasMic: boolean
  sessions?: AudioSession[]
  outputs?: AudioOutput[]
}

export type MediaAction = "toggle" | "next" | "prev" | "select"

export interface AudioPatch {
  volume?: number
  mute?: boolean
  micMute?: boolean
  appId?: string
  outputId?: string
}

export interface RtssInfo {
  active: boolean
  app: string
  fps: number
  frametimeMs: number
  min1PctFps?: number | null
  api: string
}

export interface ObsState {
  connected: boolean
  recording: boolean
  recordingPaused: boolean
  streaming: boolean
  replayBuffer: boolean
  scene: string
  scenes: string[]
}

export interface AiSubagent {
  id: string
  name: string
  status: "running" | "waiting"
}

export type AiSessionStatus = "active" | "background" | "done"

export interface AiSession {
  id: string
  tool: string
  title?: string
  project: string
  status: AiSessionStatus | "recent" | string
  updatedAgoSec: number
  cpuPct?: number | null
  ramMb?: number | null
  subagents?: AiSubagent[]
}

export type SystemAction =
  | "lock"
  | "monitor_off"
  | "sleep"
  | "obs_record"
  | "obs_stream"
  | "obs_replay"
  | "obs_save_replay"
  | "obs_scene"

export interface ThermalAlert {
  id: string
  severity: "warning" | "critical"
  title: string
  detail: string
}

export interface Snapshot {
  ts: number
  hardware: {
    cpu: string
    gpu: string
  }
  cpu: {
    tctl: number | null
    ccd: number | null
    load: number | null
    power: number | null
    fanRpm: number | null
    tjMax: number
    avgClockMhz: number | null
    clocks: CoreClock[]
  }
  gpu: {
    core: number | null
    hotspot: number | null
    load: number | null
    power: number | null
    fanRpm: number | null
  }
  ram: RamStats
  network: NetworkInfo
  volumes: DiskVolume[]
  memory: Array<{ id: string; name: string; temp: number }>
  drives: Array<{ id: string; name: string; temp: number }>
  fans: Array<{ id: string; name: string; hardware: string; rpm: number }>
  mobo: Array<{ id: string; name: string; temp: number }>
  sensors: TempSensorRow[]
  topProcesses: ProcEntry[]
  spikes: SpikeEvent[]
  media: MediaState
  audio: AudioState
  alerts: ThermalAlert[]
  foregroundApp?: string | null
  rtss?: RtssInfo
  obs?: ObsState
  aiSessions?: AiSession[]
}

export interface ChartPoint {
  ts: number
  cpuTctl: number | null
  cpuTctlPeak?: number | null
  cpuCcd: number | null
  cpuPower: number | null
  cpuLoad: number | null
  gpuCore: number | null
  gpuHotspot: number | null
}

export interface MetricStats {
  min: number | null
  avg: number | null
  max: number | null
  p95: number | null
  count: number
}

export interface HistoryResponse {
  range: string
  files: number
  totalSamples: number
  fromTs: number | null
  toTs: number | null
  stats: {
    cpuTctl?: MetricStats
    cpuCcd?: MetricStats
    cpuPower?: MetricStats
    gpuCore?: MetricStats
    gpuHotspot?: MetricStats
  }
  points: ChartPoint[]
}

export interface HealthResponse {
  ok: boolean
  uptimeSec: number
  rssMb: number
  heapMb: number
  sseClients: number
  probeOk: boolean
  elevated: boolean
  pawnioInstalled: boolean
  lastError: string | null
  lanUrl?: string
  port?: number
  authEnabled?: boolean
  pairUrl?: string
}
