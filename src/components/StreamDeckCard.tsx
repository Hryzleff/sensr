import * as React from "react"
import { cn } from "cn"
import {
  Disc3Icon,
  MicIcon,
  MicOffIcon,
  PauseIcon,
  PlayIcon,
  SkipBackIcon,
  SkipForwardIcon,
  Volume2Icon,
  VolumeXIcon,
} from "lucide-react"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { deckStore } from "@/lib/deckStore"
import { useBoxSize } from "@/lib/useBoxSize"
import type { AudioPatch, MediaAction } from "@/types"

const EMPTY_SOURCES: NonNullable<import("@/types").MediaState["sources"]> = []

interface StreamDeckCardProps {
  compact?: boolean
  colSpan?: number
  rowSpan?: number
  className?: string
  onMediaAction: (action: MediaAction, sourceId?: string) => void
  onAudioChange: (patch: AudioPatch) => void
}

/**
 * Shared 120fps GPU-composited spring fader hook (supports both vertical and horizontal axes)
 */
export function useGpuSpringFader({
  axis,
  value,
  muted,
  onChange,
}: {
  axis: "y" | "x"
  value: number
  muted: boolean
  onChange: (v: number) => void
}) {
  const rootRef = React.useRef<HTMLDivElement>(null)
  const fillRef = React.useRef<HTMLDivElement>(null)
  const lineRef = React.useRef<HTMLDivElement>(null)
  const labelRef = React.useRef<HTMLSpanElement>(null)

  const pressingRef = React.useRef(false)
  const movedRef = React.useRef(false)
  const startCoordRef = React.useRef(0)
  const rectRef = React.useRef<DOMRect | null>(null)

  const initialRatio = muted ? 0 : Math.max(0, Math.min(1, value / 100))
  const currentRatioRef = React.useRef(initialRatio)
  const targetRatioRef = React.useRef(initialRatio)
  const activeVisualRef = React.useRef(!muted)
  const rafRef = React.useRef<number | null>(null)
  const lastFrameRef = React.useRef(0)

  const lastSentRef = React.useRef<number | null>(null)
  const lastSentAtRef = React.useRef(0)
  const pendingValRef = React.useRef<number | null>(null)
  const trailingTimerRef = React.useRef<number | null>(null)

  const [pressing, setPressing] = React.useState(false)

  const paintDom = React.useCallback(
    (ratio: number, isActive: boolean) => {
      const clamped = Math.max(0, Math.min(1, ratio))
      if (fillRef.current) {
        if (axis === "y") {
          const yPct = (1 - clamped) * 100
          fillRef.current.style.transform = `translate3d(0, ${yPct.toFixed(3)}%, 0)`
        } else {
          const xPct = -(1 - clamped) * 100
          fillRef.current.style.transform = `translate3d(${xPct.toFixed(3)}%, 0, 0)`
        }
        fillRef.current.style.opacity = clamped > 0.004 ? "1" : "0"
      }
      if (lineRef.current) {
        const hiFade = Math.max(0, Math.min(1, (0.95 - clamped) / 0.09))
        const loFade = Math.max(0, Math.min(1, (clamped - 0.03) / 0.07))
        lineRef.current.style.opacity = Math.min(hiFade, loFade).toFixed(3)
      }
      const pct = Math.round(clamped * 100)
      if (labelRef.current) {
        const nextText = isActive ? `${pct}%` : "OFF"
        if (labelRef.current.textContent !== nextText) {
          labelRef.current.textContent = nextText
        }
      }
      if (rootRef.current) {
        rootRef.current.setAttribute("aria-valuenow", String(pct))
      }
    },
    [axis]
  )

  const startLoop = React.useCallback(() => {
    if (rafRef.current !== null) return
    lastFrameRef.current = performance.now()

    const step = (now: number) => {
      const dt = Math.min(0.05, Math.max(0.001, (now - lastFrameRef.current) / 1000))
      lastFrameRef.current = now

      const target = targetRatioRef.current
      const cur = currentRatioRef.current
      const diff = target - cur

      if (Math.abs(diff) < 0.0008) {
        currentRatioRef.current = target
        paintDom(target, activeVisualRef.current)
        rafRef.current = null
        return
      }

      const speed = pressingRef.current && movedRef.current ? 42 : 17
      const factor = 1 - Math.exp(-speed * dt)
      const next = cur + diff * factor
      currentRatioRef.current = next
      paintDom(next, activeVisualRef.current)

      rafRef.current = window.requestAnimationFrame(step)
    }

    rafRef.current = window.requestAnimationFrame(step)
  }, [paintDom])

  React.useEffect(() => {
    if (pressingRef.current) return
    activeVisualRef.current = !muted
    targetRatioRef.current = muted ? 0 : Math.max(0, Math.min(1, value / 100))
    startLoop()
  }, [value, muted, startLoop])

  React.useEffect(() => {
    paintDom(currentRatioRef.current, activeVisualRef.current)
    return () => {
      if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current)
      if (trailingTimerRef.current !== null) window.clearTimeout(trailingTimerRef.current)
    }
  }, [paintDom])

  const calcRatio = (clientX: number, clientY: number) => {
    const r = rectRef.current ?? rootRef.current?.getBoundingClientRect()
    if (!r) return targetRatioRef.current
    if (axis === "y") {
      return r.height > 0 ? Math.max(0, Math.min(1, 1 - (clientY - r.top) / r.height)) : 0
    }
    return r.width > 0 ? Math.max(0, Math.min(1, (clientX - r.left) / r.width)) : 0
  }

  const flushNow = (pct: number) => {
    if (trailingTimerRef.current !== null) {
      window.clearTimeout(trailingTimerRef.current)
      trailingTimerRef.current = null
    }
    pendingValRef.current = null
    if (lastSentRef.current === pct) return
    lastSentRef.current = pct
    lastSentAtRef.current = performance.now()
    onChange(pct)
  }

  const emitThrottled = (pct: number) => {
    if (lastSentRef.current === pct) return
    const now = performance.now()
    const elapsed = now - lastSentAtRef.current
    if (elapsed >= 33) {
      flushNow(pct)
      return
    }
    pendingValRef.current = pct
    if (trailingTimerRef.current === null) {
      trailingTimerRef.current = window.setTimeout(() => {
        trailingTimerRef.current = null
        const target = pendingValRef.current
        if (target !== null) flushNow(target)
      }, 33 - elapsed)
    }
  }

  const finishDrag = (clientX: number, clientY: number) => {
    if (!pressingRef.current) return
    const ratio = calcRatio(clientX, clientY)
    const pct = Math.round(ratio * 100)
    pressingRef.current = false
    movedRef.current = false
    rectRef.current = null
    setPressing(false)
    targetRatioRef.current = pct / 100
    startLoop()
    flushNow(pct)
    lastSentRef.current = null
  }

  const handlers = {
    onPointerDown: (e: React.PointerEvent<HTMLDivElement>) => {
      e.currentTarget.setPointerCapture(e.pointerId)
      rectRef.current = rootRef.current?.getBoundingClientRect() ?? null
      pressingRef.current = true
      movedRef.current = false
      startCoordRef.current = axis === "y" ? e.clientY : e.clientX
      activeVisualRef.current = true
      setPressing(true)
      lastSentRef.current = null

      const ratio = calcRatio(e.clientX, e.clientY)
      const pct = Math.round(ratio * 100)
      targetRatioRef.current = ratio
      startLoop()
      flushNow(pct)
    },
    onPointerMove: (e: React.PointerEvent<HTMLDivElement>) => {
      if (!pressingRef.current) return
      const coord = axis === "y" ? e.clientY : e.clientX
      if (!movedRef.current && Math.abs(coord - startCoordRef.current) > 3) {
        movedRef.current = true
      }
      const ratio = calcRatio(e.clientX, e.clientY)
      targetRatioRef.current = ratio
      startLoop()
      emitThrottled(Math.round(ratio * 100))
    },
    onPointerUp: (e: React.PointerEvent<HTMLDivElement>) => finishDrag(e.clientX, e.clientY),
    onPointerCancel: (e: React.PointerEvent<HTMLDivElement>) => finishDrag(e.clientX, e.clientY),
  }

  return {
    rootRef,
    fillRef,
    lineRef,
    labelRef,
    pressing,
    active: !muted || pressing,
    initialRatio,
    handlers,
  }
}

