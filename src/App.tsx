import * as React from "react"
import { cn } from "cn"
import {
  AlertTriangleIcon,
  ArrowDownIcon,
  ArrowUpIcon,
  CpuIcon,
  FanIcon,
  FlameIcon,
  GaugeIcon,
  HardDriveIcon,
  MemoryStickIcon,
  NetworkIcon,
  ShieldIcon,
  ZapIcon,
} from "lucide-react"
import {
  Area,
  AreaChart,
  CartesianGrid,
  ReferenceLine,
  XAxis,
  YAxis,
} from "recharts"

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from "@/components/ui/chart"
import { Progress } from "@/components/ui/progress"
import { Separator } from "@/components/ui/separator"
import { Skeleton } from "@/components/ui/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { DynamicPill } from "@/components/DynamicPill"
import { PanelView } from "@/components/PanelView"
import { QrDialog } from "@/components/QrDialog"
import { StreamDeckCard } from "@/components/StreamDeckCard"
import { deckStore } from "@/lib/deckStore"
import { panelLayoutStore } from "@/lib/panelLayout"
import type {
  AudioPatch,
  AudioState,
  ChartPoint,
  HealthResponse,
  HistoryResponse,
  MediaAction,
  MediaState,
  MetricStats,
  ObsState,
  RangeKey,
  Snapshot,
  SystemAction,
  ThemeMode,
  ViewMode,
} from "./types"

const RANGE_OPTIONS: Array<{ value: RangeKey; label: string }> = [
  { value: "live", label: "Live" },
  { value: "1h", label: "1h" },
  { value: "24h", label: "24h" },
  { value: "7d", label: "7d" },
  { value: "30d", label: "30d" },
]

const TEMP_CHART_CONFIG = {
  cpuTctl: { label: "CPU Tctl/Tdie", color: "var(--chart-1)" },
  cpuTctlPeak: { label: "CPU Peak", color: "var(--thermal-hot)" },
  cpuCcd: { label: "CPU CCD1", color: "var(--chart-2)" },
  gpuCore: { label: "GPU Core", color: "var(--chart-3)" },
  gpuHotspot: { label: "GPU Hot Spot", color: "var(--chart-4)" },
} satisfies ChartConfig

const POWER_CHART_CONFIG = {
  cpuPower: { label: "CPU Power (W)", color: "var(--chart-5)" },
  cpuLoad: { label: "CPU Load (%)", color: "var(--chart-3)" },
} satisfies ChartConfig

type ThermalTone = "cool" | "warm" | "hot"

function getThermalTone(temp: number | null, warmAt = 70, hotAt = 85): ThermalTone {
  if (temp === null) return "cool"
  if (temp >= hotAt) return "hot"
  if (temp >= warmAt) return "warm"
  return "cool"
}

function getThermalLabel(tone: ThermalTone): string {
  if (tone === "hot") return "Hot"
  if (tone === "warm") return "Warm"
  return "Normal"
}

function formatTemp(v: number | null | undefined): string {
  return v == null ? "—" : `${v.toFixed(1)} °C`
}

function formatMbps(v: number): string {
  if (v >= 100) return `${Math.round(v)} Mbps`
  if (v >= 1) return `${v.toFixed(1)} Mbps`
  return `${(v * 1000).toFixed(0)} Kbps`
}

function formatTimeAxis(ts: number, range: RangeKey): string {
  const d = new Date(ts)
  if (range === "live") {
    return d.toLocaleTimeString("en-GB", {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    })
  }
  if (range === "1h" || range === "24h") {
    return d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
  }
  return d.toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  })
}

function computeClientStats(points: ChartPoint[], key: keyof ChartPoint): MetricStats {
  const vals = points
    .map((p) => p[key])
    .filter((v): v is number => typeof v === "number" && Number.isFinite(v))
  if (vals.length === 0) return { min: null, avg: null, max: null, p95: null, count: 0 }
  vals.sort((a, b) => a - b)
  const sum = vals.reduce((acc, v) => acc + v, 0)
  const p95 = vals[Math.min(vals.length - 1, Math.floor(vals.length * 0.95))]
  return {
    min: Math.round(vals[0] * 10) / 10,
    avg: Math.round((sum / vals.length) * 10) / 10,
    max: Math.round(vals[vals.length - 1] * 10) / 10,
    p95: Math.round(p95 * 10) / 10,
    count: vals.length,
  }
}

function ThermalBadge({
  temp,
  warmAt = 70,
  hotAt = 85,
}: {
  temp: number | null
  warmAt?: number
  hotAt?: number
}) {
  const tone = getThermalTone(temp, warmAt, hotAt)
  return (
    <Badge variant={tone === "hot" ? "destructive" : "secondary"}>
      <span
        className={cn(
          "size-1.5 rounded-full",
          tone === "cool" && "bg-thermal-cool",
          tone === "warm" && "bg-thermal-warm",
          tone === "hot" && "bg-thermal-hot"
        )}
      />
      {getThermalLabel(tone)}
    </Badge>
  )
}

