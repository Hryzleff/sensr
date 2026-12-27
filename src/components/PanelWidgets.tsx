import * as React from "react"
import { cn } from "cn"
import {
  ArrowDownIcon,
  ArrowUpIcon,
  BotIcon,
  CheckIcon,
  ClockIcon,
  CommandIcon,
  CheckCircle2Icon,
  CpuIcon,
  CornerDownRightIcon,
  FanIcon,
  FlameIcon,
  GaugeIcon,
  HardDriveIcon,
  LockIcon,
  MemoryStickIcon,
  MonitorOffIcon,
  MoonIcon,
  NetworkIcon,
  RadioIcon,
  RotateCcwIcon,
  SaveIcon,
  SlidersHorizontalIcon,
  VideoIcon,
  Volume2Icon,
  VolumeXIcon,
  ZapIcon,
} from "lucide-react"
import { Area, AreaChart, CartesianGrid, ReferenceLine, XAxis, YAxis } from "recharts"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardAction,
  CardContent,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from "@/components/ui/chart"
import { Progress } from "@/components/ui/progress"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { HorizontalSpringFader, StreamDeckCard } from "@/components/StreamDeckCard"
import { deckStore } from "@/lib/deckStore"
import type { WidgetId } from "@/lib/panelLayout"
import { useBoxSize } from "@/lib/useBoxSize"
import type {
  AiSession,
  AudioPatch,
  AudioSession,
  ChartPoint,
  MediaAction,
  MetricStats,
  ProcEntry,
  RangeKey,
  Snapshot,
  SpikeEvent,
  SystemAction,
} from "@/types"

const PANEL_TEMP_CONFIG = {
  cpuTctl: { label: "CPU", color: "var(--chart-1)" },
  cpuTctlPeak: { label: "CPU Peak", color: "var(--thermal-hot)" },
  cpuCcd: { label: "CCD1", color: "var(--chart-2)" },
  gpuCore: { label: "GPU", color: "var(--chart-3)" },
  gpuHotspot: { label: "Hot Spot", color: "var(--chart-4)" },
} satisfies ChartConfig

const PANEL_POWER_CONFIG = {
  cpuPower: { label: "CPU W", color: "var(--chart-5)" },
  cpuLoad: { label: "CPU %", color: "var(--chart-3)" },
} satisfies ChartConfig

const RANGE_OPTIONS: Array<{ value: RangeKey; label: string }> = [
  { value: "live", label: "Live" },
  { value: "1h", label: "1h" },
  { value: "24h", label: "24h" },
  { value: "7d", label: "7d" },
  { value: "30d", label: "30d" },
]

function formatTemp(v: number | null | undefined) {
  return v == null ? "—" : `${v.toFixed(1)}°`
}

function formatTempShort(v: number | null | undefined) {
  return v == null ? "—" : `${Math.round(v)}°`
}

function formatMbps(v: number) {
  if (v >= 100) return `${Math.round(v)} Mbps`
  if (v >= 1) return `${v.toFixed(1)} Mbps`
  return `${(v * 1000).toFixed(0)} Kbps`
}

function formatMbpsCompact(v: number) {
  if (v >= 100) return `${Math.round(v)}M`
  if (v >= 1) return `${v.toFixed(1)}M`
  return `${Math.round(v * 1000)}K`
}

function formatFreeSpace(gb: number) {
  if (gb >= 1000) return `${(gb / 1024).toFixed(1)} TB`
  return `${Math.round(gb)} GB`
}

function formatRamMb(mb: number) {
  if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`
  return `${mb} MB`
}

function formatAxis(ts: number, range: RangeKey) {
  const d = new Date(ts)
  if (range === "live") {
    return d.toLocaleTimeString("en-GB", { minute: "2-digit", second: "2-digit" })
  }
  return d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
}

function shortCpuName(raw?: string | null): string | null {
  if (!raw) return null
  const s = raw
    .replace(/\(R\)|\(TM\)|CPU|Processor|\d+-Core.*$/gi, "")
    .replace(/\b(AMD|Intel|Core|Ryzen\s*\d?|with\s+Radeon.*)$/gi, "")
    .replace(/\b(AMD|Intel)\b/gi, "")
    .replace(/\bRyzen\s+\d+\b/gi, "")
    .replace(/\bCore\b/gi, "")
    .replace(/\s+/g, " ")
    .trim()
  if (!s || s.toUpperCase() === "CPU") return null
  return s.length > 18 ? s.slice(0, 18).trim() : s
}

function shortGpuName(raw?: string | null): string | null {
  if (!raw) return null
  const s = raw
    .replace(/\(R\)|\(TM\)/gi, "")
    .replace(/\b(NVIDIA|GeForce|AMD|Radeon|Intel|Graphics|Series)\b/gi, "")
    .replace(/\s+/g, " ")
    .trim()
  if (!s || s.toUpperCase() === "GPU") return null
  return s.length > 18 ? s.slice(0, 18).trim() : s
}

function MiniStatBox({
  label,
  value,
  className,
}: {
  label: string
  value: string
  className?: string
}) {
  return (
    <div
      className={cn(
        "flex min-w-0 flex-col justify-center gap-0.5 rounded-lg border bg-muted/35 px-2 py-1.5 tabular-nums",
        className
      )}
    >
      <span className="truncate text-[10px] leading-none text-muted-foreground">{label}</span>
      <span className="truncate font-mono text-xs font-semibold leading-tight text-foreground">
        {value}
      </span>
    </div>
  )
}

/** Ultra-light zero-dependency SVG sparkline (1 or 2 series, 0 Recharts overhead) */
const MiniSparkline = React.memo(function MiniSparkline({
  series,
  secondary,
  color = "var(--chart-1)",
  secondaryColor = "var(--chart-4)",
  minVal,
  maxVal,
  className,
}: {
  series: number[]
  secondary?: number[]
  color?: string
  secondaryColor?: string
  minVal?: number
  maxVal?: number
  className?: string
}) {
  const gradId = React.useId()
  if (series.length < 2) {
    return <div className={cn("rounded-lg border border-dashed border-border/50", className)} />
  }

  const all = secondary && secondary.length > 1 ? [...series, ...secondary] : series
  const lo = minVal ?? Math.min(...all)
  const hiRaw = maxVal ?? Math.max(...all)
  const hi = hiRaw <= lo ? lo + 1 : hiRaw
  const span = hi - lo

  const toPoints = (arr: number[]) =>
    arr
      .map((v, i) => {
        const x = (i / Math.max(1, arr.length - 1)) * 200
        const y = 56 - ((Math.max(lo, Math.min(hi, v)) - lo) / span) * 50
        return `${x.toFixed(1)},${y.toFixed(1)}`
      })
      .join(" ")

  const mainPts = toPoints(series)
  const areaPts = `0,60 ${mainPts} 200,60`
  const secPts = secondary && secondary.length > 1 ? toPoints(secondary) : null

  return (
    <svg
      viewBox="0 0 200 60"
      preserveAspectRatio="none"
      className={cn("h-full w-full overflow-visible rounded-lg", className)}
    >
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor={color} stopOpacity="0.32" />
          <stop offset="100%" stopColor={color} stopOpacity="0.02" />
        </linearGradient>
      </defs>
      <polygon points={areaPts} fill={`url(#${gradId})`} />
      {secPts && (
        <polyline
          points={secPts}
          fill="none"
          stroke={secondaryColor}
          strokeWidth="1.5"
          strokeDasharray="3 2"
          vectorEffect="non-scaling-stroke"
        />
      )}
      <polyline
        points={mainPts}
        fill="none"
        stroke={color}
        strokeWidth="2"
        strokeLinejoin="round"
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  )
})

/* ============================================================================
 * 1. CPU Widget — pixel-adaptive from 1x1 micro to large 8-core + sparkline
 * ==========================================================================*/