const VerticalVolumeFader = React.memo(function VerticalVolumeFader({
  value,
  muted,
  onChange,
}: {
  value: number
  muted: boolean
  onChange: (v: number) => void
}) {
  const { rootRef, fillRef, lineRef, labelRef, pressing, active, initialRatio, handlers } =
    useGpuSpringFader({ axis: "y", value, muted, onChange })

  return (
    <div
      ref={rootRef}
      role="slider"
      aria-label="Volume"
      aria-orientation="vertical"
      aria-valuenow={muted ? 0 : value}
      aria-valuemin={0}
      aria-valuemax={100}
      tabIndex={0}
      {...handlers}
      className={cn(
        "relative flex h-full min-h-20 w-full cursor-pointer flex-col justify-end overflow-hidden rounded-2xl border bg-muted/45 touch-none select-none transition-[transform,border-color] duration-200 ease-[cubic-bezier(0.22,1,0.36,1)] will-change-transform",
        pressing && "scale-[1.035] border-chart-3/50"
      )}
    >
      <div
        ref={fillRef}
        className="pointer-events-none absolute inset-0 bg-chart-3/30 will-change-transform"
        style={{
          transform: `translate3d(0, ${(1 - initialRatio) * 100}%, 0)`,
          opacity: initialRatio > 0.004 ? 1 : 0,
        }}
      >
        <div
          ref={lineRef}
          className="h-0.5 w-full bg-chart-3"
          style={{
            opacity: Math.min(
              Math.max(0, Math.min(1, (0.95 - initialRatio) / 0.09)),
              Math.max(0, Math.min(1, (initialRatio - 0.03) / 0.07))
            ),
          }}
        />
      </div>

      <div className="pointer-events-none relative z-10 flex h-full flex-col items-center justify-between py-2 text-xs tabular-nums">
        <span
          ref={labelRef}
          className="rounded-md bg-card/85 px-1.5 py-0.5 font-mono text-[11px] font-semibold leading-none text-foreground"
        >
          {active ? `${value}%` : "OFF"}
        </span>
        {active ? (
          <Volume2Icon className="size-4 text-foreground transition-transform duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]" />
        ) : (
          <VolumeXIcon className="size-4 text-thermal-hot transition-transform duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]" />
        )}
      </div>
    </div>
  )
})