function safeGetStorage(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function safeSetStorage(key: string, value: string): void {
  try {
    localStorage.setItem(key, value)
  } catch {
    // ignore storage errors in restricted WebViews
  }
}

export default function App() {
  const [theme, setTheme] = React.useState<ThemeMode>(() => {
    const saved = (safeGetStorage("sensr-theme") ??
      safeGetStorage("sysmon-theme")) as ThemeMode | null
    return saved === "light" || saved === "dark" || saved === "oled" ? saved : "dark"
  })
  const [viewMode, setViewMode] = React.useState<ViewMode>(() => {
    const saved = (safeGetStorage("sensr-view") ??
      safeGetStorage("sysmon-view")) as ViewMode | null
    return saved === "panel" || saved === "full" ? saved : "panel"
  })
  const [qrOpen, setQrOpen] = React.useState(() => {
    const params = new URLSearchParams(window.location.search)
    if (params.get("qr") === "1") {
      params.delete("qr")
      const nextUrl =
        window.location.pathname + (params.toString() ? `?${params.toString()}` : "")
      window.history.replaceState({}, "", nextUrl)
      return true
    }
    return false
  })
  const [paused, setPaused] = React.useState(false)
  const [range, setRange] = React.useState<RangeKey>("live")
  const [chartMode, setChartMode] = React.useState<"temp" | "power">("temp")
  const [snapshot, setSnapshot] = React.useState<Snapshot | null>(null)
  const [livePoints, setLivePoints] = React.useState<ChartPoint[]>([])
  const [frametimePoints, setFrametimePoints] = React.useState<number[]>([])
  const [history, setHistory] = React.useState<HistoryResponse | null>(null)
  const [historyLoading, setHistoryLoading] = React.useState(false)
  const [connected, setConnected] = React.useState(false)
  const [streamError, setStreamError] = React.useState<string | null>(null)
  const [authExpired, setAuthExpired] = React.useState(false)
  const [health, setHealth] = React.useState<HealthResponse | null>(null)

  const lastRtssAppRef = React.useRef<string>("")

  // Serialized + per-target coalesced audio control queue & optimistic lock window
  const audioInFlightRef = React.useRef(false)
  const audioQueueRef = React.useRef<Map<string, AudioPatch>>(new Map())
  const optimisticAudioUntilRef = React.useRef(0)

  React.useEffect(() => {
    const root = document.documentElement
    root.classList.remove("dark", "oled")
    if (theme === "dark") root.classList.add("dark")
    if (theme === "oled") root.classList.add("dark", "oled")
    safeSetStorage("sensr-theme", theme)
  }, [theme])

  React.useEffect(() => {
    safeSetStorage("sensr-view", viewMode)
  }, [viewMode])

  const fetchHealth = React.useCallback(async () => {
    try {
      const res = await fetch("/api/health")
      if (res.status === 401) {
        setAuthExpired(true)
        setConnected(false)
        return
      }
      if (res.ok) {
        setAuthExpired(false)
        setHealth((await res.json()) as HealthResponse)
      }
    } catch {
      // ignore transient network errors
    }
  }, [])

  const cycleTheme = React.useCallback(() => {
    setTheme((prev) => (prev === "dark" ? "oled" : prev === "oled" ? "light" : "dark"))
  }, [])

  // Real-time SSE stream (1s)
  React.useEffect(() => {
    if (paused || authExpired) {
      return
    }
    const es = new EventSource("/api/stream")

    es.onopen = () => {
      setConnected(true)
      setStreamError(null)
    }

    es.addEventListener("init", (ev) => {
      try {
        const data = JSON.parse((ev as MessageEvent).data) as {
          snapshot: Snapshot
          buffer: ChartPoint[]
        }
        setSnapshot(data.snapshot)
        deckStore.setAudio(data.snapshot.audio)
        deckStore.setMedia(data.snapshot.media)
        setLivePoints(data.buffer)
        if (data.snapshot.rtss?.active && data.snapshot.rtss.frametimeMs > 0) {
          lastRtssAppRef.current = data.snapshot.rtss.app
          setFrametimePoints([data.snapshot.rtss.frametimeMs])
        } else {
          lastRtssAppRef.current = ""
          setFrametimePoints([])
        }
        setConnected(true)
        setStreamError(null)
        void fetchHealth()
      } catch {
        // ignore
      }
    })

    es.addEventListener("tick", (ev) => {
      try {
        const data = JSON.parse((ev as MessageEvent).data) as {
          snapshot: Snapshot
          point: ChartPoint
        }
        const holdAudio =
          audioInFlightRef.current ||
          audioQueueRef.current.size > 0 ||
          Date.now() < optimisticAudioUntilRef.current
        setSnapshot(data.snapshot)
        if (!holdAudio) {
          deckStore.setAudio(data.snapshot.audio)
        }
        deckStore.setMedia(data.snapshot.media)
        setLivePoints((prev) => {
          const next = [...prev, data.point]
          return next.length > 300 ? next.slice(next.length - 300) : next
        })
        const rtss = data.snapshot.rtss
        if (rtss?.active && rtss.frametimeMs > 0) {
          const changedApp = lastRtssAppRef.current !== rtss.app
          lastRtssAppRef.current = rtss.app
          setFrametimePoints((prev) => {
            const base = changedApp ? [] : prev
            const next = [...base, rtss.frametimeMs]
            return next.length > 40 ? next.slice(next.length - 40) : next
          })
        } else if (lastRtssAppRef.current !== "") {
          lastRtssAppRef.current = ""
          setFrametimePoints([])
        }
        setConnected(true)
        setStreamError(null)
      } catch {
        // ignore
      }
    })

    es.addEventListener("audio", (ev) => {
      try {
        if (
          audioInFlightRef.current ||
          audioQueueRef.current.size > 0 ||
          Date.now() < optimisticAudioUntilRef.current
        ) {
          return
        }
        const nextAudio = JSON.parse((ev as MessageEvent).data) as AudioState
        deckStore.setAudio(nextAudio)
      } catch {
        // ignore
      }
    })

    es.addEventListener("media", (ev) => {
      try {
        const nextMedia = JSON.parse((ev as MessageEvent).data) as MediaState
        deckStore.setMedia(nextMedia)
      } catch {
        // ignore
      }
    })

    es.addEventListener("obs", (ev) => {
      try {
        const nextObs = JSON.parse((ev as MessageEvent).data) as ObsState
        setSnapshot((prev) => (prev ? { ...prev, obs: nextObs } : prev))
      } catch {
        // ignore
      }
    })

    es.addEventListener("layout", (ev) => {
      try {
        const nextLayout = JSON.parse((ev as MessageEvent).data) as unknown
        panelLayoutStore.applyServerLayout(nextLayout)
      } catch {
        // ignore
      }
    })

    es.addEventListener("status", (ev) => {
      try {
        const data = JSON.parse((ev as MessageEvent).data) as { ok: boolean; error?: string }
        if (!data.ok) setStreamError(data.error || "Sensor probe unavailable")
      } catch {
        // ignore
      }
    })

    es.onerror = () => {
      setConnected(false)
      if (es.readyState === EventSource.CLOSED) {
        void fetchHealth()
      }
    }
    return () => {
      es.close()
      setConnected(false)
    }
  }, [paused, authExpired, fetchHealth])

  const loadHistory = React.useCallback(async (targetRange: RangeKey) => {
    if (targetRange === "live") return
    setHistoryLoading(true)
    try {
      const res = await fetch(`/api/history?range=${targetRange}`)
      if (res.status === 401) {
        setAuthExpired(true)
        return
      }
      if (res.ok) setHistory((await res.json()) as HistoryResponse)
    } finally {
      setHistoryLoading(false)
    }
  }, [])

  React.useEffect(() => {
    if (range === "live") return
    let cancelled = false
    fetch(`/api/history?range=${range}`)
      .then(async (res) => {
        if (cancelled) return
        if (res.status === 401) {
          setAuthExpired(true)
          return
        }
        if (res.ok) {
          const data = (await res.json()) as HistoryResponse
          if (!cancelled) setHistory(data)
        }
      })
      .catch(() => {
        // ignore transient network errors
      })
    return () => {
      cancelled = true
    }
  }, [range])

  React.useEffect(() => {
    let cancelled = false
    const poll = () => {
      fetch("/api/health")
        .then(async (res) => {
          if (cancelled) return
          if (res.status === 401) {
            setAuthExpired(true)
            setConnected(false)
            return
          }
          if (res.ok) {
            const data = (await res.json()) as HealthResponse
            if (!cancelled) {
              setAuthExpired(false)
              setHealth(data)
            }
          }
        })
        .catch(() => {
          // ignore transient network errors
        })
    }
    poll()
    const id = setInterval(poll, 15000)
    return () => {
      cancelled = true
      clearInterval(id)
    }
  }, [])

  const isHistoryLoading = historyLoading || (range !== "live" && history?.range !== range)

  const handleSwitchToFull = React.useCallback(() => {
    setViewMode("full")
  }, [])

  const handleElevate = React.useCallback(async () => {
    try {
      await fetch("/api/elevate", {
        method: "POST",
        headers: { "X-Sensr-Requested": "1" },
      })
    } catch {
      // process restarts with UAC
    }
  }, [])

  const handleSystemAction = React.useCallback(
    async (action: SystemAction, scene?: string) => {
      try {
        const res = await fetch("/api/action", {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "X-Sensr-Requested": "1",
          },
          body: JSON.stringify(scene ? { action, scene } : { action }),
        })
        if (res.status === 401) {
          setAuthExpired(true)
          return
        }
        if (res.ok) {
          const body = (await res.json()) as { ok?: boolean; obs?: ObsState }
          if (body.obs) {
            const nextObs = body.obs
            setSnapshot((prev) => (prev ? { ...prev, obs: nextObs } : prev))
          }
        }
      } catch {
        // ignore
      }
    },
    []
  )

  const handleMediaAction = React.useCallback(
    async (action: MediaAction, sourceId?: string) => {
      if (action === "toggle") {
        deckStore.updateMedia((prev) => (prev ? { ...prev, playing: !prev.playing } : prev))
      } else if (action === "select" && sourceId) {
        deckStore.updateMedia((prev) => {
          if (!prev) return prev
          const matched = prev.sources?.find((s) => s.id === sourceId)
          return {
            ...prev,
            sourceId,
            ...(matched
              ? {
                  app: matched.name,
                  title: matched.title || prev.title,
                  playing: matched.playing,
                }
              : {}),
          }
        })
      }
      try {
        const res = await fetch("/api/control/media", {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "X-Sensr-Requested": "1",
          },
          body: JSON.stringify(sourceId ? { action, sourceId } : { action }),
        })
        if (res.status === 401) {
          setAuthExpired(true)
          return
        }
        if (res.ok) {
          const body = (await res.json()) as { media?: MediaState }
          if (body.media) {
            deckStore.setMedia(body.media)
          }
        }
      } catch {
        // ignore
      }
    },
    []
  )

  const flushAudioQueue = React.useCallback(async () => {
    if (audioInFlightRef.current) return
    audioInFlightRef.current = true
    try {
      while (audioQueueRef.current.size > 0) {
        const nextEntry = audioQueueRef.current.entries().next().value as
          | [string, AudioPatch]
          | undefined
        if (!nextEntry) break
        const [key, payload] = nextEntry
        audioQueueRef.current.delete(key)
        try {
          const res = await fetch("/api/control/audio", {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              "X-Sensr-Requested": "1",
            },
            body: JSON.stringify(payload),
          })
          if (res.status === 401) {
            setAuthExpired(true)
            audioQueueRef.current.clear()
            break
          }
          if (res.ok) {
            const body = (await res.json()) as { audio?: AudioState }
            if (body.audio && audioQueueRef.current.size === 0) {
              deckStore.setAudio(body.audio)
            }
          }
        } catch {
          // Continue draining remaining targets so audioQueueRef never stays stuck non-empty
        }
      }
    } finally {
      audioInFlightRef.current = false
      optimisticAudioUntilRef.current = Date.now() + 250
    }
  }, [])

  const handleAudioChange = React.useCallback(
    (patch: AudioPatch) => {
      optimisticAudioUntilRef.current = Date.now() + 700
      let autoUnmute = false
      deckStore.updateAudio((prev) => {
        if (!prev) return prev
        if (patch.outputId !== undefined) {
          return {
            ...prev,
            outputs: prev.outputs?.map((o) => ({
              ...o,
              active: o.id === patch.outputId,
            })),
          }
        }
        if (patch.appId !== undefined) {
          return {
            ...prev,
            sessions: prev.sessions?.map((s) => {
              if (s.id !== patch.appId) return s
              const next = { ...s }
              if (patch.volume !== undefined) {
                next.volume = patch.volume
                if (patch.volume > 0 && s.muted && patch.mute === undefined) {
                  next.muted = false
                  autoUnmute = true
                }
              }
              if (patch.mute !== undefined) next.muted = patch.mute
              return next
            }),
          }
        }
        const nextAudio = { ...prev }
        if (patch.volume !== undefined) {
          nextAudio.volume = patch.volume
          if (patch.volume > 0 && prev.muted && patch.mute === undefined) {
            nextAudio.muted = false
            autoUnmute = true
          }
        }
        if (patch.mute !== undefined) nextAudio.muted = patch.mute
        if (patch.micMute !== undefined) nextAudio.micMuted = patch.micMute
        return nextAudio
      })

      const key =
        patch.outputId !== undefined
          ? "output"
          : patch.appId !== undefined
            ? `app:${patch.appId}`
            : "master"
      const prevQueued = audioQueueRef.current.get(key)
      const merged: AudioPatch = {
        ...(prevQueued ?? {}),
        ...patch,
        ...(autoUnmute ? { mute: false } : {}),
      }
      if (
        patch.volume !== undefined &&
        patch.volume > 0 &&
        patch.mute === undefined &&
        merged.mute === true
      ) {
        delete merged.mute
      }
      audioQueueRef.current.set(key, merged)
      void flushAudioQueue()
    },
    [flushAudioQueue]
  )

  const activePoints = range === "live" ? livePoints : (history?.points ?? [])
  const activeCpuStats: MetricStats = React.useMemo(() => {
    if (range === "live") return computeClientStats(livePoints, "cpuTctl")
    return history?.stats?.cpuTctl ?? { min: null, avg: null, max: null, p95: null, count: 0 }
  }, [range, livePoints, history])

  const activeGpuStats: MetricStats = React.useMemo(() => {
    if (range === "live") return computeClientStats(livePoints, "gpuCore")
    return history?.stats?.gpuCore ?? { min: null, avg: null, max: null, p95: null, count: 0 }
  }, [range, livePoints, history])

  const cpuTemp = snapshot?.cpu.tctl ?? null
  const cpuTone = getThermalTone(cpuTemp, 72, 85)
  const cpuPctOfTjMax =
    cpuTemp != null ? Math.min(100, Math.round((cpuTemp / (snapshot?.cpu.tjMax || 95)) * 100)) : 0
  const gpuTemp = snapshot?.gpu.core ?? null
  const gpuPctOfMax = gpuTemp != null ? Math.min(100, Math.round(gpuTemp)) : 0
  const alerts = snapshot?.alerts ?? []
  const cpuAlert = alerts.some((a) => a.id.startsWith("cpu"))
  const gpuAlert = alerts.some((a) => a.id.startsWith("gpu"))

  const lanUrl = health?.lanUrl || window.location.origin
  const isLocalHost =
    window.location.hostname === "127.0.0.1" ||
    window.location.hostname === "localhost" ||
    window.location.hostname === "::1" ||
    window.location.hostname === "[::1]"
  const elevateHandler = isLocalHost ? () => void handleElevate() : undefined

  if (authExpired) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-background p-6 text-foreground">
        <Card className="w-full max-w-sm">
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <ShieldIcon className="size-4 text-thermal-warm" />
              Session expired
            </CardTitle>
            <CardDescription>
              This device is no longer paired with Sensr. Scan the QR code from the host PC to
              re-pair.
            </CardDescription>
          </CardHeader>
          <CardFooter>
            <Button className="w-full" onClick={() => window.location.reload()}>
              Reload &amp; Pair
            </Button>
          </CardFooter>
        </Card>
      </div>
    )
  }

  if (viewMode === "panel") {
    return (
      <>
        <PanelView
          snapshot={snapshot}
          connected={connected}
          streamError={streamError}
          range={range}
          onRangeChange={setRange}
          activePoints={activePoints}
          frametimePoints={frametimePoints}
          cpuStats={activeCpuStats}
          theme={theme}
          onCycleTheme={cycleTheme}
          onSwitchToFull={handleSwitchToFull}
          onOpenQr={() => setQrOpen(true)}
          onElevate={elevateHandler}
          health={health}
          onMediaAction={handleMediaAction}
          onAudioChange={handleAudioChange}
          onSystemAction={handleSystemAction}
        />
        <QrDialog
          open={qrOpen}
          onOpenChange={setQrOpen}
          url={lanUrl}
          healthLoaded={health !== null}
          isLocalHost={isLocalHost}
          authEnabled={health?.authEnabled ?? true}
        />
      </>
    )
  }

  return (
    <div className="min-h-screen bg-background text-foreground">
      <DynamicPill
        mode="full"
        connected={connected}
        streamError={streamError}
        alerts={alerts}
        theme={theme}
        onCycleTheme={cycleTheme}
        onToggleMode={() => setViewMode("panel")}
        onOpenQr={() => setQrOpen(true)}
        onElevate={elevateHandler}
        paused={paused}
        onTogglePause={() => setPaused((p) => !p)}
        showRefresh={range !== "live"}
        refreshing={isHistoryLoading}
        onRefresh={() => void loadHistory(range)}
        health={health}
      />
      <QrDialog
        open={qrOpen}
        onOpenChange={setQrOpen}
        url={lanUrl}
        healthLoaded={health !== null}
        isLocalHost={isLocalHost}
        authEnabled={health?.authEnabled ?? true}
      />

      <div className="mx-auto flex max-w-7xl flex-col gap-5 px-4 py-5 sm:px-6 lg:px-8">
        {/* Active Thermal Alerts */}
        {alerts.length > 0 && (
          <Alert variant="destructive">
            <AlertTriangleIcon />
            <AlertTitle>{alerts.map((a) => a.title).join(" · ")}</AlertTitle>
            <AlertDescription>{alerts.map((a) => a.detail).join(" · ")}</AlertDescription>
          </Alert>
        )}

        {streamError && (
          <Alert variant="destructive">
            <AlertTriangleIcon />
            <AlertTitle>Sensor probe unavailable</AlertTitle>
            <AlertDescription>{streamError}</AlertDescription>
          </Alert>
        )}

        {health && !health.elevated && (
          <Alert>
            <ShieldIcon />
            <AlertTitle>CPU &amp; fan sensors need Administrator</AlertTitle>
            <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
              <span>
                {isLocalHost
                  ? "GPU, RAM, drives, processes and media work as-is. Elevate once for full sensors."
                  : "GPU, RAM, drives, processes and media work as-is. Elevate once on the host PC for full sensors."}
              </span>
              {elevateHandler && (
                <Button size="xs" variant="secondary" onClick={elevateHandler}>
                  Restart as Admin
                </Button>
              )}
            </AlertDescription>
          </Alert>
        )}

        {health && health.elevated && !health.pawnioInstalled && (
          <Alert>
            <AlertTriangleIcon />
            <AlertTitle>PawnIO driver not installed</AlertTitle>
            <AlertDescription>
              Windows requires the signed PawnIO driver for CPU &amp; motherboard sensors.{" "}
              <a
                href="https://github.com/namazso/PawnIO.Setup/releases/latest"
                target="_blank"
                rel="noreferrer"
                className="underline underline-offset-2"
              >
                Download PawnIO
              </a>
            </AlertDescription>
          </Alert>
        )}

        {/* Primary KPI Row */}
        <section className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          {/* CPU Temp Card */}
          <Card className={cn(cpuAlert && "ring-2 ring-thermal-hot")}>
            <CardHeader>
              <CardDescription className="flex items-center gap-1.5">
                <CpuIcon className="size-3.5" />
                CPU Tctl/Tdie
              </CardDescription>
              <CardTitle
                className={cn(
                  "text-3xl font-semibold tracking-tight tabular-nums",
                  cpuTone === "hot" && "text-thermal-hot",
                  cpuTone === "warm" && "text-thermal-warm"
                )}
              >
                {snapshot ? formatTemp(cpuTemp) : <Skeleton className="h-9 w-28" />}
              </CardTitle>
              <CardAction>
                <ThermalBadge temp={cpuTemp} warmAt={72} hotAt={85} />
              </CardAction>
            </CardHeader>
            <CardContent className="flex flex-1 flex-col justify-center gap-2">
              <Progress value={cpuPctOfTjMax} max={100} />
              <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                <span>CCD1: {formatTemp(snapshot?.cpu.ccd)}</span>
                <span>TjMax: {snapshot?.cpu.tjMax ?? 95} °C</span>
              </div>
            </CardContent>
            <CardFooter className="justify-between text-xs text-muted-foreground tabular-nums">
              <span>Load: {snapshot?.cpu.load != null ? `${snapshot.cpu.load}%` : "—"}</span>
              <span>
                {snapshot?.cpu.avgClockMhz != null
                  ? `${(snapshot.cpu.avgClockMhz / 1000).toFixed(2)} GHz`
                  : "—"}
              </span>
            </CardFooter>
          </Card>

          {/* GPU Temp Card */}
          <Card className={cn(gpuAlert && "ring-2 ring-thermal-hot")}>
            <CardHeader>
              <CardDescription className="flex items-center gap-1.5">
                <FlameIcon className="size-3.5" />
                GPU Core
              </CardDescription>
              <CardTitle className="text-3xl font-semibold tracking-tight tabular-nums">
                {snapshot ? formatTemp(gpuTemp) : <Skeleton className="h-9 w-28" />}
              </CardTitle>
              <CardAction>
                <ThermalBadge temp={gpuTemp} warmAt={75} hotAt={83} />
              </CardAction>
            </CardHeader>
            <CardContent className="flex flex-1 flex-col justify-center gap-2">
              <Progress value={gpuPctOfMax} max={100} />
              <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                <span>Hot Spot: {formatTemp(snapshot?.gpu.hotspot)}</span>
                <span>
                  Fan: {snapshot?.gpu.fanRpm != null ? `${snapshot.gpu.fanRpm} RPM` : "—"}
                </span>
              </div>
            </CardContent>
            <CardFooter className="justify-between text-xs text-muted-foreground tabular-nums">
              <span>Load: {snapshot?.gpu.load != null ? `${snapshot.gpu.load}%` : "—"}</span>
              <span>{snapshot?.gpu.power != null ? `${snapshot.gpu.power} W` : "—"}</span>
            </CardFooter>
          </Card>

          {/* Power & Cooling Card */}
          <Card>
            <CardHeader>
              <CardDescription className="flex items-center gap-1.5">
                <ZapIcon className="size-3.5" />
                Power &amp; Cooling
              </CardDescription>
              <CardTitle className="text-3xl font-semibold tracking-tight tabular-nums">
                {snapshot ? (
                  snapshot.cpu.power != null ? `${snapshot.cpu.power.toFixed(1)} W` : "—"
                ) : (
                  <Skeleton className="h-9 w-28" />
                )}
              </CardTitle>
              <CardAction>
                <Badge
                  variant={snapshot?.cpu.fanRpm === 0 ? "destructive" : "outline"}
                  className="font-mono tabular-nums"
                >
                  <FanIcon data-icon="inline-start" />
                  {snapshot?.cpu.fanRpm != null ? `${snapshot.cpu.fanRpm} RPM` : "—"}
                </Badge>
              </CardAction>
            </CardHeader>
            <CardContent className="flex flex-1 flex-col justify-center gap-2">
              <Progress
                value={
                  snapshot?.cpu.power != null
                    ? Math.min(
                        100,
                        Math.round(
                          (snapshot.cpu.power /
                            Math.max(150, Math.ceil(snapshot.cpu.power / 25) * 25)) *
                            100
                        )
                      )
                    : 0
                }
                max={100}
              />
              <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                <span>
                  {snapshot?.ram ? `RAM: ${snapshot.ram.usedGb}/${snapshot.ram.totalGb} GB` : "RAM: —"}
                </span>
                <span>{snapshot?.ram ? `${Math.round(snapshot.ram.usedPct)}%` : "—"}</span>
              </div>
            </CardContent>
            <CardFooter className="justify-between text-xs text-muted-foreground tabular-nums">
              <span className="flex items-center gap-1">
                <ArrowDownIcon className="size-3 text-chart-3" />
                {formatMbps(snapshot?.network.downMbps ?? 0)}
              </span>
              <span className="flex items-center gap-1">
                <ArrowUpIcon className="size-3 text-chart-5" />
                {formatMbps(snapshot?.network.upMbps ?? 0)}
              </span>
            </CardFooter>
          </Card>

          {/* Period Stats Card */}
          <Card>
            <CardHeader>
              <CardDescription className="flex items-center gap-1.5">
                <GaugeIcon className="size-3.5" />
                CPU ({RANGE_OPTIONS.find((o) => o.value === range)?.label})
              </CardDescription>
              <CardTitle className="text-3xl font-semibold tracking-tight tabular-nums">
                {activeCpuStats.max != null ? formatTemp(activeCpuStats.max) : "—"}
              </CardTitle>
              <CardAction>
                <Badge variant="secondary">Peak</Badge>
              </CardAction>
            </CardHeader>
            <CardContent className="grid grid-cols-3 gap-2 text-xs tabular-nums">
              <div className="flex flex-col gap-0.5 rounded-md border bg-muted/40 px-2 py-1.5">
                <span className="text-muted-foreground">Min</span>
                <span className="font-medium">{formatTemp(activeCpuStats.min)}</span>
              </div>
              <div className="flex flex-col gap-0.5 rounded-md border bg-muted/40 px-2 py-1.5">
                <span className="text-muted-foreground">Avg</span>
                <span className="font-medium">{formatTemp(activeCpuStats.avg)}</span>
              </div>
              <div className="flex flex-col gap-0.5 rounded-md border bg-muted/40 px-2 py-1.5">
                <span className="text-muted-foreground">P95</span>
                <span className="font-medium">{formatTemp(activeCpuStats.p95)}</span>
              </div>
            </CardContent>
            <CardFooter className="justify-between text-xs text-muted-foreground tabular-nums">
              <span>GPU peak: {formatTemp(activeGpuStats.max)}</span>
              <span>{activeCpuStats.count.toLocaleString("en-US")} pts</span>
            </CardFooter>
          </Card>
        </section>

        {/* Chart + Right Control/Process Column */}
        <section className="grid gap-4 lg:grid-cols-12">
          {/* Main Realtime / History Chart */}
          <Card className="lg:col-span-8">
            <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div className="flex flex-col gap-0.5">
                <CardTitle>{chartMode === "temp" ? "Thermals" : "Power & Load"}</CardTitle>
                {range !== "live" && (
                  <CardDescription>
                    {history
                      ? `${history.files}d · ${history.totalSamples.toLocaleString("en-US")} pts`
                      : "Loading…"}
                  </CardDescription>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <ToggleGroup
                  variant="outline"
                  size="sm"
                  spacing={0}
                  value={[chartMode]}
                  onValueChange={(vals) => {
                    const next = vals[0] as "temp" | "power" | undefined
                    if (next) setChartMode(next)
                  }}
                >
                  <ToggleGroupItem value="temp">°C</ToggleGroupItem>
                  <ToggleGroupItem value="power">W / %</ToggleGroupItem>
                </ToggleGroup>

                <ToggleGroup
                  variant="outline"
                  size="sm"
                  spacing={0}
                  value={[range]}
                  onValueChange={(vals) => {
                    const next = vals[0] as RangeKey | undefined
                    if (next) setRange(next)
                  }}
                >
                  {RANGE_OPTIONS.map((opt) => (
                    <ToggleGroupItem key={opt.value} value={opt.value}>
                      {opt.label}
                    </ToggleGroupItem>
                  ))}
                </ToggleGroup>
              </div>
            </CardHeader>

            <CardContent>
              {activePoints.length === 0 ? (
                <div className="flex h-72 items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground">
                  {isHistoryLoading ? "Loading…" : "Waiting for data…"}
                </div>
              ) : chartMode === "temp" ? (
                <ChartContainer config={TEMP_CHART_CONFIG} className="aspect-auto h-72 w-full">
                  <AreaChart data={activePoints} margin={{ top: 10, right: 12, left: -12, bottom: 0 }}>
                    <defs>
                      <linearGradient id="fillCpuTctl" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="5%" stopColor="var(--color-cpuTctl)" stopOpacity={0.35} />
                        <stop offset="95%" stopColor="var(--color-cpuTctl)" stopOpacity={0.02} />
                      </linearGradient>
                      <linearGradient id="fillGpuCore" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="5%" stopColor="var(--color-gpuCore)" stopOpacity={0.25} />
                        <stop offset="95%" stopColor="var(--color-gpuCore)" stopOpacity={0.02} />
                      </linearGradient>
                    </defs>
                    <CartesianGrid vertical={false} strokeDasharray="3 3" />
                    <XAxis
                      dataKey="ts"
                      tickLine={false}
                      axisLine={false}
                      tickMargin={8}
                      minTickGap={36}
                      tickFormatter={(v) => formatTimeAxis(Number(v), range)}
                    />
                    <YAxis
                      tickLine={false}
                      axisLine={false}
                      domain={[25, 100]}
                      tickFormatter={(v) => `${v}°`}
                    />
                    <ReferenceLine
                      y={95}
                      stroke="var(--thermal-hot)"
                      strokeDasharray="4 4"
                      strokeOpacity={0.5}
                    />
                    <ChartTooltip
                      content={
                        <ChartTooltipContent
                          labelFormatter={(_, payload) => {
                            const ts = payload?.[0]?.payload?.ts as number | undefined
                            return ts
                              ? new Date(ts).toLocaleString("en-GB", {
                                  day: "2-digit",
                                  month: "2-digit",
                                  hour: "2-digit",
                                  minute: "2-digit",
                                  second: "2-digit",
                                })
                              : ""
                          }}
                        />
                      }
                    />
                    <ChartLegend content={<ChartLegendContent />} />
                    <Area
                      type="monotone"
                      dataKey="cpuTctl"
                      stroke="var(--color-cpuTctl)"
                      fill="url(#fillCpuTctl)"
                      strokeWidth={2}
                      dot={false}
                      isAnimationActive={false}
                    />
                    {range !== "live" && (
                      <Area
                        type="monotone"
                        dataKey="cpuTctlPeak"
                        stroke="var(--color-cpuTctlPeak)"
                        fill="none"
                        strokeWidth={1.25}
                        strokeDasharray="3 3"
                        dot={false}
                        isAnimationActive={false}
                      />
                    )}
                    <Area
                      type="monotone"
                      dataKey="cpuCcd"
                      stroke="var(--color-cpuCcd)"
                      fill="none"
                      strokeWidth={1.5}
                      dot={false}
                      isAnimationActive={false}
                    />
                    <Area
                      type="monotone"
                      dataKey="gpuCore"
                      stroke="var(--color-gpuCore)"
                      fill="url(#fillGpuCore)"
                      strokeWidth={1.75}
                      dot={false}
                      isAnimationActive={false}
                    />
                    <Area
                      type="monotone"
                      dataKey="gpuHotspot"
                      stroke="var(--color-gpuHotspot)"
                      fill="none"
                      strokeWidth={1.25}
                      strokeDasharray="2 2"
                      dot={false}
                      isAnimationActive={false}
                    />
                  </AreaChart>
                </ChartContainer>
              ) : (
                <ChartContainer config={POWER_CHART_CONFIG} className="aspect-auto h-72 w-full">
                  <AreaChart data={activePoints} margin={{ top: 10, right: 12, left: -12, bottom: 0 }}>
                    <defs>
                      <linearGradient id="fillCpuPower" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="5%" stopColor="var(--color-cpuPower)" stopOpacity={0.35} />
                        <stop offset="95%" stopColor="var(--color-cpuPower)" stopOpacity={0.02} />
                      </linearGradient>
                    </defs>
                    <CartesianGrid vertical={false} strokeDasharray="3 3" />
                    <XAxis
                      dataKey="ts"
                      tickLine={false}
                      axisLine={false}
                      tickMargin={8}
                      minTickGap={36}
                      tickFormatter={(v) => formatTimeAxis(Number(v), range)}
                    />
                    <YAxis tickLine={false} axisLine={false} />
                    <ChartTooltip
                      content={
                        <ChartTooltipContent
                          labelFormatter={(_, payload) => {
                            const ts = payload?.[0]?.payload?.ts as number | undefined
                            return ts ? new Date(ts).toLocaleTimeString("en-GB") : ""
                          }}
                        />
                      }
                    />
                    <ChartLegend content={<ChartLegendContent />} />
                    <Area
                      type="monotone"
                      dataKey="cpuPower"
                      stroke="var(--color-cpuPower)"
                      fill="url(#fillCpuPower)"
                      strokeWidth={2}
                      dot={false}
                      isAnimationActive={false}
                    />
                    <Area
                      type="monotone"
                      dataKey="cpuLoad"
                      stroke="var(--color-cpuLoad)"
                      fill="none"
                      strokeWidth={1.75}
                      dot={false}
                      isAnimationActive={false}
                    />
                  </AreaChart>
                </ChartContainer>
              )}
            </CardContent>

            <CardFooter className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground tabular-nums">
              <span>
                Updated {snapshot ? new Date(snapshot.ts).toLocaleTimeString("en-GB") : "—"}
              </span>
              <span>TjMax {snapshot?.cpu.tjMax ?? 95} °C</span>
            </CardFooter>
          </Card>

          {/* Right Column: Mini Stream Deck + Top 5 Processes */}
          <div className="flex flex-col gap-4 lg:col-span-4">
            <StreamDeckCard
              onMediaAction={handleMediaAction}
              onAudioChange={handleAudioChange}
            />

            <Card className="flex-1">
              <CardHeader>
                <CardTitle className="text-sm">Top Processes</CardTitle>
              </CardHeader>
              <CardContent className="flex flex-col gap-2.5">
                {(snapshot?.topProcesses ?? []).length === 0 ? (
                  <p className="text-xs text-muted-foreground">Sampling…</p>
                ) : (
                  snapshot!.topProcesses.slice(0, 5).map((p) => (
                    <div key={p.name} className="flex flex-col gap-1 tabular-nums">
                      <div className="flex items-center justify-between gap-2 text-xs">
                        <span className="truncate font-medium">
                          {p.name.replace(/\.exe$/i, "")}
                          {p.count > 1 && (
                            <span className="ml-1 text-muted-foreground">×{p.count}</span>
                          )}
                        </span>
                        <div className="flex shrink-0 items-center gap-2 font-mono">
                          <span className="text-muted-foreground">{p.ramMb} MB</span>
                          <span className="w-12 text-right font-semibold">
                            {p.cpuPct.toFixed(1)}%
                          </span>
                        </div>
                      </div>
                      <Progress value={Math.min(100, p.cpuPct)} max={100} />
                    </div>
                  ))
                )}
              </CardContent>
            </Card>
          </div>
        </section>

        {/* Bottom Details Tabs */}
        <Tabs defaultValue="subsystems">
          <TabsList>
            <TabsTrigger value="subsystems">Subsystems</TabsTrigger>
            <TabsTrigger value="spikes">
              Spikes ({snapshot?.spikes.length ?? 0})
            </TabsTrigger>
            <TabsTrigger value="cores">Cores ({snapshot?.cpu.clocks.length ?? 0})</TabsTrigger>
            <TabsTrigger value="all">Sensors ({snapshot?.sensors.length ?? 0})</TabsTrigger>
          </TabsList>

          <TabsContent value="subsystems" className="pt-2">
            <div className="grid gap-4 md:grid-cols-3">
              {/* Network & RAM */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-2 text-sm">
                    <NetworkIcon className="size-4 text-muted-foreground" />
                    Network &amp; Memory
                  </CardTitle>
                  <CardDescription>{snapshot?.network.adapter || "Ethernet"}</CardDescription>
                </CardHeader>
                <CardContent className="flex flex-col gap-3 tabular-nums">
                  <div className="grid grid-cols-2 gap-2 text-xs">
                    <div className="flex flex-col gap-0.5 rounded-lg border bg-muted/30 p-2.5">
                      <span className="flex items-center gap-1 text-muted-foreground">
                        <ArrowDownIcon className="size-3 text-chart-3" />
                        Down
                      </span>
                      <span className="font-mono text-sm font-semibold">
                        {formatMbps(snapshot?.network.downMbps ?? 0)}
                      </span>
                      {snapshot?.network.downTotalGb != null && (
                        <span className="text-[11px] text-muted-foreground">
                          {snapshot.network.downTotalGb} GB
                        </span>
                      )}
                    </div>
                    <div className="flex flex-col gap-0.5 rounded-lg border bg-muted/30 p-2.5">
                      <span className="flex items-center gap-1 text-muted-foreground">
                        <ArrowUpIcon className="size-3 text-chart-5" />
                        Up
                      </span>
                      <span className="font-mono text-sm font-semibold">
                        {formatMbps(snapshot?.network.upMbps ?? 0)}
                      </span>
                      {snapshot?.network.upTotalGb != null && (
                        <span className="text-[11px] text-muted-foreground">
                          {snapshot.network.upTotalGb} GB
                        </span>
                      )}
                    </div>
                  </div>

                  <Separator />

                  <div className="flex flex-col gap-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <span className="flex items-center gap-1.5 text-muted-foreground">
                        <MemoryStickIcon className="size-3.5" />
                        RAM
                      </span>
                      <span className="font-mono font-medium">
                        {snapshot
                          ? `${snapshot.ram.usedGb} / ${snapshot.ram.totalGb} GB (${snapshot.ram.usedPct}%)`
                          : "—"}
                      </span>
                    </div>
                    <Progress value={snapshot?.ram.usedPct ?? 0} max={100} />
                  </div>

                  {(snapshot?.memory ?? []).map((m) => (
                    <div key={m.id} className="flex items-center justify-between text-xs">
                      <span className="text-muted-foreground">{m.name}</span>
                      <div className="flex items-center gap-2">
                        <span className="font-mono">{m.temp.toFixed(1)} °C</span>
                        <ThermalBadge temp={m.temp} warmAt={52} hotAt={65} />
                      </div>
                    </div>
                  ))}
                </CardContent>
              </Card>

              {/* Volumes + Drive Temps */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-2 text-sm">
                    <HardDriveIcon className="size-4 text-muted-foreground" />
                    Storage
                  </CardTitle>
                </CardHeader>
                <CardContent className="flex flex-col gap-3 tabular-nums">
                  {(snapshot?.volumes ?? []).map((v) => (
                    <div key={v.letter} className="flex flex-col gap-1">
                      <div className="flex items-center justify-between text-xs">
                        <span className="font-medium">{v.letter}</span>
                        <span className="font-mono text-muted-foreground">
                          {v.freeGb} GB free / {v.totalGb} GB ({Math.round(v.usedPct)}%)
                        </span>
                      </div>
                      <Progress value={v.usedPct} max={100} />
                    </div>
                  ))}
                  {snapshot && snapshot.drives.length > 0 && (
                    <>
                      <Separator />
                      <div className="flex flex-col gap-1.5">
                        {snapshot.drives.map((d) => (
                          <div
                            key={d.id}
                            className="flex items-center justify-between gap-2 text-xs"
                          >
                            <span className="truncate text-muted-foreground">{d.name}</span>
                            <div className="flex shrink-0 items-center gap-2">
                              <span className="font-mono">{d.temp.toFixed(1)} °C</span>
                              <ThermalBadge temp={d.temp} warmAt={60} hotAt={75} />
                            </div>
                          </div>
                        ))}
                      </div>
                    </>
                  )}
                </CardContent>
              </Card>

              {/* Fans & Mobo */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-2 text-sm">
                    <FanIcon className="size-4 text-muted-foreground" />
                    Cooling &amp; Board
                  </CardTitle>
                </CardHeader>
                <CardContent className="flex flex-col gap-3 tabular-nums">
                  {(snapshot?.fans ?? []).map((f) => (
                    <div key={f.id} className="flex flex-col gap-1">
                      <div className="flex items-center justify-between text-xs">
                        <span className="text-muted-foreground">{f.name}</span>
                        <span className="font-mono font-medium">{f.rpm} RPM</span>
                      </div>
                      <Progress value={Math.min(100, Math.round((f.rpm / 2200) * 100))} max={100} />
                    </div>
                  ))}
                  {snapshot && snapshot.mobo.length > 0 && (
                    <>
                      <Separator />
                      <div className="grid grid-cols-2 gap-2 text-xs">
                        {snapshot.mobo.map((m) => (
                          <div
                            key={m.id}
                            className="flex items-center justify-between rounded-md border px-2 py-1"
                          >
                            <span className="truncate text-muted-foreground">{m.name}</span>
                            <span className="font-mono font-medium">{m.temp}°</span>
                          </div>
                        ))}
                      </div>
                    </>
                  )}
                </CardContent>
              </Card>
            </div>
          </TabsContent>

          {/* Spikes Feed */}
          <TabsContent value="spikes" className="pt-2">
            <Card>
              <CardHeader>
                <CardTitle className="text-sm">CPU Spikes (&ge; 70 °C)</CardTitle>
              </CardHeader>
              <CardContent>
                {(snapshot?.spikes ?? []).length === 0 ? (
                  <p className="py-6 text-center text-sm text-muted-foreground">
                    No spikes
                  </p>
                ) : (
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Time</TableHead>
                        <TableHead>Process</TableHead>
                        <TableHead className="text-right">Peak</TableHead>
                        <TableHead className="text-right">CPU</TableHead>
                        <TableHead className="text-right">Power</TableHead>
                        <TableHead className="text-right">Duration</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {snapshot!.spikes.map((sp, i) => (
                        <TableRow key={`${sp.ts}-${i}`} className="tabular-nums">
                          <TableCell className="font-mono text-xs text-muted-foreground">
                            {new Date(sp.ts).toLocaleString("en-GB", {
                              day: "2-digit",
                              month: "2-digit",
                              hour: "2-digit",
                              minute: "2-digit",
                              second: "2-digit",
                            })}
                          </TableCell>
                          <TableCell className="font-medium">{sp.topProcess}</TableCell>
                          <TableCell className="text-right font-mono font-semibold text-thermal-warm">
                            {sp.peakTemp.toFixed(1)} °C
                          </TableCell>
                          <TableCell className="text-right font-mono">
                            {sp.topProcessCpu.toFixed(1)}%
                          </TableCell>
                          <TableCell className="text-right font-mono text-muted-foreground">
                            {sp.powerW != null ? `${sp.powerW.toFixed(0)} W` : "—"}
                          </TableCell>
                          <TableCell className="text-right font-mono text-muted-foreground">
                            {sp.durationSec}s
                          </TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                )}
              </CardContent>
            </Card>
          </TabsContent>

          <TabsContent value="cores" className="pt-2">
            <Card>
              <CardHeader>
                <CardTitle className="text-sm">CPU Clocks</CardTitle>
              </CardHeader>
              <CardContent className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
                {(() => {
                  const clocks = snapshot?.cpu.clocks ?? []
                  const maxClock = Math.max(5000, ...clocks.map((x) => x.mhz))
                  return clocks.map((c) => (
                    <div
                      key={c.id}
                      className="flex flex-col gap-1.5 rounded-lg border bg-muted/30 p-3 tabular-nums"
                    >
                      <div className="flex items-center justify-between text-xs">
                        <span className="text-muted-foreground">{c.name}</span>
                        <span className="font-mono font-medium">{c.mhz} MHz</span>
                      </div>
                      <Progress
                        value={Math.min(100, Math.round((c.mhz / maxClock) * 100))}
                        max={100}
                      />
                    </div>
                  ))
                })()}
              </CardContent>
            </Card>
          </TabsContent>

          <TabsContent value="all" className="pt-2">
            <Card>
              <CardHeader>
                <CardTitle className="text-sm">All Sensors</CardTitle>
              </CardHeader>
              <CardContent>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Device</TableHead>
                      <TableHead>Sensor</TableHead>
                      <TableHead className="text-right">Now</TableHead>
                      <TableHead className="text-right">Min</TableHead>
                      <TableHead className="text-right">Max</TableHead>
                      <TableHead className="text-right">Status</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {(snapshot?.sensors ?? []).map((s) => (
                      <TableRow key={s.id} className="tabular-nums">
                        <TableCell className="max-w-52 truncate text-muted-foreground">
                          {s.hardware || "—"}
                        </TableCell>
                        <TableCell className="font-medium">{s.name}</TableCell>
                        <TableCell className="text-right font-mono font-medium">
                          {s.value.toFixed(1)} °C
                        </TableCell>
                        <TableCell className="text-right font-mono text-muted-foreground">
                          {formatTemp(s.min)}
                        </TableCell>
                        <TableCell className="text-right font-mono text-muted-foreground">
                          {formatTemp(s.max)}
                        </TableCell>
                        <TableCell className="text-right">
                          <ThermalBadge temp={s.value} warmAt={70} hotAt={85} />
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
          </TabsContent>
        </Tabs>
      </div>
    </div>
  )
}