const CpuWidget = React.memo(function CpuWidget({
  snapshot,
  activePoints,
  cpuStats,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  activePoints: ChartPoint[]
  cpuStats: MetricStats
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const temp = snapshot?.cpu.tctl ?? null
  const alert = (snapshot?.alerts ?? []).some((a) => a.id.startsWith("cpu"))
  const toneClass = cn(
    "transition-colors duration-300",
    temp != null && temp >= 85 && "text-thermal-hot",
    temp != null && temp >= 72 && temp < 85 && "text-thermal-warm"
  )
  const pct = temp != null ? Math.min(100, Math.round((temp / (snapshot?.cpu.tjMax || 95)) * 100)) : 0
  const cpuShort = shortCpuName(snapshot?.hardware.cpu)
  const cpuLabel = cpuShort ? `CPU · ${cpuShort}` : "CPU"
  const ghz =
    snapshot?.cpu.avgClockMhz != null
      ? `${(snapshot.cpu.avgClockMhz / 1000).toFixed(2)} GHz`
      : "—"

  const cpuSeries = React.useMemo(
    () =>
      activePoints
        .slice(-90)
        .map((p) => p.cpuTctl)
        .filter((v): v is number => v != null),
    [activePoints]
  )

  // Micro (e.g. 1x1)
  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className={cn(
          "flex h-full min-h-0 flex-col items-center justify-center gap-0.5 overflow-hidden p-2 text-center",
          alert && "ring-2 ring-thermal-hot"
        )}
      >
        <CpuIcon className="size-3.5 text-muted-foreground" />
        <span className={cn("font-mono text-xl font-bold leading-none tabular-nums", toneClass)}>
          {formatTempShort(temp)}
        </span>
        <span className="text-[10px] leading-none text-muted-foreground">CPU</span>
      </Card>
    )
  }

  // Horizontal Strip / Bar (low height)
  if (effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className={cn(
          "flex h-full min-h-0 flex-col justify-center gap-1.5 overflow-hidden px-3 py-2",
          alert && "ring-2 ring-thermal-hot"
        )}
      >
        <div className="flex items-center justify-between gap-2 tabular-nums">
          <div className="flex min-w-0 items-center gap-1.5">
            <CpuIcon className="size-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate text-xs font-medium text-muted-foreground">
              {effW >= 290 ? cpuLabel : "CPU"}
            </span>
          </div>
          <div className="flex shrink-0 items-baseline gap-2.5">
            <span className={cn("font-mono text-2xl font-bold leading-none", toneClass)}>
              {formatTemp(temp)}
            </span>
            {effW >= 210 && (
              <span className="font-mono text-[11px] text-muted-foreground">
                {snapshot?.cpu.load != null ? `${snapshot.cpu.load}%` : "—"} ·{" "}
                {snapshot?.cpu.power != null ? `${snapshot.cpu.power.toFixed(0)} W` : "—"}
              </span>
            )}
            {effW >= 360 && (
              <span className="font-mono text-[11px] text-muted-foreground">
                CCD1 {formatTemp(snapshot?.cpu.ccd)} · {ghz}
              </span>
            )}
            {effW >= 480 && (
              <Badge variant="outline" className="font-mono text-[10px]">
                <FanIcon data-icon="inline-start" />
                {snapshot?.cpu.fanRpm ?? "—"}
              </Badge>
            )}
          </div>
        </div>
        <Progress value={pct} max={100} />
      </Card>
    )
  }

  // Vertical tall / Standard / Large card
  const clocks = snapshot?.cpu.clocks ?? []
  const showSparkline = effH >= 245 && effW >= 200
  const showCores = (effH >= 310 || (effW >= 430 && effH >= 215)) && clocks.length > 0
  const show3Cols = effW >= 265
  const show4StatGrid = !show3Cols && effW >= 145 && effH >= 195

  return (
    <Card
      ref={boxRef}
      size="sm"
      className={cn(
        "[container-type:size] flex h-full min-h-0 flex-col gap-2 overflow-hidden",
        alert && "ring-2 ring-thermal-hot"
      )}
    >
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 truncate text-xs font-medium text-muted-foreground">
          <CpuIcon className="size-3.5 shrink-0" />
          <span className="truncate">{effW >= 205 ? cpuLabel : "CPU"}</span>
        </CardTitle>
        {effW >= 145 && (
          <CardAction>
            <Badge variant="outline" className="font-mono tabular-nums">
              <FanIcon data-icon="inline-start" />
              {snapshot?.cpu.fanRpm != null ? `${snapshot.cpu.fanRpm}` : "—"}
            </Badge>
          </CardAction>
        )}
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2">
        <div className="flex flex-col gap-1.5">
          <div className="flex items-baseline justify-between gap-2 tabular-nums">
            <span
              className={cn(
                "font-mono font-bold tracking-tight leading-none",
                effW < 140
                  ? "text-[clamp(1.35rem,20cqmin,2.25rem)]"
                  : "text-[clamp(1.85rem,min(20cqw,22cqh),3.5rem)]",
                toneClass
              )}
            >
              {effW < 140 ? formatTempShort(temp) : formatTemp(temp)}
            </span>
            {effW >= 195 && (
              <span className="truncate font-mono text-xs text-muted-foreground">
                {snapshot?.cpu.load != null ? `${snapshot.cpu.load}%` : "—"} ·{" "}
                {snapshot?.cpu.power != null ? `${snapshot.cpu.power.toFixed(0)} W` : "—"}
              </span>
            )}
          </div>
          <Progress value={pct} max={100} />
        </div>

        {showSparkline && (
          <div className="relative min-h-14 flex-1 rounded-lg border bg-muted/20 p-1.5">
            <div className="pointer-events-none absolute top-1 left-2 right-2 z-10 flex justify-between font-mono text-[10px] text-muted-foreground tabular-nums">
              <span>Min {formatTemp(cpuStats.min)}</span>
              <span>Avg {formatTemp(cpuStats.avg)}</span>
              <span className="text-foreground">Peak {formatTemp(cpuStats.max)}</span>
            </div>
            <MiniSparkline series={cpuSeries} color="var(--chart-1)" minVal={30} maxVal={95} />
          </div>
        )}

        {effW >= 145 ? (
          <div className={cn("grid shrink-0 gap-1.5", show3Cols ? "grid-cols-3" : "grid-cols-2")}>
            {show3Cols ? (
              <>
                <MiniStatBox label="CCD1" value={formatTemp(snapshot?.cpu.ccd)} />
                <MiniStatBox label="Clock" value={ghz} />
                <MiniStatBox
                  label="Power"
                  value={snapshot?.cpu.power != null ? `${snapshot.cpu.power.toFixed(0)} W` : "—"}
                />
              </>
            ) : (
              <>
                <MiniStatBox
                  label="Load"
                  value={snapshot?.cpu.load != null ? `${snapshot.cpu.load}%` : "—"}
                />
                <MiniStatBox
                  label="Power"
                  value={snapshot?.cpu.power != null ? `${snapshot.cpu.power.toFixed(0)} W` : "—"}
                />
                {show4StatGrid && (
                  <>
                    <MiniStatBox label="CCD1" value={formatTemp(snapshot?.cpu.ccd)} />
                    <MiniStatBox label="Clock" value={ghz} />
                  </>
                )}
              </>
            )}
          </div>
        ) : (
          <div className="flex flex-col gap-0.5 font-mono text-[10px] text-muted-foreground tabular-nums">
            <span>{snapshot?.cpu.load != null ? `${snapshot.cpu.load}%` : "—"}</span>
            <span>{snapshot?.cpu.power != null ? `${snapshot.cpu.power.toFixed(0)} W` : "—"}</span>
          </div>
        )}

        {showCores && (
          <div className="grid shrink-0 grid-cols-4 gap-1 text-[10px] tabular-nums">
            {(() => {
              const maxClock = Math.max(
                5000,
                ...clocks.map((x) => x.mhz)
              )
              return clocks.slice(0, 8).map((c, idx) => (
                <div
                  key={c.id}
                  className="flex flex-col gap-0.5 rounded border bg-muted/25 px-1.5 py-0.5"
                >
                  <div className="flex justify-between font-mono">
                    <span className="text-muted-foreground">C{idx + 1}</span>
                    <span>{(c.mhz / 1000).toFixed(1)}</span>
                  </div>
                  <Progress value={Math.min(100, Math.round((c.mhz / maxClock) * 100))} max={100} />
                </div>
              ))
            })()}
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 2. GPU Widget — pixel-adaptive + live dual Core/HotSpot sparkline when large
 * ==========================================================================*/
const GpuWidget = React.memo(function GpuWidget({
  snapshot,
  activePoints,
  cpuMax,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  activePoints: ChartPoint[]
  cpuMax: number | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const temp = snapshot?.gpu.core ?? null
  const hot = snapshot?.gpu.hotspot ?? null
  const alert = (snapshot?.alerts ?? []).some((a) => a.id.startsWith("gpu"))
  const toneClass = cn(
    "transition-colors duration-300",
    temp != null && temp >= 83 && "text-thermal-hot",
    temp != null && temp >= 72 && temp < 83 && "text-thermal-warm"
  )
  const pct = temp != null ? Math.min(100, Math.round(temp)) : 0
  const gpuShort = shortGpuName(snapshot?.hardware.gpu)
  const gpuLabel = gpuShort ? `GPU · ${gpuShort}` : "GPU"

  const gpuSeries = React.useMemo(
    () =>
      activePoints
        .slice(-90)
        .map((p) => p.gpuCore)
        .filter((v): v is number => v != null),
    [activePoints]
  )
  const hotSeries = React.useMemo(
    () =>
      activePoints
        .slice(-90)
        .map((p) => p.gpuHotspot)
        .filter((v): v is number => v != null),
    [activePoints]
  )

  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className={cn(
          "flex h-full min-h-0 flex-col items-center justify-center gap-0.5 overflow-hidden p-2 text-center",
          alert && "ring-2 ring-thermal-hot"
        )}
      >
        <FlameIcon className="size-3.5 text-muted-foreground" />
        <span className={cn("font-mono text-xl font-bold leading-none tabular-nums", toneClass)}>
          {formatTempShort(temp)}
        </span>
        <span className="text-[10px] leading-none text-muted-foreground">GPU</span>
      </Card>
    )
  }

  if (effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className={cn(
          "flex h-full min-h-0 flex-col justify-center gap-1.5 overflow-hidden px-3 py-2",
          alert && "ring-2 ring-thermal-hot"
        )}
      >
        <div className="flex items-center justify-between gap-2 tabular-nums">
          <div className="flex min-w-0 items-center gap-1.5">
            <FlameIcon className="size-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate text-xs font-medium text-muted-foreground">
              {effW >= 290 ? gpuLabel : "GPU"}
            </span>
          </div>
          <div className="flex shrink-0 items-baseline gap-2.5">
            <span className={cn("font-mono text-2xl font-bold leading-none", toneClass)}>
              {formatTemp(temp)}
            </span>
            {effW >= 220 && (
              <span className="font-mono text-[11px] text-muted-foreground">
                Hot {formatTemp(hot)} ·{" "}
                {snapshot?.gpu.power != null ? `${snapshot.gpu.power.toFixed(0)} W` : "—"}
              </span>
            )}
            {effW >= 380 && (
              <span className="font-mono text-[11px] text-muted-foreground">
                {snapshot?.gpu.load != null ? `${snapshot.gpu.load}%` : "—"}
              </span>
            )}
            {effW >= 460 && (
              <Badge variant="outline" className="font-mono text-[10px]">
                <FanIcon data-icon="inline-start" />
                {snapshot?.gpu.fanRpm ?? "—"}
              </Badge>
            )}
          </div>
        </div>
        <Progress value={pct} max={100} />
      </Card>
    )
  }

  const showSparkline = effH >= 245 && effW >= 200
  const showHotBar = effH >= 220
  const show3Cols = effW >= 265
  const show4StatGrid = !show3Cols && effW >= 145 && effH >= 195

  return (
    <Card
      ref={boxRef}
      size="sm"
      className={cn(
        "[container-type:size] flex h-full min-h-0 flex-col gap-2 overflow-hidden",
        alert && "ring-2 ring-thermal-hot"
      )}
    >
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 truncate text-xs font-medium text-muted-foreground">
          <FlameIcon className="size-3.5 shrink-0" />
          <span className="truncate">{effW >= 205 ? gpuLabel : "GPU"}</span>
        </CardTitle>
        {effW >= 145 && (
          <CardAction>
            <Badge variant="outline" className="font-mono tabular-nums">
              <FanIcon data-icon="inline-start" />
              {snapshot?.gpu.fanRpm != null ? `${snapshot.gpu.fanRpm}` : "—"}
            </Badge>
          </CardAction>
        )}
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2">
        <div className="flex flex-col gap-1.5">
          <div className="flex items-baseline justify-between gap-2 tabular-nums">
            <span
              className={cn(
                "font-mono font-bold tracking-tight leading-none",
                effW < 140
                  ? "text-[clamp(1.35rem,20cqmin,2.25rem)]"
                  : "text-[clamp(1.85rem,min(20cqw,22cqh),3.5rem)]",
                toneClass
              )}
            >
              {effW < 140 ? formatTempShort(temp) : formatTemp(temp)}
            </span>
            {effW >= 195 && (
              <span className="truncate font-mono text-xs text-muted-foreground">
                {snapshot?.gpu.load != null ? `${snapshot.gpu.load}%` : "—"} ·{" "}
                {snapshot?.gpu.power != null ? `${snapshot.gpu.power.toFixed(0)} W` : "—"}
              </span>
            )}
          </div>
          <Progress value={pct} max={100} />
        </div>

        {showSparkline && (
          <div className="relative min-h-14 flex-1 rounded-lg border bg-muted/20 p-1.5">
            <div className="pointer-events-none absolute top-1 left-2 right-2 z-10 flex justify-between font-mono text-[10px] tabular-nums">
              <span className="text-chart-3">Core {formatTemp(temp)}</span>
              <span className="text-chart-4">Hot Spot {formatTemp(hot)}</span>
            </div>
            <MiniSparkline
              series={gpuSeries}
              secondary={hotSeries}
              color="var(--chart-3)"
              secondaryColor="var(--chart-4)"
              minVal={25}
              maxVal={105}
            />
          </div>
        )}

        {effW >= 145 ? (
          <div className={cn("grid shrink-0 gap-1.5", show3Cols ? "grid-cols-3" : "grid-cols-2")}>
            {show3Cols ? (
              <>
                <MiniStatBox label="Hot Spot" value={formatTemp(hot)} />
                <MiniStatBox
                  label="Load"
                  value={snapshot?.gpu.load != null ? `${snapshot.gpu.load}%` : "—"}
                />
                <MiniStatBox label="CPU Peak" value={formatTemp(cpuMax)} />
              </>
            ) : (
              <>
                <MiniStatBox label="Hot Spot" value={formatTemp(hot)} />
                <MiniStatBox
                  label="Power"
                  value={snapshot?.gpu.power != null ? `${snapshot.gpu.power.toFixed(0)} W` : "—"}
                />
                {show4StatGrid && (
                  <>
                    <MiniStatBox
                      label="Load"
                      value={snapshot?.gpu.load != null ? `${snapshot.gpu.load}%` : "—"}
                    />
                    <MiniStatBox label="CPU Peak" value={formatTemp(cpuMax)} />
                  </>
                )}
              </>
            )}
          </div>
        ) : (
          <div className="flex flex-col gap-0.5 font-mono text-[10px] text-muted-foreground tabular-nums">
            <span>Hot {formatTempShort(hot)}</span>
            <span>{snapshot?.gpu.power != null ? `${snapshot.gpu.power.toFixed(0)} W` : "—"}</span>
          </div>
        )}

        {showHotBar && (
          <div className="flex shrink-0 flex-col gap-1 text-[10px] tabular-nums">
            <div className="flex justify-between text-muted-foreground">
              <span>Hot Spot</span>
              <span className="font-mono text-foreground">{formatTemp(hot)} / 110°</span>
            </div>
            <Progress value={hot != null ? Math.min(100, Math.round((hot / 110) * 100)) : 0} max={100} />
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 3. System Widget (RAM · Net · Disks) — adds DIMM/NVMe temps & top RAM hogs when tall
 * ==========================================================================*/
const SystemWidget = React.memo(function SystemWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const ram = snapshot?.ram
  const net = snapshot?.network
  const vols = snapshot?.volumes ?? []
  const dimms = snapshot?.memory ?? []
  const drives = snapshot?.drives ?? []

  const topRam = React.useMemo(
    () =>
      [...(snapshot?.topProcesses ?? [])]
        .sort((a, b) => b.ramMb - a.ramMb)
        .slice(0, 3),
    [snapshot?.topProcesses]
  )

  if (effH < 130) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col justify-center gap-1.5 overflow-hidden px-3 py-2 tabular-nums"
      >
        <div className="flex items-center justify-between gap-2 text-xs">
          <span className="flex items-center gap-1 font-medium">
            <MemoryStickIcon className="size-3.5 text-muted-foreground" />
            <span className="font-mono">{ram ? `${ram.usedGb}/${ram.totalGb} GB` : "—"}</span>
          </span>
          <div className="flex shrink-0 items-center gap-2 font-mono text-[11px]">
            <span className="flex items-center gap-0.5 text-chart-3">
              <ArrowDownIcon className="size-3" />
              {formatMbps(net?.downMbps ?? 0)}
            </span>
            {effW >= 240 && (
              <span className="flex items-center gap-0.5 text-chart-5">
                <ArrowUpIcon className="size-3" />
                {formatMbps(net?.upMbps ?? 0)}
              </span>
            )}
          </div>
          {effW >= 420 && (
            <div className="flex shrink-0 items-center gap-1.5 font-mono text-[10px] text-muted-foreground">
              {vols.slice(0, 4).map((v) => (
                <span key={v.letter}>
                  {v.letter} {Math.round(v.usedPct)}%
                </span>
              ))}
            </div>
          )}
        </div>
        <Progress value={ram?.usedPct ?? 0} max={100} />
      </Card>
    )
  }

  const showTemps = effH >= 255 && (dimms.length > 0 || drives.length > 0)
  const showTopRam = effH >= 310 && topRam.length > 0
  const showAll4Drives = effW >= 235 || effH >= 195

  return (
    <Card
      ref={boxRef}
      size="sm"
      className="[container-type:size] flex h-full min-h-0 flex-col gap-2 overflow-hidden"
    >
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 truncate text-xs font-medium text-muted-foreground">
          <MemoryStickIcon className="size-3.5 shrink-0" />
          <span className="truncate">{effW >= 220 ? "RAM · Net · Disks" : "System"}</span>
        </CardTitle>
        <CardAction>
          <Badge variant="secondary" className="font-mono tabular-nums">
            {ram ? `${Math.round(ram.usedPct)}%` : "—"}
          </Badge>
        </CardAction>
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 tabular-nums">
        <div className="flex flex-col gap-1">
          <div className="flex items-baseline justify-between gap-1 whitespace-nowrap">
            <span className="font-mono text-[clamp(1.1rem,min(13cqw,16cqh),2rem)] font-bold leading-none">
              {ram ? `${ram.usedGb} GB` : "—"}
            </span>
            <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
              {ram ? (effW >= 250 ? `/ ${ram.totalGb} GB` : `/${ram.totalGb}`) : "—"}
            </span>
          </div>
          <Progress value={ram?.usedPct ?? 0} max={100} />
        </div>

        <div className="flex items-center justify-between gap-1.5 rounded-lg border bg-muted/30 px-2 py-1 text-xs">
          {effW >= 250 && (
            <span className="flex min-w-0 items-center gap-1 truncate text-muted-foreground">
              <NetworkIcon className="size-3 shrink-0" />
              <span className="truncate">{net?.adapter || "Network"}</span>
            </span>
          )}
          <div
            className={cn(
              "flex items-center gap-2 whitespace-nowrap font-mono text-[11px]",
              effW < 250 && "w-full justify-between"
            )}
          >
            <span className="flex items-center gap-0.5 text-chart-3">
              <ArrowDownIcon className="size-3 shrink-0" />
              {effW < 250 ? formatMbpsCompact(net?.downMbps ?? 0) : formatMbps(net?.downMbps ?? 0)}
            </span>
            <span className="flex items-center gap-0.5 text-chart-5">
              <ArrowUpIcon className="size-3 shrink-0" />
              {effW < 250 ? formatMbpsCompact(net?.upMbps ?? 0) : formatMbps(net?.upMbps ?? 0)}
            </span>
          </div>
        </div>

        <div className={cn("grid gap-1 text-[10px]", effW >= 250 ? "grid-cols-4" : "grid-cols-2")}>
          {vols.slice(0, showAll4Drives ? 4 : 2).map((v) => (
            <div key={v.letter} className="flex flex-col gap-0.5 rounded-md border bg-muted/25 px-1.5 py-1">
              <div className="flex items-center justify-between gap-0.5">
                <span className="font-semibold">{v.letter}</span>
                <span className="font-mono text-muted-foreground">{Math.round(v.usedPct)}%</span>
              </div>
              <Progress value={v.usedPct} max={100} />
              {effH >= 230 && (
                <span className="truncate font-mono text-[9px] text-muted-foreground">
                  {formatFreeSpace(v.freeGb)}
                </span>
              )}
            </div>
          ))}
        </div>

        {showTemps && (
          <div className="flex flex-wrap gap-1.5 font-mono text-[10px] text-muted-foreground">
            {dimms.slice(0, 2).map((m, i) => (
              <Badge key={m.id} variant="outline" className="h-5 px-1.5 text-[10px]">
                DDR5 #{i + 1}: {m.temp}°
              </Badge>
            ))}
            {drives.slice(0, 2).map((d) => (
              <Badge key={d.id} variant="outline" className="h-5 px-1.5 text-[10px]">
                NVMe: {d.temp}°
              </Badge>
            ))}
          </div>
        )}

        {showTopRam && (
          <div className="flex flex-col gap-1 border-t pt-1.5 text-[11px]">
            <span className="text-[10px] font-medium text-muted-foreground">Top RAM</span>
            {topRam.map((p) => (
              <div key={p.name} className="flex items-center justify-between gap-2">
                <span className="truncate font-medium">{p.name.replace(/\.exe$/i, "")}</span>
                <span className="shrink-0 font-mono text-muted-foreground">
                  {formatRamMb(p.ramMb)}
                </span>
              </div>
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 4. Chart Widget — sparkline when tiny, full chart + °C/W·% toggle when large
 * ==========================================================================*/
const ChartWidget = React.memo(function ChartWidget({
  range,
  onRangeChange,
  activePoints,
  cpuStats,
  colSpan,
  rowSpan,
}: {
  range: RangeKey
  onRangeChange: (r: RangeKey) => void
  activePoints: ChartPoint[]
  cpuStats: MetricStats
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const [mode, setMode] = React.useState<"temp" | "power">("temp")
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const latest = activePoints[activePoints.length - 1]
  const isSparkline = effH < 140 || effW < 255
  const showModeSwitch = effW >= 460 && effH >= 240
  const showFullStats = effW >= 540
  const showSubSeries = effH >= 250 && mode === "temp"

  if (isSparkline) {
    return (
      <Card ref={boxRef} size="sm" className="relative flex h-full min-h-0 flex-col overflow-hidden p-0">
        <div className="pointer-events-none absolute top-1.5 left-2.5 right-2.5 z-10 flex items-center justify-between gap-2 text-[11px] tabular-nums">
          <span className="font-medium text-muted-foreground">
            {effH < 120 ? "CPU / GPU" : "Thermals"}
          </span>
          <div className="flex items-center gap-2 font-mono font-semibold">
            <span className="text-chart-1">{formatTemp(latest?.cpuTctl)}</span>
            <span className="text-chart-3">{formatTemp(latest?.gpuCore)}</span>
          </div>
        </div>
        <div className="min-h-0 flex-1 pt-5">
          <ChartContainer config={PANEL_TEMP_CONFIG} className="aspect-auto h-full w-full">
            <AreaChart data={activePoints} margin={{ top: 2, right: 0, left: 0, bottom: 0 }}>
              <defs>
                <linearGradient id="pCpuSpark" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="var(--color-cpuTctl)" stopOpacity={0.35} />
                  <stop offset="95%" stopColor="var(--color-cpuTctl)" stopOpacity={0.02} />
                </linearGradient>
              </defs>
              <YAxis hide domain={[30, 95]} />
              <Area
                type="monotone"
                dataKey="cpuTctl"
                stroke="var(--color-cpuTctl)"
                fill="url(#pCpuSpark)"
                strokeWidth={1.75}
                dot={false}
                isAnimationActive={false}
              />
              <Area
                type="monotone"
                dataKey="gpuCore"
                stroke="var(--color-gpuCore)"
                fill="none"
                strokeWidth={1.5}
                dot={false}
                isAnimationActive={false}
              />
            </AreaChart>
          </ChartContainer>
        </div>
      </Card>
    )
  }

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col overflow-hidden">
      <CardHeader className="flex shrink-0 flex-row items-center justify-between gap-2">
        <div className="flex min-w-0 items-baseline gap-2 truncate text-xs tabular-nums">
          <span className="shrink-0 text-sm font-medium">
            {effW >= 340 ? (mode === "temp" ? "Thermals" : "Power & Load") : mode === "temp" ? "°C" : "W"}
          </span>
          {showFullStats && mode === "temp" && (
            <span className="truncate text-muted-foreground">
              {formatTemp(cpuStats.min)} / {formatTemp(cpuStats.avg)} / P95{" "}
              {formatTemp(cpuStats.p95)} /{" "}
              <strong className="font-medium text-foreground">{formatTemp(cpuStats.max)}</strong>
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {showModeSwitch && (
            <ToggleGroup
              variant="outline"
              size="sm"
              spacing={0}
              value={[mode]}
              onValueChange={(v) => {
                const next = v[0] as "temp" | "power" | undefined
                if (next) setMode(next)
              }}
            >
              <ToggleGroupItem value="temp">°C</ToggleGroupItem>
              <ToggleGroupItem value="power">W·%</ToggleGroupItem>
            </ToggleGroup>
          )}
          <ToggleGroup
            variant="outline"
            size="sm"
            spacing={0}
            value={[range]}
            onValueChange={(v) => {
              const next = v[0] as RangeKey | undefined
              if (next) onRangeChange(next)
            }}
          >
            {RANGE_OPTIONS.map((o) => (
              <ToggleGroupItem key={o.value} value={o.value}>
                {o.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </div>
      </CardHeader>
      <CardContent className="min-h-0 flex-1">
        {mode === "temp" ? (
          <ChartContainer config={PANEL_TEMP_CONFIG} className="aspect-auto h-full w-full">
            <AreaChart data={activePoints} margin={{ top: 6, right: 8, left: -18, bottom: 0 }}>
              <defs>
                <linearGradient id="pCpu" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="var(--color-cpuTctl)" stopOpacity={0.35} />
                  <stop offset="95%" stopColor="var(--color-cpuTctl)" stopOpacity={0.02} />
                </linearGradient>
                <linearGradient id="pGpu" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="var(--color-gpuCore)" stopOpacity={0.22} />
                  <stop offset="95%" stopColor="var(--color-gpuCore)" stopOpacity={0.02} />
                </linearGradient>
              </defs>
              <CartesianGrid vertical={false} strokeDasharray="3 3" />
              <XAxis
                dataKey="ts"
                tickLine={false}
                axisLine={false}
                minTickGap={34}
                tickFormatter={(v) => formatAxis(Number(v), range)}
              />
              <YAxis
                tickLine={false}
                axisLine={false}
                domain={[30, 100]}
                tickFormatter={(v) => `${v}°`}
              />
              <ReferenceLine
                y={95}
                stroke="var(--thermal-hot)"
                strokeDasharray="4 4"
                strokeOpacity={0.5}
              />
              <ChartTooltip content={<ChartTooltipContent />} />
              <Area
                type="monotone"
                dataKey="cpuTctl"
                stroke="var(--color-cpuTctl)"
                fill="url(#pCpu)"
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
              {showSubSeries && (
                <Area
                  type="monotone"
                  dataKey="cpuCcd"
                  stroke="var(--color-cpuCcd)"
                  fill="none"
                  strokeWidth={1.25}
                  dot={false}
                  isAnimationActive={false}
                />
              )}
              <Area
                type="monotone"
                dataKey="gpuCore"
                stroke="var(--color-gpuCore)"
                fill="url(#pGpu)"
                strokeWidth={1.75}
                dot={false}
                isAnimationActive={false}
              />
              {showSubSeries && (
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
              )}
            </AreaChart>
          </ChartContainer>
        ) : (
          <ChartContainer config={PANEL_POWER_CONFIG} className="aspect-auto h-full w-full">
            <AreaChart data={activePoints} margin={{ top: 6, right: 8, left: -18, bottom: 0 }}>
              <defs>
                <linearGradient id="pPwr" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="var(--color-cpuPower)" stopOpacity={0.35} />
                  <stop offset="95%" stopColor="var(--color-cpuPower)" stopOpacity={0.02} />
                </linearGradient>
              </defs>
              <CartesianGrid vertical={false} strokeDasharray="3 3" />
              <XAxis
                dataKey="ts"
                tickLine={false}
                axisLine={false}
                minTickGap={34}
                tickFormatter={(v) => formatAxis(Number(v), range)}
              />
              <YAxis tickLine={false} axisLine={false} />
              <ChartTooltip content={<ChartTooltipContent />} />
              <Area
                type="monotone"
                dataKey="cpuPower"
                stroke="var(--color-cpuPower)"
                fill="url(#pPwr)"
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
    </Card>
  )
})

/* ============================================================================
 * 5. Procs Widget — top-25 packed list (zero 80px gaps!), CPU | RAM sort toggle
 * ==========================================================================*/
const ProcsWidget = React.memo(function ProcsWidget({
  snapshot,
  topProcesses,
  lastSpike,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  topProcesses: ProcEntry[]
  lastSpike: SpikeEvent | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const [listRef, listSize] = useBoxSize<HTMLDivElement>()
  const [sortBy, setSortBy] = React.useState<"cpu" | "ram">("cpu")

  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const sorted = React.useMemo(() => {
    const arr = [...topProcesses]
    if (sortBy === "ram") {
      arr.sort((a, b) => b.ramMb - a.ramMb || b.cpuPct - a.cpuPct)
    } else {
      arr.sort((a, b) => b.cpuPct - a.cpuPct || b.ramMb - a.ramMb)
    }
    return arr
  }, [topProcesses, sortBy])

  if (effH < 120) {
    const t1 = sorted[0]
    const t2 = sorted[1]
    const t3 = sorted[2]
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2.5 overflow-hidden px-3 py-2 text-xs tabular-nums"
      >
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <Badge variant="secondary" className="shrink-0 text-[10px]">
            #1 CPU
          </Badge>
          <span className="truncate font-semibold">
            {t1 ? t1.name.replace(/\.exe$/i, "") : "—"}
          </span>
          {t1 && (
            <span className="shrink-0 font-mono font-semibold text-chart-1">
              {t1.cpuPct.toFixed(1)}%
            </span>
          )}
          {t1 && effW >= 270 && (
            <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
              {formatRamMb(t1.ramMb)}
            </span>
          )}
        </div>
        {effW >= 360 && t2 && (
          <div className="flex shrink-0 items-center gap-1.5 font-mono text-[11px] text-muted-foreground">
            <span>{t2.name.replace(/\.exe$/i, "")}</span>
            <span>{t2.cpuPct.toFixed(1)}%</span>
          </div>
        )}
        {effW >= 540 && t3 && (
          <div className="flex shrink-0 items-center gap-1.5 font-mono text-[11px] text-muted-foreground">
            <span>{t3.name.replace(/\.exe$/i, "")}</span>
            <span>{t3.cpuPct.toFixed(1)}%</span>
          </div>
        )}
      </Card>
    )
  }

  const showSummary = effH >= 320 && effW >= 250
  const showSortToggle = effW >= 230 && effH >= 170
  const showSpikeBadge = effW >= 400
  const richRows = effH >= 320
  const rowStep = richRows ? 30 : 21
  const listH = listSize.h || Math.max(60, effH - (showSummary ? 115 : 55))
  const maxRows = Math.max(2, Math.min(25, Math.floor((listH + 4) / rowStep)))

  const rows = sorted.slice(0, maxRows)
  const cpuScale = Math.max(20, rows[0]?.cpuPct ?? 20)
  const ramScale = Math.max(1024, rows[0]?.ramMb ?? 1024)

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="truncate text-xs font-medium text-muted-foreground">
          {effW < 200 ? "Processes" : sortBy === "cpu" ? "Top CPU" : "Top RAM"}
        </CardTitle>
        {(showSpikeBadge || showSortToggle) && (
          <CardAction className="flex items-center gap-1.5">
            {showSpikeBadge && lastSpike && (
              <Badge variant="outline" className="font-mono text-[10px] tabular-nums">
                Peak {lastSpike.peakTemp}° · {lastSpike.topProcess.replace(/\.exe$/i, "")}
              </Badge>
            )}
            {showSortToggle && (
              <ToggleGroup
                variant="outline"
                size="sm"
                spacing={0}
                value={[sortBy]}
                onValueChange={(v) => {
                  const next = v[0] as "cpu" | "ram" | undefined
                  if (next) setSortBy(next)
                }}
              >
                <ToggleGroupItem value="cpu" className="h-6 px-2 text-[11px]">
                  CPU
                </ToggleGroupItem>
                <ToggleGroupItem value="ram" className="h-6 px-2 text-[11px]">
                  RAM
                </ToggleGroupItem>
              </ToggleGroup>
            )}
          </CardAction>
        )}
      </CardHeader>

      {showSummary && (
        <div className="grid shrink-0 grid-cols-3 gap-1.5 px-(--card-spacing)">
          <MiniStatBox
            label="CPU"
            value={snapshot?.cpu.load != null ? `${snapshot.cpu.load}%` : "—"}
          />
          <MiniStatBox
            label="RAM"
            value={snapshot ? `${snapshot.ram.usedGb}/${snapshot.ram.totalGb} GB` : "—"}
          />
          <MiniStatBox
            label="Power"
            value={snapshot?.cpu.power != null ? `${snapshot.cpu.power.toFixed(0)} W` : "—"}
          />
        </div>
      )}

      <CardContent
        ref={listRef}
        className="flex min-h-0 flex-1 flex-col gap-1 overflow-hidden"
      >
        {rows.map((p, idx) => {
          const barPct =
            sortBy === "cpu"
              ? p.cpuPct > 0
                ? Math.max(5, (p.cpuPct / cpuScale) * 100)
                : 0
              : Math.max(4, (p.ramMb / ramScale) * 100)

          return (
            <div
              key={p.name}
              className={cn(
                "flex shrink-0 items-center justify-between gap-2 text-xs leading-snug tabular-nums",
                richRows && "rounded-md border border-border/40 bg-muted/20 px-2 py-1"
              )}
            >
              <div className="flex min-w-0 flex-1 items-center gap-1.5">
                {richRows && (
                  <span className="w-4 shrink-0 font-mono text-[10px] text-muted-foreground">
                    {idx + 1}
                  </span>
                )}
                <span className="truncate font-medium">
                  {p.name.replace(/\.exe$/i, "")}
                  {p.count > 1 && <span className="ml-1 text-muted-foreground">×{p.count}</span>}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-2 font-mono text-[11px]">
                {effW >= 290 && (
                  <div
                    className={cn(
                      "h-1.5 overflow-hidden rounded-full bg-foreground/10",
                      effW >= 460 ? "w-20" : "w-12"
                    )}
                  >
                    <div
                      className={cn(
                        "h-full rounded-full transition-[width] duration-500 ease-[cubic-bezier(0.22,1,0.36,1)]",
                        sortBy === "cpu" ? "bg-chart-1/85" : "bg-chart-3/85"
                      )}
                      style={{ width: `${Math.min(100, barPct)}%` }}
                    />
                  </div>
                )}
                {effW >= 210 && (
                  <span
                    className={cn(
                      "w-14 text-right",
                      sortBy === "ram" ? "font-semibold text-foreground" : "text-muted-foreground"
                    )}
                  >
                    {formatRamMb(p.ramMb)}
                  </span>
                )}
                <span
                  className={cn(
                    "w-11 text-right",
                    sortBy === "cpu" ? "font-semibold text-foreground" : "text-muted-foreground"
                  )}
                >
                  {p.cpuPct.toFixed(1)}%
                </span>
              </div>
            </div>
          )
        })}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 6. Clock Widget — micro, bar, StandBy hero + live status pill when large
 * ==========================================================================*/
const ClockWidget = React.memo(function ClockWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const [now, setNow] = React.useState(() => new Date())
  React.useEffect(() => {
    const id = setInterval(() => setNow(new Date()), 1000)
    return () => clearInterval(id)
  }, [])
  const timeStr = now.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
  const secStr = now.toLocaleTimeString("en-GB", { second: "2-digit" })
  const shortDate = now.toLocaleDateString("en-US", {
    weekday: "short",
    month: "short",
    day: "numeric",
  })
  const fullDate = now.toLocaleDateString("en-US", {
    weekday: "long",
    month: "long",
    day: "numeric",
  })

  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col items-center justify-center overflow-hidden p-1.5 tabular-nums"
      >
        <span className="font-mono text-lg font-bold leading-none">{timeStr}</span>
        <span className="font-mono text-[10px] text-muted-foreground">:{secStr}</span>
      </Card>
    )
  }

  if (effH < 125) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-3 py-2 tabular-nums"
      >
        <div className="flex items-baseline gap-1 font-mono font-bold leading-none">
          <span className="text-2xl">{timeStr}</span>
          <span className="text-xs text-muted-foreground">:{secStr}</span>
        </div>
        {effW >= 220 && (
          <span className="truncate text-xs capitalize text-muted-foreground">
            {effW >= 340 ? fullDate : shortDate}
          </span>
        )}
      </Card>
    )
  }

  return (
    <Card
      ref={boxRef}
      size="sm"
      className="[container-type:size] flex h-full min-h-0 flex-col items-center justify-center gap-2 overflow-hidden p-3 text-center tabular-nums"
    >
      <div className="flex items-baseline gap-1 whitespace-nowrap font-mono font-bold tracking-tight leading-none">
        <span className="text-[clamp(1.5rem,min(25cqw,32cqh),4.75rem)]">{timeStr}</span>
        {effW >= 210 && (
          <span className="text-[clamp(0.85rem,min(8cqw,12cqh),1.5rem)] text-muted-foreground">
            :{secStr}
          </span>
        )}
      </div>
      <span className="flex items-center gap-1 text-xs capitalize text-muted-foreground">
        <ClockIcon className="size-3 shrink-0" />
        <span className="truncate">{effW >= 270 ? fullDate : shortDate}</span>
      </span>
      {effH >= 220 && snapshot && (
        <div className="flex items-center gap-2 rounded-full border bg-muted/30 px-2.5 py-0.5 font-mono text-[11px] text-muted-foreground">
          <span>CPU {formatTempShort(snapshot.cpu.tctl)}</span>
          <span>·</span>
          <span>GPU {formatTempShort(snapshot.gpu.core)}</span>
          <span>·</span>
          <span>RAM {Math.round(snapshot.ram.usedPct)}%</span>
        </div>
      )}
    </Card>
  )
})

/* ============================================================================
 * 7. RAM Widget — adds Top-5 RAM consumers when tall!
 * ==========================================================================*/
const RamWidget = React.memo(function RamWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const ram = snapshot?.ram
  const dimms = snapshot?.memory ?? []
  const topRam = React.useMemo(
    () =>
      [...(snapshot?.topProcesses ?? [])]
        .sort((a, b) => b.ramMb - a.ramMb)
        .slice(0, 6),
    [snapshot?.topProcesses]
  )

  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col items-center justify-center gap-1 overflow-hidden p-2 text-center tabular-nums"
      >
        <span className="text-[10px] leading-none text-muted-foreground">RAM</span>
        <span className="font-mono text-lg font-bold leading-none">
          {ram ? `${Math.round(ram.usedPct)}%` : "—"}
        </span>
        <Progress value={ram?.usedPct ?? 0} max={100} />
      </Card>
    )
  }

  if (effH < 125) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col justify-center gap-1.5 overflow-hidden px-3 py-2 tabular-nums"
      >
        <div className="flex items-center justify-between gap-2 text-xs">
          <span className="flex items-center gap-1 text-muted-foreground">
            <MemoryStickIcon className="size-3.5" />
            RAM
          </span>
          <div className="flex items-center gap-2 font-mono">
            <span className="font-semibold">{ram ? `${ram.usedGb}/${ram.totalGb} GB` : "—"}</span>
            {effW >= 290 && ram && (
              <span className="text-[11px] text-muted-foreground">
                {(ram.totalGb - ram.usedGb).toFixed(1)} GB free
              </span>
            )}
          </div>
        </div>
        <Progress value={ram?.usedPct ?? 0} max={100} />
      </Card>
    )
  }

  const showTopRam = effH >= 235 && topRam.length > 0
  const ramMaxMb = Math.max(1024, topRam[0]?.ramMb ?? 1024)
  const ramRows = Math.min(6, Math.max(3, Math.floor((effH - 180) / 22)))

  return (
    <Card
      ref={boxRef}
      size="sm"
      className="[container-type:size] flex h-full min-h-0 flex-col gap-2 overflow-hidden"
    >
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <MemoryStickIcon className="size-3.5" />
          Memory
        </CardTitle>
        <CardAction>
          <Badge variant="secondary" className="font-mono tabular-nums">
            {ram ? `${Math.round(ram.usedPct)}%` : "—"}
          </Badge>
        </CardAction>
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 tabular-nums">
        <div className="flex flex-col gap-1.5">
          <div className="flex items-baseline justify-between gap-1 whitespace-nowrap">
            <span className="font-mono text-[clamp(1.15rem,min(15cqw,20cqh),2.75rem)] font-bold leading-none">
              {ram ? `${ram.usedGb} GB` : "—"}
            </span>
            <span className="font-mono text-[11px] text-muted-foreground">
              /{ram ? `${ram.totalGb}` : "—"}
            </span>
          </div>
          <Progress value={ram?.usedPct ?? 0} max={100} />
        </div>

        <div className="grid shrink-0 grid-cols-2 gap-1.5">
          {dimms.length > 0 ? (
            dimms.slice(0, 2).map((m, i) => (
              <MiniStatBox key={m.id} label={`DIMM #${i + 1}`} value={`${m.temp}°`} />
            ))
          ) : (
            <>
              <MiniStatBox
                label="Free"
                value={ram ? `${(ram.totalGb - ram.usedGb).toFixed(1)} GB` : "—"}
              />
              <MiniStatBox label="Total" value={ram ? `${ram.totalGb} GB` : "—"} />
            </>
          )}
        </div>

        {showTopRam && (
          <div className="flex min-h-0 flex-1 flex-col gap-1 border-t pt-1.5 text-[11px]">
            <span className="shrink-0 text-[10px] font-medium text-muted-foreground">
              Top RAM
            </span>
            <div className="flex min-h-0 flex-1 flex-col gap-1 overflow-hidden">
              {topRam.slice(0, ramRows).map((p) => (
                <div key={p.name} className="flex shrink-0 items-center justify-between gap-2">
                  <span className="min-w-0 flex-1 truncate font-medium">
                    {p.name.replace(/\.exe$/i, "")}
                  </span>
                  {effW >= 230 && (
                    <div className="h-1.5 w-12 shrink-0 overflow-hidden rounded-full bg-foreground/10">
                      <div
                        className="h-full rounded-full bg-chart-3/85"
                        style={{ width: `${Math.min(100, Math.max(6, (p.ramMb / ramMaxMb) * 100))}%` }}
                      />
                    </div>
                  )}
                  <span className="w-14 shrink-0 text-right font-mono text-muted-foreground">
                    {formatRamMb(p.ramMb)}
                  </span>
                </div>
              ))}
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 8. Network Widget — live 60s dual sparkline & peak speed when large!
 * ==========================================================================*/
const NetworkWidget = React.memo(function NetworkWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const net = snapshot?.network
  const [history, setHistory] = React.useState<{
    lastTs: number | undefined
    down: number[]
    up: number[]
    peakDown: number
    peakUp: number
  }>({ lastTs: undefined, down: [], up: [], peakDown: 0, peakUp: 0 })

  if (net && snapshot?.ts !== history.lastTs) {
    setHistory({
      lastTs: snapshot?.ts,
      down: [...history.down.slice(-59), net.downMbps],
      up: [...history.up.slice(-59), net.upMbps],
      peakDown: Math.max(history.peakDown, net.downMbps),
      peakUp: Math.max(history.peakUp, net.upMbps),
    })
  }

  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col items-center justify-center gap-1 overflow-hidden p-1.5 font-mono text-[10px] tabular-nums"
      >
        <span className="flex items-center gap-0.5 text-chart-3">
          <ArrowDownIcon className="size-2.5" />
          {formatMbpsCompact(net?.downMbps ?? 0)}
        </span>
        <span className="flex items-center gap-0.5 text-chart-5">
          <ArrowUpIcon className="size-2.5" />
          {formatMbpsCompact(net?.upMbps ?? 0)}
        </span>
      </Card>
    )
  }

  if (effH < 125) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-3 py-2 font-mono text-xs tabular-nums"
      >
        {effW >= 240 && (
          <span className="flex items-center gap-1 truncate font-sans text-muted-foreground">
            <NetworkIcon className="size-3.5 shrink-0" />
            <span className="truncate">{net?.adapter || "Network"}</span>
          </span>
        )}
        <div className="flex flex-1 items-center justify-between gap-2.5 sm:flex-initial">
          <span className="flex items-center gap-0.5 font-semibold text-chart-3">
            <ArrowDownIcon className="size-3.5" />
            {formatMbps(net?.downMbps ?? 0)}
          </span>
          <span className="flex items-center gap-0.5 font-semibold text-chart-5">
            <ArrowUpIcon className="size-3.5" />
            {formatMbps(net?.upMbps ?? 0)}
          </span>
        </div>
        {effW >= 400 && net?.downTotalGb != null && (
          <span className="shrink-0 text-[11px] text-muted-foreground">
            ↓{net.downTotalGb} / ↑{net.upTotalGb ?? 0} GB
          </span>
        )}
      </Card>
    )
  }

  const showSparkline = (effH >= 225 || effW >= 380) && history.down.length >= 2

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 truncate text-xs font-medium text-muted-foreground">
          <NetworkIcon className="size-3.5 shrink-0" />
          <span className="truncate">{net?.adapter || "Network"}</span>
        </CardTitle>
        {effW >= 240 && history.peakDown > 0 && (
          <CardAction>
            <Badge variant="outline" className="font-mono text-[10px] tabular-nums">
              Peak ↓ {formatMbps(history.peakDown)}
            </Badge>
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 font-mono tabular-nums">
        <div className={cn("grid shrink-0 gap-1.5", effW >= 290 ? "grid-cols-2" : "grid-cols-1")}>
          <div className="flex items-center justify-between gap-1 rounded-lg border bg-muted/30 px-2.5 py-1.5">
            <span className="flex items-center gap-1 font-sans text-xs text-muted-foreground">
              <ArrowDownIcon className="size-3.5 shrink-0 text-chart-3" />
              {effW >= 210 && "Down"}
            </span>
            <span className="whitespace-nowrap text-xs font-bold text-chart-3 sm:text-sm">
              {formatMbps(net?.downMbps ?? 0)}
            </span>
          </div>
          <div className="flex items-center justify-between gap-1 rounded-lg border bg-muted/30 px-2.5 py-1.5">
            <span className="flex items-center gap-1 font-sans text-xs text-muted-foreground">
              <ArrowUpIcon className="size-3.5 shrink-0 text-chart-5" />
              {effW >= 210 && "Up"}
            </span>
            <span className="whitespace-nowrap text-xs font-bold text-chart-5 sm:text-sm">
              {formatMbps(net?.upMbps ?? 0)}
            </span>
          </div>
        </div>

        {showSparkline && (
          <div className="min-h-14 flex-1 rounded-lg border bg-muted/20 p-1.5">
            <MiniSparkline
              series={history.down}
              secondary={history.up}
              color="var(--chart-3)"
              secondaryColor="var(--chart-5)"
              minVal={0}
            />
          </div>
        )}

        {(net?.downTotalGb != null || net?.upTotalGb != null) && (
          <div className="flex shrink-0 justify-between text-[11px] text-muted-foreground">
            <span>↓ {net?.downTotalGb ?? 0} GB</span>
            <span>↑ {net?.upTotalGb ?? 0} GB</span>
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 9. Disks Widget — bar, 2/4-col cards, detailed GB + all NVMe temps when large
 * ==========================================================================*/
const DisksWidget = React.memo(function DisksWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const vols = snapshot?.volumes ?? []
  const drives = snapshot?.drives ?? []

  if (effH < 125) {
    const count = effW >= 340 ? 4 : effW >= 240 ? 3 : 2
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center gap-1.5 overflow-hidden px-2.5 py-1.5 tabular-nums"
      >
        {vols.slice(0, count).map((v) => (
          <div
            key={v.letter}
            className="flex min-w-0 flex-1 flex-col gap-1 rounded-md border bg-muted/30 px-2 py-1 text-[11px]"
          >
            <div className="flex items-center justify-between">
              <span className="font-semibold">{v.letter}</span>
              <span className="font-mono text-muted-foreground">{Math.round(v.usedPct)}%</span>
            </div>
            <Progress value={v.usedPct} max={100} />
          </div>
        ))}
      </Card>
    )
  }

  const showDetails = effH >= 225
  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <HardDriveIcon className="size-3.5" />
          Storage
        </CardTitle>
        {drives.length > 0 && (
          <CardAction>
            <Badge variant="outline" className="font-mono text-[11px] tabular-nums">
              NVMe {drives[0].temp}°
            </Badge>
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 tabular-nums">
        <div
          className={cn(
            "grid flex-1 gap-1.5 text-[11px]",
            effW >= 310 ? "grid-cols-4" : "grid-cols-2"
          )}
        >
          {vols.slice(0, 4).map((v) => (
            <div
              key={v.letter}
              className="flex flex-col justify-center gap-1 rounded-lg border bg-muted/30 px-2 py-1.5"
            >
              <div className="flex items-center justify-between">
                <span className="font-semibold">{v.letter}</span>
                <span className="font-mono text-muted-foreground">{Math.round(v.usedPct)}%</span>
              </div>
              <Progress value={v.usedPct} max={100} />
              <span className="truncate font-mono text-[10px] text-muted-foreground">
                {showDetails
                  ? `${formatFreeSpace(v.freeGb)} / ${formatFreeSpace(v.totalGb)}`
                  : formatFreeSpace(v.freeGb)}
              </span>
            </div>
          ))}
        </div>
        {showDetails && drives.length > 0 && (
          <div className="grid shrink-0 grid-cols-2 gap-1.5">
            {drives.slice(0, 4).map((d) => (
              <MiniStatBox key={d.id} label={d.name} value={`${d.temp}°`} />
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 10. Fans Widget — packed from top with RPM bars + motherboard temps when tall
 * ==========================================================================*/
const FansWidget = React.memo(function FansWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const fans = snapshot?.fans ?? []
  const mobo = snapshot?.mobo ?? []
  const cpuRpm = snapshot?.cpu.fanRpm ?? fans[0]?.rpm ?? null

  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col items-center justify-center gap-0.5 overflow-hidden p-1.5 text-center tabular-nums"
      >
        <FanIcon className="size-3.5 text-muted-foreground" />
        <span className="font-mono text-base font-bold leading-none">
          {cpuRpm != null ? cpuRpm : "—"}
        </span>
        <span className="text-[9px] text-muted-foreground">RPM</span>
      </Card>
    )
  }

  if (effH < 125) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-3 py-2 font-mono text-xs tabular-nums"
      >
        <span className="flex items-center gap-1 font-sans text-muted-foreground">
          <FanIcon className="size-3.5" />
          {effW >= 230 && "Fans"}
        </span>
        <div className="flex items-center gap-2.5">
          <span>CPU {snapshot?.cpu.fanRpm ?? "—"}</span>
          {effW >= 210 && <span>GPU {snapshot?.gpu.fanRpm ?? "—"}</span>}
        </div>
      </Card>
    )
  }

  const allFans = [
    ...(snapshot?.gpu.fanRpm != null
      ? [{ id: "gpu-fan", name: "GPU Fan", rpm: snapshot.gpu.fanRpm }]
      : []),
    ...fans.map((f) => ({ id: f.id, name: f.name, rpm: f.rpm })),
  ]
  const showMobo = effH >= 245 && mobo.length > 0
  const maxFans = Math.max(2, Math.min(6, Math.floor((effH - (showMobo ? 140 : 58)) / 36)))

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <FanIcon className="size-3.5" />
          Cooling
        </CardTitle>
        <CardAction>
          <Badge variant="secondary" className="font-mono text-[10px]">
            {allFans.length}
          </Badge>
        </CardAction>
      </CardHeader>
      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 text-xs tabular-nums">
        <div className="flex flex-col gap-1.5">
          {allFans.length === 0 ? (
            <span className="text-muted-foreground">No data</span>
          ) : (
            allFans.slice(0, maxFans).map((f) => (
              <div
                key={f.id}
                className="flex flex-col gap-1 rounded-md border bg-muted/25 px-2 py-1"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-muted-foreground">{f.name}</span>
                  <span className="shrink-0 font-mono font-semibold">{f.rpm} RPM</span>
                </div>
                <Progress value={Math.min(100, Math.round((f.rpm / 2500) * 100))} max={100} />
              </div>
            ))
          )}
        </div>

        {showMobo && (
          <div className="flex shrink-0 flex-col gap-1 border-t pt-1.5">
            <span className="text-[10px] font-medium text-muted-foreground">Board</span>
            <div className="grid grid-cols-2 gap-1.5">
              {mobo.slice(0, 4).map((m) => (
                <MiniStatBox key={m.id} label={m.name} value={`${m.temp}°`} />
              ))}
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 11. Spikes Widget — packed list up to 15 spikes, duration + power when wide/tall
 * ==========================================================================*/
const SpikesWidget = React.memo(function SpikesWidget({
  spikes,
  colSpan,
  rowSpan,
}: {
  spikes: SpikeEvent[]
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const [listRef, listSize] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95
  const latest = spikes[0]

  if (effH < 120) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-3 py-2 text-xs tabular-nums"
      >
        <span className="flex min-w-0 items-center gap-1.5 text-muted-foreground">
          <ZapIcon className="size-3.5 shrink-0 text-thermal-warm" />
          {latest ? (
            <span className="truncate font-medium text-foreground">
              {latest.topProcess.replace(/\.exe$/i, "")}
            </span>
          ) : (
            "No spikes ≥ 70°"
          )}
        </span>
        {latest && (
          <div className="flex shrink-0 items-center gap-2 font-mono">
            {effW >= 290 && (
              <span className="text-[11px] text-muted-foreground">
                {new Date(latest.ts).toLocaleTimeString("en-GB", {
                  hour: "2-digit",
                  minute: "2-digit",
                })}
              </span>
            )}
            <span className="font-bold text-thermal-warm">{latest.peakTemp}°</span>
          </div>
        )}
      </Card>
    )
  }

  const maxTemp = spikes.reduce((acc, s) => Math.max(acc, s.peakTemp), 0)
  const listH = listSize.h || Math.max(60, effH - 55)
  const maxRows = Math.max(2, Math.min(15, Math.floor((listH + 4) / 30)))
  const showMeta = effW >= 320

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <ZapIcon className="size-3.5" />
          Spikes &ge; 70°
        </CardTitle>
        <CardAction>
          <Badge variant="secondary" className="font-mono text-[11px] tabular-nums">
            {spikes.length > 0 ? `${spikes.length} · max ${maxTemp.toFixed(1)}°` : "0"}
          </Badge>
        </CardAction>
      </CardHeader>
      <CardContent ref={listRef} className="flex min-h-0 flex-1 flex-col gap-1.5 overflow-hidden text-xs tabular-nums">
        {spikes.length === 0 ? (
          <span className="text-muted-foreground">No spikes</span>
        ) : (
          spikes.slice(0, maxRows).map((s) => (
            <div
              key={`${s.ts}-${s.peakTemp}`}
              className="flex shrink-0 items-center justify-between gap-2 rounded-md border bg-muted/25 px-2 py-1"
            >
              <span className="min-w-0 flex-1 truncate font-medium">
                {s.topProcess.replace(/\.exe$/i, "")}
              </span>
              <div className="flex shrink-0 items-center gap-2 font-mono text-[11px]">
                {showMeta && s.powerW != null && (
                  <span className="text-muted-foreground">{Math.round(s.powerW)} W</span>
                )}
                {showMeta && (
                  <span className="text-muted-foreground">{s.durationSec}s</span>
                )}
                {effW >= 220 && (
                  <span className="text-muted-foreground">
                    {new Date(s.ts).toLocaleTimeString("en-GB", {
                      hour: "2-digit",
                      minute: "2-digit",
                    })}
                  </span>
                )}
                <span className="font-semibold text-thermal-warm">{s.peakTemp}°</span>
              </div>
            </div>
          ))
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 12. Mixer Widget — 1-tap audio outputs + per-app 120fps GPU spring faders
 * ==========================================================================*/
function shortOutputName(raw: string): string {
  const trimmed = raw.trim()
  const match = /^([^(]+?)\s*\((.+)\)$/.exec(trimmed)
  if (match) {
    const outer = match[1].trim()
    const inner = match[2].trim()
    if (inner.length > outer.length) {
      const cleaned = inner.replace(/^\d+-\s*/, "").trim()
      if (cleaned) return cleaned
    }
  }
  return trimmed
}

const MixerSessionRow = React.memo(function MixerSessionRow({
  session,
  compact,
  wide,
  onAudioChange,
}: {
  session: AudioSession
  compact: boolean
  wide: boolean
  onAudioChange: (patch: AudioPatch) => void
}) {
  const handleVolume = React.useCallback(
    (v: number) => onAudioChange({ appId: session.id, volume: v }),
    [onAudioChange, session.id]
  )
  const handleMute = React.useCallback(
    () => onAudioChange({ appId: session.id, mute: !session.muted }),
    [onAudioChange, session.id, session.muted]
  )

  return (
    <div className="flex shrink-0 items-center gap-1.5">
      {wide && (
        <span
          title={session.name}
          className={cn(
            "w-24 shrink-0 truncate text-xs font-medium",
            session.muted ? "text-muted-foreground line-through" : "text-foreground"
          )}
        >
          {session.name}
        </span>
      )}
      <Button
        variant={session.muted ? "destructive" : "secondary"}
        size={compact ? "icon-xs" : "icon-sm"}
        className="shrink-0"
        onClick={handleMute}
        aria-label={`Mute ${session.name}`}
      >
        {session.muted ? <VolumeXIcon /> : <Volume2Icon />}
      </Button>
      <HorizontalSpringFader
        value={session.volume}
        muted={session.muted}
        onChange={handleVolume}
        ariaLabel={`${session.name} volume`}
        className={cn("min-w-0 flex-1", compact ? "h-7 rounded-lg" : "h-8")}
        leftContent={
          wide ? (
            <span className="sr-only">{session.name}</span>
          ) : (
            <span
              className={cn(
                "truncate text-xs font-medium",
                session.muted ? "text-muted-foreground line-through" : "text-foreground"
              )}
            >
              {session.name}
            </span>
          )
        }
      />
    </div>
  )
})

const EMPTY_OUTPUTS: NonNullable<import("@/types").AudioState["outputs"]> = []
const EMPTY_SESSIONS: AudioSession[] = []

const MixerWidget = React.memo(function MixerWidget({
  colSpan,
  rowSpan,
  onAudioChange,
}: {
  colSpan: number
  rowSpan: number
  onAudioChange: (patch: AudioPatch) => void
}) {
  const audio = React.useSyncExternalStore(deckStore.subscribeAudio, deckStore.getAudio)
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const outputs = audio?.outputs ?? EMPTY_OUTPUTS
  const sessions = audio?.sessions ?? EMPTY_SESSIONS
  const activeOutput = outputs.find((o) => o.active) ?? outputs[0]

  const cycleOutput = React.useCallback(() => {
    if (outputs.length <= 1) return
    const idx = outputs.findIndex((o) => o.active)
    const next = outputs[(idx + 1 + outputs.length) % outputs.length]
    if (next) onAudioChange({ outputId: next.id })
  }, [outputs, onAudioChange])

  // Compact 1-row bar mode
  if (effH < 125) {
    const visibleSessions = sessions.slice(0, effW >= 420 ? 2 : 1)
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-2.5 py-1.5"
      >
        {activeOutput && (
          <button
            type="button"
            title={activeOutput.name}
            onClick={cycleOutput}
            className="inline-flex shrink-0 items-center gap-1.5 rounded-full border border-chart-3/50 bg-chart-3/12 px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-chart-3/20"
          >
            <span className="size-1.5 shrink-0 rounded-full bg-thermal-cool" />
            <span className="max-w-28 truncate">{shortOutputName(activeOutput.name)}</span>
          </button>
        )}
        {visibleSessions.length === 0 ? (
          <span className="truncate text-xs text-muted-foreground">No active audio apps</span>
        ) : (
          <div className="flex min-w-0 flex-1 items-center gap-2">
            {visibleSessions.map((s) => (
              <div key={s.id} className="min-w-0 flex-1">
                <MixerSessionRow
                  session={s}
                  compact
                  wide={false}
                  onAudioChange={onAudioChange}
                />
              </div>
            ))}
          </div>
        )}
      </Card>
    )
  }

  const compactRows = effH < 195
  const wideRows = effW >= 360

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <SlidersHorizontalIcon className="size-3.5 shrink-0" />
          Mixer
        </CardTitle>
        <CardAction>
          <Badge variant="secondary" className="font-mono text-[10px] tabular-nums">
            {sessions.length} {sessions.length === 1 ? "app" : "apps"}
          </Badge>
        </CardAction>
      </CardHeader>

      {outputs.length > 0 && (
        <div className="flex shrink-0 items-center gap-1 overflow-x-auto px-(--card-spacing) no-scrollbar">
          {outputs.map((out) => (
            <button
              key={out.id}
              type="button"
              title={out.name}
              onClick={() => {
                if (!out.active) onAudioChange({ outputId: out.id })
              }}
              className={cn(
                "inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2 py-0.5 text-[11px] leading-tight transition-colors duration-150",
                out.active
                  ? "border-chart-3/50 bg-chart-3/12 font-medium text-foreground"
                  : "border-border/70 bg-muted/30 text-muted-foreground hover:bg-muted/60 hover:text-foreground"
              )}
            >
              <span
                className={cn(
                  "size-1.5 shrink-0 rounded-full",
                  out.active ? "bg-thermal-cool" : "bg-muted-foreground/45"
                )}
              />
              <span className={cn("truncate", effW >= 360 ? "max-w-44" : "max-w-32")}>
                {shortOutputName(out.name)}
              </span>
            </button>
          ))}
        </div>
      )}

      <CardContent className="flex min-h-0 flex-1 flex-col gap-1.5 overflow-y-auto no-scrollbar">
        {sessions.length === 0 ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-1.5 text-center text-muted-foreground">
            <Volume2Icon className="size-4 opacity-50" />
            <span className="text-xs">No active audio apps</span>
          </div>
        ) : (
          sessions.map((session) => (
            <MixerSessionRow
              key={session.id}
              session={session}
              compact={compactRows}
              wide={wideRows}
              onAudioChange={onAudioChange}
            />
          ))
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 13. FPS Widget (RTSS) — live FPS, 1% low, frametime & rolling sparkline
 * ==========================================================================*/
const FpsWidget = React.memo(function FpsWidget({
  snapshot,
  frametimePoints,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  frametimePoints: number[]
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const rtss = snapshot?.rtss
  const active = Boolean(rtss?.active)
  const fpsVal = active && rtss ? Math.round(rtss.fps) : null
  const lowVal = active && rtss?.min1PctFps != null ? Math.round(rtss.min1PctFps) : null
  const ftText = active && rtss ? `${rtss.frametimeMs.toFixed(1)} ms` : "—"

  const toneClass = cn(
    "transition-colors duration-300",
    fpsVal != null && fpsVal < 30 && "text-thermal-hot",
    fpsVal != null && fpsVal >= 30 && fpsVal < 55 && "text-thermal-warm"
  )

  if (effW < 135 && effH < 135) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 flex-col items-center justify-center gap-0.5 overflow-hidden p-2 text-center tabular-nums"
      >
        <GaugeIcon className="size-3.5 text-muted-foreground" />
        <span className={cn("font-mono text-xl font-bold leading-none", toneClass)}>
          {fpsVal != null ? fpsVal : "—"}
        </span>
        <span className="text-[10px] leading-none text-muted-foreground">
          {active ? "FPS" : "RTSS"}
        </span>
      </Card>
    )
  }

  if (effH < 130) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-3 py-2 tabular-nums"
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <GaugeIcon className="size-3.5 shrink-0 text-muted-foreground" />
          <span className="truncate text-xs font-medium text-muted-foreground">
            {active ? rtss?.app || "FPS" : "Idle · RTSS"}
          </span>
          {active && rtss?.api && effW >= 245 && (
            <Badge variant="outline" className="shrink-0 font-mono text-[10px]">
              {rtss.api}
            </Badge>
          )}
        </div>
        {active && (
          <div className="flex shrink-0 items-baseline gap-2.5">
            <span className={cn("font-mono text-2xl font-bold leading-none", toneClass)}>
              {fpsVal}
              <span className="ml-0.5 text-[10px] font-medium text-muted-foreground">FPS</span>
            </span>
            {effW >= 260 && (
              <span className="font-mono text-[11px] text-muted-foreground">
                1% {lowVal != null ? lowVal : "—"} · {ftText}
              </span>
            )}
          </div>
        )}
      </Card>
    )
  }

  const showSparkline = active && effH >= 195 && effW >= 185 && frametimePoints.length >= 2
  const show3Cols = effW >= 290

  return (
    <Card
      ref={boxRef}
      size="sm"
      className="[container-type:size] flex h-full min-h-0 flex-col gap-2 overflow-hidden"
    >
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 truncate text-xs font-medium text-muted-foreground">
          <GaugeIcon className="size-3.5 shrink-0" />
          <span className="truncate">{active && rtss?.app ? rtss.app : "FPS"}</span>
        </CardTitle>
        <CardAction>
          <Badge variant="outline" className="font-mono text-[10px] tabular-nums">
            {active && rtss?.api ? rtss.api : "RTSS"}
          </Badge>
        </CardAction>
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 tabular-nums">
        {!active ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-1 text-center text-muted-foreground">
            <span className="font-mono text-sm font-semibold text-foreground/75">Idle · RTSS</span>
            {effH >= 160 && (
              <span className="text-[11px] text-muted-foreground">No active 3D app</span>
            )}
          </div>
        ) : (
          <>
            <div className="flex items-baseline justify-between gap-2">
              <div className="flex items-baseline gap-1.5">
                <span
                  className={cn(
                    "font-mono font-bold tracking-tight leading-none",
                    effW < 150
                      ? "text-[clamp(1.4rem,20cqmin,2.25rem)]"
                      : "text-[clamp(1.85rem,min(20cqw,22cqh),3.5rem)]",
                    toneClass
                  )}
                >
                  {fpsVal}
                </span>
                <span className="font-mono text-xs font-medium text-muted-foreground">FPS</span>
              </div>
              {effW >= 180 && (
                <span className="shrink-0 font-mono text-xs text-muted-foreground">{ftText}</span>
              )}
            </div>

            {showSparkline && (
              <div className="relative min-h-12 flex-1 rounded-lg border bg-muted/20 p-1.5">
                <div className="pointer-events-none absolute top-1 left-2 right-2 z-10 flex justify-between font-mono text-[10px] text-muted-foreground">
                  <span>Frametime</span>
                  <span className="text-foreground">{ftText}</span>
                </div>
                <MiniSparkline series={frametimePoints} color="var(--chart-5)" minVal={0} />
              </div>
            )}

            <div className={cn("grid shrink-0 gap-1.5", show3Cols ? "grid-cols-3" : "grid-cols-2")}>
              <MiniStatBox label="1% Low" value={lowVal != null ? `${lowVal}` : "—"} />
              <MiniStatBox label="Frametime" value={ftText} />
              {show3Cols && <MiniStatBox label="API" value={rtss?.api || "—"} />}
            </div>
          </>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 14. Controls Widget — 1.2s Hold-to-Confirm System Actions + OBS Studio v5
 * ==========================================================================*/
const HOLD_CONFIRM_MS = 1200
const RING_RADIUS = 15
const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS

const HoldActionButton = React.memo(function HoldActionButton({
  label,
  action,
  icon,
  compact,
  accentClass = "stroke-chart-3",
  onConfirm,
}: {
  label: string
  action: SystemAction
  icon: React.ReactNode
  compact: boolean
  accentClass?: string
  onConfirm: (action: SystemAction) => void
}) {
  const ringRef = React.useRef<SVGCircleElement>(null)
  const rafRef = React.useRef<number | null>(null)
  const startRef = React.useRef<number | null>(null)
  const doneTimerRef = React.useRef<number | null>(null)
  const [holding, setHolding] = React.useState(false)
  const [confirmed, setConfirmed] = React.useState(false)

  const resetRing = React.useCallback(() => {
    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current)
      rafRef.current = null
    }
    startRef.current = null
    if (ringRef.current) {
      ringRef.current.style.strokeDashoffset = String(RING_CIRCUMFERENCE)
      ringRef.current.style.opacity = "0"
    }
    setHolding(false)
  }, [])

  React.useEffect(() => {
    return () => {
      if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current)
      if (doneTimerRef.current !== null) window.clearTimeout(doneTimerRef.current)
    }
  }, [])

  const startHold = (e: React.PointerEvent<HTMLButtonElement>) => {
    if (e.pointerType === "mouse" && e.button !== 0) return
    e.currentTarget.setPointerCapture(e.pointerId)
    if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current)
    startRef.current = performance.now()
    setHolding(true)
    if (ringRef.current) {
      ringRef.current.style.opacity = "1"
      ringRef.current.style.strokeDashoffset = String(RING_CIRCUMFERENCE)
    }

    const tick = (now: number) => {
      const started = startRef.current
      if (started === null) return
      const progress = Math.min(1, (now - started) / HOLD_CONFIRM_MS)
      if (ringRef.current) {
        ringRef.current.style.strokeDashoffset = String(RING_CIRCUMFERENCE * (1 - progress))
      }
      if (progress >= 1) {
        resetRing()
        setConfirmed(true)
        onConfirm(action)
        if (doneTimerRef.current !== null) window.clearTimeout(doneTimerRef.current)
        doneTimerRef.current = window.setTimeout(() => {
          doneTimerRef.current = null
          setConfirmed(false)
        }, 1400)
        return
      }
      rafRef.current = window.requestAnimationFrame(tick)
    }

    rafRef.current = window.requestAnimationFrame(tick)
  }

  return (
    <button
      type="button"
      title={`Hold 1.2s to ${label.toLowerCase()}`}
      aria-label={`Hold to ${label}`}
      onPointerDown={startHold}
      onPointerUp={resetRing}
      onPointerCancel={resetRing}
      onLostPointerCapture={resetRing}
      className={cn(
        "relative flex items-center justify-center gap-1.5 rounded-xl border bg-muted/35 text-xs font-medium text-foreground touch-none select-none transition-[transform,background-color,border-color] duration-150 hover:bg-muted/60",
        compact ? "h-9 px-2" : "flex-col gap-1 py-2 px-1.5",
        holding && "scale-[0.96] border-chart-3/50 bg-muted/70",
        confirmed && "border-thermal-cool/60 bg-thermal-cool/10"
      )}
    >
      <div className="relative flex size-8 shrink-0 items-center justify-center">
        <svg viewBox="0 0 36 36" className="pointer-events-none absolute inset-0 size-8 -rotate-90">
          <circle
            cx="18"
            cy="18"
            r={RING_RADIUS}
            fill="none"
            strokeWidth="2.5"
            className="stroke-border/60"
          />
          <circle
            ref={ringRef}
            cx="18"
            cy="18"
            r={RING_RADIUS}
            fill="none"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeDasharray={RING_CIRCUMFERENCE}
            strokeDashoffset={RING_CIRCUMFERENCE}
            style={{ opacity: 0 }}
            className={accentClass}
          />
        </svg>
        <span className={cn("relative z-10 flex items-center justify-center", confirmed && "text-thermal-cool")}>
          {confirmed ? <CheckIcon className="size-3.5" /> : icon}
        </span>
      </div>
      <span className="truncate text-[11px] leading-none">{label}</span>
    </button>
  )
})

const ActionsWidget = React.memo(function ActionsWidget({
  snapshot,
  colSpan,
  rowSpan,
  onSystemAction,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
  onSystemAction: (action: SystemAction, scene?: string) => void
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const [clipSaved, setClipSaved] = React.useState(false)
  const clipTimerRef = React.useRef<number | null>(null)
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  React.useEffect(() => {
    return () => {
      if (clipTimerRef.current !== null) window.clearTimeout(clipTimerRef.current)
    }
  }, [])

  const obs = snapshot?.obs
  const obsConnected = Boolean(obs?.connected)

  const handleSaveClip = React.useCallback(() => {
    onSystemAction("obs_save_replay")
    setClipSaved(true)
    if (clipTimerRef.current !== null) window.clearTimeout(clipTimerRef.current)
    clipTimerRef.current = window.setTimeout(() => {
      clipTimerRef.current = null
      setClipSaved(false)
    }, 1200)
  }, [onSystemAction])

  // Compact 1-row bar mode
  if (effH < 125) {
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-2.5 py-1.5"
      >
        <div className="grid min-w-0 flex-1 grid-cols-3 gap-1.5">
          <HoldActionButton
            label="Lock"
            action="lock"
            icon={<LockIcon className="size-3.5" />}
            compact
            onConfirm={onSystemAction}
          />
          <HoldActionButton
            label="Display"
            action="monitor_off"
            icon={<MonitorOffIcon className="size-3.5" />}
            compact
            onConfirm={onSystemAction}
          />
          <HoldActionButton
            label="Sleep"
            action="sleep"
            icon={<MoonIcon className="size-3.5" />}
            compact
            accentClass="stroke-thermal-warm"
            onConfirm={onSystemAction}
          />
        </div>
        {obsConnected && effW >= 340 ? (
          <div className="flex shrink-0 items-center gap-1 border-l pl-2">
            <Button
              variant={obs?.recording ? "destructive" : "secondary"}
              size="xs"
              onClick={() => onSystemAction("obs_record")}
            >
              <VideoIcon data-icon="inline-start" />
              Rec
            </Button>
            <Button
              variant={obs?.streaming ? "destructive" : "secondary"}
              size="xs"
              onClick={() => onSystemAction("obs_stream")}
            >
              <RadioIcon data-icon="inline-start" />
              Live
            </Button>
          </div>
        ) : !obsConnected && effW >= 280 ? (
          <span className="shrink-0 rounded-full border border-border/60 bg-muted/30 px-2 py-0.5 text-[10px] text-muted-foreground">
            OBS offline
          </span>
        ) : null}
      </Card>
    )
  }

  const compactHold = effH < 190 && obsConnected

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <CommandIcon className="size-3.5 shrink-0" />
          Controls
        </CardTitle>
        <CardAction>
          {obsConnected ? (
            <Badge
              variant={obs?.recording || obs?.streaming ? "destructive" : "secondary"}
              className="gap-1.5 text-[10px]"
            >
              <span
                className={cn(
                  "size-1.5 rounded-full",
                  obs?.recording || obs?.streaming
                    ? "bg-thermal-hot animate-pulse"
                    : "bg-thermal-cool"
                )}
              />
              {obs?.recording
                ? obs.recordingPaused
                  ? "OBS Paused"
                  : "REC"
                : obs?.streaming
                  ? "LIVE"
                  : "OBS"}
            </Badge>
          ) : (
            <span className="inline-flex items-center gap-1 rounded-full border border-border/60 bg-muted/30 px-2 py-0.5 text-[10px] text-muted-foreground">
              <span className="size-1.5 rounded-full bg-muted-foreground/45" />
              OBS offline
            </span>
          )}
        </CardAction>
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col justify-between gap-2 overflow-y-auto no-scrollbar">
        <div className="grid shrink-0 grid-cols-3 gap-1.5">
          <HoldActionButton
            label="Lock"
            action="lock"
            icon={<LockIcon className="size-3.5" />}
            compact={compactHold}
            onConfirm={onSystemAction}
          />
          <HoldActionButton
            label="Display"
            action="monitor_off"
            icon={<MonitorOffIcon className="size-3.5" />}
            compact={compactHold}
            onConfirm={onSystemAction}
          />
          <HoldActionButton
            label="Sleep"
            action="sleep"
            icon={<MoonIcon className="size-3.5" />}
            compact={compactHold}
            accentClass="stroke-thermal-warm"
            onConfirm={onSystemAction}
          />
        </div>

        {obsConnected && obs && (
          <div className="flex shrink-0 flex-col gap-1.5">
            <div className={cn("grid gap-1.5", effW >= 290 ? "grid-cols-4" : "grid-cols-2")}>
              <Button
                variant={obs.recording ? "destructive" : "secondary"}
                size="xs"
                className="justify-center"
                onClick={() => onSystemAction("obs_record")}
              >
                <VideoIcon data-icon="inline-start" />
                Rec
              </Button>
              <Button
                variant={obs.streaming ? "destructive" : "secondary"}
                size="xs"
                className="justify-center"
                onClick={() => onSystemAction("obs_stream")}
              >
                <RadioIcon data-icon="inline-start" />
                Stream
              </Button>
              <Button
                variant={obs.replayBuffer ? "secondary" : "outline"}
                size="xs"
                className={cn(
                  "justify-center",
                  obs.replayBuffer && "border-thermal-cool/40 text-foreground"
                )}
                onClick={() => onSystemAction("obs_replay")}
              >
                <RotateCcwIcon data-icon="inline-start" />
                Replay
              </Button>
              <Button
                variant="secondary"
                size="xs"
                className="justify-center"
                disabled={!obs.replayBuffer}
                onClick={handleSaveClip}
              >
                {clipSaved ? (
                  <CheckIcon data-icon="inline-start" className="text-thermal-cool" />
                ) : (
                  <SaveIcon data-icon="inline-start" />
                )}
                Save Clip
              </Button>
            </div>

            {obs.scenes.length > 0 && (
              <div className="flex items-center gap-1 overflow-x-auto no-scrollbar">
                {obs.scenes.map((sceneName) => {
                  const activeScene = sceneName === obs.scene
                  return (
                    <button
                      key={sceneName}
                      type="button"
                      onClick={() => {
                        if (!activeScene) onSystemAction("obs_scene", sceneName)
                      }}
                      className={cn(
                        "inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] leading-tight transition-colors duration-150",
                        activeScene
                          ? "border-chart-3/50 bg-chart-3/12 font-medium text-foreground"
                          : "border-border/70 bg-muted/30 text-muted-foreground hover:bg-muted/60 hover:text-foreground"
                      )}
                    >
                      <span
                        className={cn(
                          "size-1.5 shrink-0 rounded-full",
                          activeScene ? "bg-chart-3" : "bg-muted-foreground/45"
                        )}
                      />
                      <span className="max-w-28 truncate">{sceneName}</span>
                    </button>
                  )
                })}
              </div>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  )
})

/* ============================================================================
 * 15. AI Agents Widget — active, background task, and unread done sessions
 * ==========================================================================*/
const EMPTY_AI_SESSIONS: AiSession[] = []

function formatRelativeAge(sec: number): string {
  if (sec < 45) return "now"
  if (sec < 3600) return `${Math.max(1, Math.floor(sec / 60))}m`
  if (sec < 86400) return `${Math.floor(sec / 3600)}h`
  return `${Math.floor(sec / 86400)}d`
}

const AiSessionsWidget = React.memo(function AiSessionsWidget({
  snapshot,
  colSpan,
  rowSpan,
}: {
  snapshot: Snapshot | null
  colSpan: number
  rowSpan: number
}) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  const effW = w || colSpan * 95
  const effH = h || rowSpan * 95

  const rawSessions = snapshot?.aiSessions ?? EMPTY_AI_SESSIONS
  const sessions = React.useMemo(
    () =>
      rawSessions.filter(
        (s) => s.status === "active" || s.status === "background" || s.status === "done"
      ),
    [rawSessions]
  )
  const activeCount = React.useMemo(
    () => sessions.filter((s) => s.status === "active").length,
    [sessions]
  )
  const bgCount = React.useMemo(
    () => sessions.filter((s) => s.status === "background").length,
    [sessions]
  )
  const doneCount = React.useMemo(
    () => sessions.filter((s) => s.status === "done").length,
    [sessions]
  )
  const headerSummary = React.useMemo(() => {
    const parts: string[] = []
    if (activeCount > 0) parts.push(`${activeCount} active`)
    if (bgCount > 0) parts.push(`${bgCount} bg`)
    if (doneCount > 0) parts.push(`${doneCount} done`)
    return parts.length > 0 ? parts.join(" · ") : "Idle"
  }, [activeCount, bgCount, doneCount])

  if (effH < 125) {
    const first = sessions[0]
    const firstLabel = first ? first.title || first.project : ""
    const subCount = first?.subagents?.length ?? 0
    return (
      <Card
        ref={boxRef}
        size="sm"
        className="flex h-full min-h-0 items-center justify-between gap-2 overflow-hidden px-3 py-2 text-xs tabular-nums"
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <BotIcon className="size-3.5 shrink-0 text-muted-foreground" />
          {first ? (
            <>
              {first.status === "done" ? (
                <CheckCircle2Icon className="size-3.5 shrink-0 text-thermal-cool" />
              ) : (
                <span
                  className={cn(
                    "size-1.5 shrink-0 rounded-full animate-pulse",
                    first.status === "background" ? "bg-chart-3" : "bg-thermal-cool"
                  )}
                />
              )}
              <Badge variant="secondary" className="shrink-0 text-[10px]">
                {first.tool}
              </Badge>
              <span title={firstLabel} className="truncate font-medium">
                {firstLabel}
              </span>
              {first.status === "background" && (
                <span className="shrink-0 rounded-full border border-chart-3/40 bg-chart-3/12 px-1.5 py-0.5 font-mono text-[10px] leading-none text-chart-3">
                  BG task
                </span>
              )}
              {first.status === "done" && (
                <span className="shrink-0 rounded-full border border-thermal-cool/40 bg-thermal-cool/12 px-1.5 py-0.5 font-mono text-[10px] leading-none text-thermal-cool">
                  Done
                </span>
              )}
              {subCount > 0 && (
                <span className="shrink-0 rounded-full border border-border/70 bg-muted/60 px-1.5 py-0.5 font-mono text-[10px] leading-none text-muted-foreground">
                  +{subCount}
                </span>
              )}
            </>
          ) : (
            <span className="truncate text-muted-foreground">No active AI agents</span>
          )}
        </div>
        {first && (
          <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
            {formatRelativeAge(first.updatedAgoSec)}
          </span>
        )}
      </Card>
    )
  }

  const showCpu = effW >= 320
  const showRam = effW >= 250

  return (
    <Card ref={boxRef} size="sm" className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
      <CardHeader className="shrink-0">
        <CardTitle className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <BotIcon className="size-3.5 shrink-0" />
          AI Agents
        </CardTitle>
        <CardAction>
          <Badge variant="secondary" className="gap-1.5 font-mono text-[10px] tabular-nums">
            {activeCount > 0 ? (
              <span className="size-1.5 rounded-full bg-thermal-cool animate-pulse" />
            ) : bgCount > 0 ? (
              <span className="size-1.5 rounded-full bg-chart-3 animate-pulse" />
            ) : doneCount > 0 ? (
              <CheckCircle2Icon className="size-3 text-thermal-cool" />
            ) : null}
            {headerSummary}
          </Badge>
        </CardAction>
      </CardHeader>

      <CardContent className="flex min-h-0 flex-1 flex-col gap-1.5 overflow-y-auto no-scrollbar text-xs tabular-nums">
        {sessions.length === 0 ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-1.5 text-center text-muted-foreground">
            <BotIcon className="size-4 opacity-50" />
            <span className="text-xs">No active AI agents</span>
          </div>
        ) : (
          sessions.map((s) => {
            const displayTitle = s.title || s.project
            const subs = s.subagents ?? []
            const isBg = s.status === "background"
            const isDone = s.status === "done"
            return (
              <div
                key={s.id}
                className={cn(
                  "flex shrink-0 flex-col gap-1.5 rounded-lg border px-2 py-1.5",
                  isDone
                    ? "border-thermal-cool/35 bg-thermal-cool/5"
                    : isBg
                      ? "border-chart-3/35 bg-chart-3/5"
                      : "bg-muted/25"
                )}
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-1 items-center gap-1.5">
                    {isDone ? (
                      <CheckCircle2Icon className="size-3.5 shrink-0 text-thermal-cool" />
                    ) : (
                      <span
                        className={cn(
                          "size-1.5 shrink-0 rounded-full animate-pulse",
                          isBg ? "bg-chart-3" : "bg-thermal-cool"
                        )}
                      />
                    )}
                    <span className="shrink-0 rounded-full border border-border/70 bg-secondary/75 px-1.5 py-0.5 text-[10px] font-medium leading-none text-foreground">
                      {s.tool}
                    </span>
                    <span
                      title={displayTitle}
                      className="min-w-0 truncate font-medium text-foreground"
                    >
                      {displayTitle}
                    </span>
                    {isBg && (
                      <span className="shrink-0 rounded-full border border-chart-3/40 bg-chart-3/12 px-1.5 py-0.5 font-mono text-[10px] leading-none text-chart-3">
                        BG task
                      </span>
                    )}
                    {isDone && (
                      <span className="shrink-0 rounded-full border border-thermal-cool/40 bg-thermal-cool/12 px-1.5 py-0.5 font-mono text-[10px] leading-none text-thermal-cool">
                        Done
                      </span>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-2 font-mono text-[11px] text-muted-foreground">
                    {!isDone && showCpu && s.cpuPct != null && s.cpuPct > 0 && (
                      <span>{s.cpuPct.toFixed(1)}%</span>
                    )}
                    {!isDone && showRam && s.ramMb != null && s.ramMb > 0 && (
                      <span>{formatRamMb(Math.round(s.ramMb))}</span>
                    )}
                    <span className="w-8 text-right text-foreground/85">
                      {formatRelativeAge(s.updatedAgoSec)}
                    </span>
                  </div>
                </div>

                {subs.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5 border-t border-border/40 pt-1.5 pl-1">
                    <CornerDownRightIcon className="size-3 shrink-0 text-muted-foreground/70" />
                    {subs.map((sub) => {
                      const isRunning = sub.status === "running"
                      return (
                        <span
                          key={sub.id}
                          title={`${sub.name} (${sub.status})`}
                          className={cn(
                            "inline-flex max-w-44 items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] leading-none",
                            isRunning
                              ? "border-thermal-cool/35 bg-thermal-cool/10 text-foreground"
                              : "border-border/60 bg-background/50 text-muted-foreground"
                          )}
                        >
                          <span
                            className={cn(
                              "size-1.5 shrink-0 rounded-full",
                              isRunning
                                ? "bg-thermal-cool animate-pulse"
                                : "bg-muted-foreground/50"
                            )}
                          />
                          <span className="truncate">{sub.name}</span>
                        </span>
                      )
                    })}
                  </div>
                )}
              </div>
            )
          })
        )}
      </CardContent>
    </Card>
  )
})

const EMPTY_PROCS: ProcEntry[] = []
const EMPTY_SPIKES: SpikeEvent[] = []
const EMPTY_FRAMETIMES: number[] = []

export interface RenderWidgetProps {
  id: WidgetId
  colSpan: number
  rowSpan: number
  snapshot: Snapshot | null
  range: RangeKey
  onRangeChange: (r: RangeKey) => void
  activePoints: ChartPoint[]
  frametimePoints?: number[]
  cpuStats: MetricStats
  onMediaAction: (action: MediaAction, sourceId?: string) => void
  onAudioChange: (patch: AudioPatch) => void
  onSystemAction: (action: SystemAction, scene?: string) => void
}

export const PanelWidgetRenderer = React.memo(function PanelWidgetRenderer({
  id,
  colSpan,
  rowSpan,
  snapshot,
  range,
  onRangeChange,
  activePoints,
  frametimePoints = EMPTY_FRAMETIMES,
  cpuStats,
  onMediaAction,
  onAudioChange,
  onSystemAction,
}: RenderWidgetProps) {
  switch (id) {
    case "cpu":
      return (
        <CpuWidget
          snapshot={snapshot}
          activePoints={activePoints}
          cpuStats={cpuStats}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
    case "gpu":
      return (
        <GpuWidget
          snapshot={snapshot}
          activePoints={activePoints}
          cpuMax={cpuStats.max}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
    case "system":
      return <SystemWidget snapshot={snapshot} colSpan={colSpan} rowSpan={rowSpan} />
    case "chart":
      return (
        <ChartWidget
          range={range}
          onRangeChange={onRangeChange}
          activePoints={activePoints}
          cpuStats={cpuStats}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
    case "procs":
      return (
        <ProcsWidget
          snapshot={snapshot}
          topProcesses={snapshot?.topProcesses ?? EMPTY_PROCS}
          lastSpike={snapshot?.spikes?.[0] ?? null}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
    case "deck":
      return (
        <StreamDeckCard
          compact
          colSpan={colSpan}
          rowSpan={rowSpan}
          className="h-full"
          onMediaAction={onMediaAction}
          onAudioChange={onAudioChange}
        />
      )
    case "mixer":
      return (
        <MixerWidget
          colSpan={colSpan}
          rowSpan={rowSpan}
          onAudioChange={onAudioChange}
        />
      )
    case "fps":
      return (
        <FpsWidget
          snapshot={snapshot}
          frametimePoints={frametimePoints}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
    case "actions":
      return (
        <ActionsWidget
          snapshot={snapshot}
          colSpan={colSpan}
          rowSpan={rowSpan}
          onSystemAction={onSystemAction}
        />
      )
    case "ai":
      return (
        <AiSessionsWidget
          snapshot={snapshot}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
    case "clock":
      return <ClockWidget snapshot={snapshot} colSpan={colSpan} rowSpan={rowSpan} />
    case "ram":
      return <RamWidget snapshot={snapshot} colSpan={colSpan} rowSpan={rowSpan} />
    case "network":
      return <NetworkWidget snapshot={snapshot} colSpan={colSpan} rowSpan={rowSpan} />
    case "disks":
      return <DisksWidget snapshot={snapshot} colSpan={colSpan} rowSpan={rowSpan} />
    case "fans":
      return <FansWidget snapshot={snapshot} colSpan={colSpan} rowSpan={rowSpan} />
    case "spikes":
      return (
        <SpikesWidget
          spikes={snapshot?.spikes ?? EMPTY_SPIKES}
          colSpan={colSpan}
          rowSpan={rowSpan}
        />
      )
  }
})