export const HorizontalSpringFader = React.memo(function HorizontalSpringFader({
  value,
  muted,
  onChange,
  ariaLabel = "Volume",
  leftContent,
  className,
}: {
  value: number
  muted: boolean
  onChange: (v: number) => void
  ariaLabel?: string
  leftContent?: React.ReactNode
  className?: string
}) {
  const { rootRef, fillRef, lineRef, labelRef, pressing, active, initialRatio, handlers } =
    useGpuSpringFader({ axis: "x", value, muted, onChange })

  return (
    <div
      ref={rootRef}
      role="slider"
      aria-label={ariaLabel}
      aria-orientation="horizontal"
      aria-valuenow={muted ? 0 : value}
      aria-valuemin={0}
      aria-valuemax={100}
      tabIndex={0}
      {...handlers}
      className={cn(
        "relative flex h-8 w-full cursor-pointer items-center overflow-hidden rounded-xl border bg-muted/45 touch-none select-none transition-[transform,border-color] duration-200 ease-[cubic-bezier(0.22,1,0.36,1)] will-change-transform",
        pressing && "scale-[1.02] border-chart-3/50",
        className
      )}
    >
      <div
        ref={fillRef}
        className="pointer-events-none absolute inset-0 flex justify-end bg-chart-3/30 will-change-transform"
        style={{
          transform: `translate3d(${-(1 - initialRatio) * 100}%, 0, 0)`,
          opacity: initialRatio > 0.004 ? 1 : 0,
        }}
      >
        <div
          ref={lineRef}
          className="h-full w-0.5 bg-chart-3"
          style={{
            opacity: Math.min(
              Math.max(0, Math.min(1, (0.95 - initialRatio) / 0.09)),
              Math.max(0, Math.min(1, (initialRatio - 0.03) / 0.07))
            ),
          }}
        />
      </div>
      <div className="pointer-events-none relative z-10 flex w-full min-w-0 items-center justify-between gap-2 px-2.5 text-xs tabular-nums">
        {leftContent !== undefined ? (
          <div className="flex min-w-0 flex-1 items-center gap-1.5">{leftContent}</div>
        ) : active ? (
          <Volume2Icon className="size-3.5 shrink-0 text-foreground" />
        ) : (
          <VolumeXIcon className="size-3.5 shrink-0 text-thermal-hot" />
        )}
        <span
          ref={labelRef}
          className="shrink-0 rounded bg-card/80 px-1 py-0.5 font-mono text-[11px] font-semibold leading-none text-foreground"
        >
          {active ? `${value}%` : "OFF"}
        </span>
      </div>
    </div>
  )
})

const MediaPane = React.memo(function MediaPane({
  onMediaAction,
  large = false,
  className,
}: {
  onMediaAction: (action: MediaAction, sourceId?: string) => void
  large?: boolean
  className?: string
}) {
  const media = React.useSyncExternalStore(deckStore.subscribeMedia, deckStore.getMedia)
  const [thumbBroken, setThumbBroken] = React.useState(false)
  const [thumbLoaded, setThumbLoaded] = React.useState(false)
  const ver = media?.thumbVer ?? 0
  const imgRef = React.useRef<HTMLImageElement>(null)

  React.useEffect(() => {
    setThumbBroken(false)
    const el = imgRef.current
    setThumbLoaded(Boolean(el && el.complete && el.naturalWidth > 0))
  }, [ver])

  const playing = media?.playing ?? false
  const showArt = ver > 0 && !thumbBroken
  const sources = media?.sources ?? EMPTY_SOURCES
  const hasMultipleSources = sources.length > 1
  const activeSourceId =
    media?.sourceId || sources.find((s) => s.playing)?.id || sources[0]?.id

  return (
    <div
      className={cn(
        "relative flex min-w-0 flex-col justify-between gap-2 overflow-hidden",
        large ? "p-4" : "p-3",
        className
      )}
    >
      <div className="pointer-events-none absolute inset-0 bg-muted/35" />
      {showArt && (
        <>
          <img
            ref={imgRef}
            key={ver}
            src={`/api/media/thumb?v=${ver}`}
            alt=""
            onLoad={() => setThumbLoaded(true)}
            onError={() => setThumbBroken(true)}
            className={cn(
              "pointer-events-none absolute inset-0 size-full object-cover transition-opacity duration-300 ease-out",
              thumbLoaded ? "opacity-100" : "opacity-0"
            )}
          />
          <div className="pointer-events-none absolute inset-0 bg-gradient-to-t from-black/90 via-black/55 to-black/35" />
        </>
      )}

      <div className="relative flex min-w-0 items-center justify-between gap-1.5">
        {hasMultipleSources ? (
          <div className="flex min-w-0 items-center gap-1 overflow-x-auto no-scrollbar">
            {sources.map((src) => {
              const selected = src.id === activeSourceId
              return (
                <button
                  key={src.id}
                  type="button"
                  title={src.title ? `${src.name} — ${src.title}` : src.name}
                  onClick={() => onMediaAction("select", src.id)}
                  className={cn(
                    "inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium leading-tight transition-colors duration-150",
                    showArt
                      ? selected
                        ? "border-white/30 bg-white/90 text-black"
                        : "border-white/10 bg-black/50 text-white/80 hover:bg-black/70 hover:text-white"
                      : selected
                        ? "border-foreground/20 bg-primary text-primary-foreground"
                        : "border-border/70 bg-secondary/80 text-muted-foreground hover:bg-secondary hover:text-foreground"
                  )}
                >
                  <span
                    className={cn(
                      "size-1.5 shrink-0 rounded-full",
                      src.playing
                        ? "bg-thermal-cool animate-pulse"
                        : selected
                          ? "bg-current opacity-65"
                          : "bg-muted-foreground/50"
                    )}
                  />
                  <span className="max-w-20 truncate">{src.name}</span>
                </button>
              )
            })}
          </div>
        ) : (
          <Badge
            variant="secondary"
            className={cn(
              "gap-1.5 transition-colors duration-200",
              showArt && "border-white/10 bg-black/55 text-white"
            )}
          >
            <span
              className={cn(
                "size-1.5 rounded-full transition-colors duration-200",
                playing ? "bg-thermal-cool animate-pulse" : "bg-muted-foreground/60"
              )}
            />
            {media?.app || "Media"}
          </Badge>
        )}
      </div>

      <div className="relative flex flex-col gap-2">
        <div className="flex flex-col gap-0.5">
          <p
            className={cn(
              "line-clamp-2 font-semibold leading-snug transition-colors duration-200",
              large ? "text-sm sm:text-base" : "text-xs",
              showArt ? "text-white" : "text-foreground"
            )}
          >
            {media?.hasSession && media.title ? media.title : "Nothing playing"}
          </p>
          <p
            className={cn(
              "truncate transition-colors duration-200",
              large ? "text-xs" : "text-[11px]",
              showArt ? "text-white/75" : "text-muted-foreground"
            )}
          >
            {media?.hasSession && media.artist ? media.artist : "—"}
          </p>
        </div>
        <div className="grid grid-cols-3 gap-1.5">
          <Button
            variant="secondary"
            size={large ? "default" : "sm"}
            className={cn(showArt && "border-white/10 bg-black/55 text-white hover:bg-black/70")}
            onClick={() => onMediaAction("prev")}
            aria-label="Previous"
          >
            <SkipBackIcon />
          </Button>
          <Button
            variant="default"
            size={large ? "default" : "sm"}
            onClick={() => onMediaAction("toggle")}
            aria-label="Play / Pause"
          >
            {playing ? <PauseIcon /> : <PlayIcon />}
          </Button>
          <Button
            variant="secondary"
            size={large ? "default" : "sm"}
            className={cn(showArt && "border-white/10 bg-black/55 text-white hover:bg-black/70")}
            onClick={() => onMediaAction("next")}
            aria-label="Next"
          >
            <SkipForwardIcon />
          </Button>
        </div>
      </div>
    </div>
  )
})

const AudioPane = React.memo(function AudioPane({
  onAudioChange,
}: {
  onAudioChange: (patch: AudioPatch) => void
}) {
  const audio = React.useSyncExternalStore(deckStore.subscribeAudio, deckStore.getAudio)
  const vol = audio?.volume ?? 0
  const muted = audio?.muted ?? false
  const micMuted = audio?.micMuted ?? false

  const handleVolumeChange = React.useCallback(
    (v: number) => onAudioChange({ volume: v }),
    [onAudioChange]
  )

  return (
    <div className="col-span-5 grid grid-cols-12 gap-2 border-l bg-card p-2.5">
      <div className="col-span-5">
        <VerticalVolumeFader value={vol} muted={muted} onChange={handleVolumeChange} />
      </div>
      <div className="col-span-7 flex flex-col gap-2">
        <Button
          variant={muted ? "destructive" : "secondary"}
          className="flex-1 flex-col gap-1 rounded-2xl"
          onClick={() => onAudioChange({ mute: !muted })}
          aria-label="Mute audio"
        >
          {muted ? <VolumeXIcon /> : <Volume2Icon />}
          <span className="flex items-center gap-1 text-[11px]">
            <span
              className={cn(
                "size-1.5 rounded-full transition-colors duration-200",
                muted ? "bg-thermal-hot" : "bg-thermal-cool"
              )}
            />
            Audio
          </span>
        </Button>
        {audio?.hasMic !== false && (
          <Button
            variant={micMuted ? "destructive" : "secondary"}
            className="flex-1 flex-col gap-1 rounded-2xl"
            onClick={() => onAudioChange({ micMute: !micMuted })}
            aria-label="Mute mic"
          >
            {micMuted ? <MicOffIcon /> : <MicIcon />}
            <span className="flex items-center gap-1 text-[11px]">
              <span
                className={cn(
                  "size-1.5 rounded-full transition-colors duration-200",
                  micMuted ? "bg-thermal-hot" : "bg-thermal-cool"
                )}
              />
              Mic
            </span>
          </Button>
        )}
      </div>
    </div>
  )
})

/** Pixel-adaptive horizontal bar mode (any 1-row / low-height deck) */
const DeckBarMode = React.memo(function DeckBarMode({
  w,
  h,
  onMediaAction,
  onAudioChange,
}: {
  w: number
  h: number
  onMediaAction: (action: MediaAction, sourceId?: string) => void
  onAudioChange: (patch: AudioPatch) => void
}) {
  const media = React.useSyncExternalStore(deckStore.subscribeMedia, deckStore.getMedia)
  const audio = React.useSyncExternalStore(deckStore.subscribeAudio, deckStore.getAudio)
  const playing = media?.playing ?? false
  const vol = audio?.volume ?? 0
  const muted = audio?.muted ?? false
  const micMuted = audio?.micMuted ?? false
  const ver = media?.thumbVer ?? 0
  const sources = media?.sources ?? EMPTY_SOURCES

  const handleVolumeChange = React.useCallback(
    (v: number) => onAudioChange({ volume: v }),
    [onAudioChange]
  )

  const cycleSource = React.useCallback(() => {
    if (sources.length <= 1) return
    const curId = media?.sourceId || sources.find((s) => s.playing)?.id || sources[0].id
    const idx = sources.findIndex((s) => s.id === curId)
    const next = sources[(idx + 1) % sources.length]
    if (next) onMediaAction("select", next.id)
  }, [media?.sourceId, onMediaAction, sources])

  const showMeta = w >= 310
  const showSlider = w >= 420 || (w >= 260 && w < 310)
  const showMute = w >= 200
  const showMic = w >= 250 && audio?.hasMic !== false
  const artPx = Math.max(36, Math.min(76, h - 22))
  const tallBar = h >= 96

  return (
    <div className="flex h-full items-center justify-between gap-2.5 px-3 py-2">
      {showMeta && (
        <div className="flex min-w-0 flex-[1.15] items-center gap-2.5">
          {ver > 0 ? (
            <img
              src={`/api/media/thumb?v=${ver}`}
              alt=""
              style={{ width: artPx, height: artPx }}
              className="shrink-0 rounded-xl border border-border/60 object-cover"
            />
          ) : (
            <div
              style={{ width: artPx, height: artPx }}
              className="flex shrink-0 items-center justify-center rounded-xl border bg-muted/40 text-muted-foreground"
            >
              <Disc3Icon className={cn("size-5", playing && "animate-spin text-chart-5")} />
            </div>
          )}
          <div className="flex min-w-0 flex-col gap-0.5">
            {tallBar && media?.app && (
              sources.length > 1 ? (
                <button
                  type="button"
                  onClick={cycleSource}
                  title="Switch media source"
                  className="inline-flex w-fit items-center gap-1 rounded-full border border-border/70 bg-secondary/70 px-1.5 py-0.5 text-[10px] font-medium text-foreground transition-colors hover:bg-secondary"
                >
                  <span
                    className={cn(
                      "size-1.5 rounded-full",
                      playing ? "bg-thermal-cool animate-pulse" : "bg-muted-foreground/60"
                    )}
                  />
                  <span className="truncate">{media.app}</span>
                  <span className="text-muted-foreground">({sources.length})</span>
                </button>
              ) : (
                <span className="flex items-center gap-1 text-[10px] font-medium text-muted-foreground">
                  <span
                    className={cn(
                      "size-1.5 rounded-full",
                      playing ? "bg-thermal-cool animate-pulse" : "bg-muted-foreground/60"
                    )}
                  />
                  {media.app}
                </span>
              )
            )}
            <span
              className={cn(
                "truncate font-semibold leading-tight",
                tallBar ? "text-sm" : "text-xs"
              )}
            >
              {media?.hasSession && media.title ? media.title : "Nothing playing"}
            </span>
            <span className="truncate text-[11px] text-muted-foreground">
              {media?.hasSession && media.artist ? media.artist : media?.app || "Media"}
            </span>
          </div>
        </div>
      )}

      <div className="flex shrink-0 items-center gap-1">
        <Button
          variant="ghost"
          size={tallBar ? "icon" : "icon-sm"}
          onClick={() => onMediaAction("prev")}
          aria-label="Previous"
        >
          <SkipBackIcon />
        </Button>
        <Button
          variant="default"
          size={tallBar ? "icon" : "icon-sm"}
          onClick={() => onMediaAction("toggle")}
          aria-label="Play / Pause"
        >
          {playing ? <PauseIcon /> : <PlayIcon />}
        </Button>
        <Button
          variant="ghost"
          size={tallBar ? "icon" : "icon-sm"}
          onClick={() => onMediaAction("next")}
          aria-label="Next"
        >
          <SkipForwardIcon />
        </Button>
      </div>

      {showSlider && (
        <div className="min-w-24 flex-1 max-w-60">
          <HorizontalSpringFader
            value={vol}
            muted={muted}
            onChange={handleVolumeChange}
            className={tallBar ? "h-10" : "h-8"}
          />
        </div>
      )}

      {showMute && (
        <div className="flex shrink-0 items-center gap-1.5">
          <Button
            variant={muted ? "destructive" : "secondary"}
            size={tallBar ? "icon" : "icon-sm"}
            onClick={() => onAudioChange({ mute: !muted })}
            aria-label="Mute audio"
          >
            {muted ? <VolumeXIcon /> : <Volume2Icon />}
          </Button>
          {showMic && (
            <Button
              variant={micMuted ? "destructive" : "secondary"}
              size={tallBar ? "icon" : "icon-sm"}
              onClick={() => onAudioChange({ micMute: !micMuted })}
              aria-label="Mute mic"
            >
              {micMuted ? <MicOffIcon /> : <MicIcon />}
            </Button>
          )}
        </div>
      )}
    </div>
  )
})

/** Compact square mode (2x2 / 3x2 / 2x3 / 3x3): Full-bleed cover + transport + bottom volume strip */
const DeckSquareMode = React.memo(function DeckSquareMode({
  onMediaAction,
  onAudioChange,
}: {
  onMediaAction: (action: MediaAction, sourceId?: string) => void
  onAudioChange: (patch: AudioPatch) => void
}) {
  const audio = React.useSyncExternalStore(deckStore.subscribeAudio, deckStore.getAudio)
  const vol = audio?.volume ?? 0
  const muted = audio?.muted ?? false
  const micMuted = audio?.micMuted ?? false
  const handleVolumeChange = React.useCallback(
    (v: number) => onAudioChange({ volume: v }),
    [onAudioChange]
  )

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <MediaPane onMediaAction={onMediaAction} className="min-h-0 flex-1" />
      <div className="flex shrink-0 items-center gap-1.5 border-t bg-card p-2">
        <HorizontalSpringFader
          value={vol}
          muted={muted}
          onChange={handleVolumeChange}
          className="h-7 min-w-0 flex-1"
        />
        <Button
          variant={muted ? "destructive" : "secondary"}
          size="icon-sm"
          className="shrink-0"
          onClick={() => onAudioChange({ mute: !muted })}
          aria-label="Mute audio"
        >
          {muted ? <VolumeXIcon /> : <Volume2Icon />}
        </Button>
        {audio?.hasMic !== false && (
          <Button
            variant={micMuted ? "destructive" : "secondary"}
            size="icon-sm"
            className="shrink-0"
            onClick={() => onAudioChange({ micMute: !micMuted })}
            aria-label="Mute mic"
          >
            {micMuted ? <MicOffIcon /> : <MicIcon />}
          </Button>
        )}
      </div>
    </div>
  )
})

export const StreamDeckCard = React.memo(function StreamDeckCard({
  compact = false,
  colSpan = 5,
  rowSpan = 2,
  className,
  onMediaAction,
  onAudioChange,
}: StreamDeckCardProps) {
  const [boxRef, { w, h }] = useBoxSize<HTMLDivElement>()
  // Fall back to grid hint on very first frame before ResizeObserver measures
  const effW = w || colSpan * 90
  const effH = h || rowSpan * 95

  const isBar = compact && (rowSpan === 1 || effH < 145)
  const isSquare = compact && !isBar && effW < 330
  const isLarge = effW >= 440 && effH >= 230

  return (
    <Card ref={boxRef} size="sm" className={cn("overflow-hidden gap-0 p-0", className)}>
      {isBar ? (
        <DeckBarMode w={effW} h={effH} onMediaAction={onMediaAction} onAudioChange={onAudioChange} />
      ) : isSquare ? (
        <DeckSquareMode onMediaAction={onMediaAction} onAudioChange={onAudioChange} />
      ) : (
        <div className={cn("grid h-full grid-cols-12", compact ? "min-h-0" : "min-h-40")}>
          <MediaPane onMediaAction={onMediaAction} large={isLarge} className="col-span-7" />
          <AudioPane onAudioChange={onAudioChange} />
        </div>
      )}
    </Card>
  )
})
