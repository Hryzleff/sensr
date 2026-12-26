import * as React from "react"
import { cn } from "cn"
import {
  ActivityIcon,
  AlertTriangleIcon,
  CheckIcon,
  LayoutDashboardIcon,
  LayoutGridIcon,
  Maximize2Icon,
  Minimize2Icon,
  MonitorIcon,
  MoonIcon,
  PauseIcon,
  PlayIcon,
  PlusIcon,
  QrCodeIcon,
  RefreshCwIcon,
  RotateCcwIcon,
  ShieldIcon,
  SparklesIcon,
  SunIcon,
} from "lucide-react"

import { Button } from "@/components/ui/button"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import type { HealthResponse, ThemeMode, ThermalAlert } from "@/types"

interface DynamicPillProps {
  mode: "panel" | "full"
  connected: boolean
  streamError: string | null
  alerts: ThermalAlert[]
  theme: ThemeMode
  onCycleTheme: () => void
  onToggleMode: () => void
  onOpenQr?: () => void
  onElevate?: () => void
  // Panel mode controls
  editMode?: boolean
  onEnterEdit?: () => void
  onExitEdit?: () => void
  onOpenCatalog?: () => void
  onResetLayout?: () => void
  pages?: Array<{ id: string; name: string }>
  activePageId?: string
  onSelectPage?: (id: string) => void
  onAddPage?: () => void
  canAddPage?: boolean
  // Full mode controls
  paused?: boolean
  onTogglePause?: () => void
  showRefresh?: boolean
  refreshing?: boolean
  onRefresh?: () => void
  health?: HealthResponse | null
}

const TOUCH_AUTO_HIDE_MS = 4500
const MOUSE_LEAVE_HIDE_MS = 120

export function DynamicPill({
  mode,
  connected,
  streamError,
  alerts,
  theme,
  onCycleTheme,
  onToggleMode,
  onOpenQr,
  onElevate,
  editMode = false,
  onEnterEdit,
  onExitEdit,
  onOpenCatalog,
  onResetLayout,
  pages,
  activePageId,
  onSelectPage,
  onAddPage,
  canAddPage = false,
  paused = false,
  onTogglePause,
  showRefresh = false,
  refreshing = false,
  onRefresh,
  health,
}: DynamicPillProps) {
  const [open, setOpen] = React.useState(false)
  const [offlineConfirmed, setOfflineConfirmed] = React.useState(false)
  const [isFs, setIsFs] = React.useState(() => Boolean(document.fullscreenElement))
  const [clock, setClock] = React.useState(() =>
    new Date().toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
  )

  const triggerRef = React.useRef<HTMLDivElement>(null)
  const pillRef = React.useRef<HTMLDivElement>(null)
  const hideTimerRef = React.useRef<number | null>(null)
  const hoverInsideRef = React.useRef(false)
  const triggerDragYRef = React.useRef<number | null>(null)
  const pillDragYRef = React.useRef<number | null>(null)

  // Avoid flashing "Offline" during the first ~2.5s of initial SSE connect
  React.useEffect(() => {
    if (connected || paused) {
      setOfflineConfirmed(false)
      return
    }
    const id = window.setTimeout(() => setOfflineConfirmed(true), 2500)
    return () => window.clearTimeout(id)
  }, [connected, paused])

  React.useEffect(() => {
    const id = window.setInterval(() => {
      setClock(new Date().toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" }))
    }, 5000)
    return () => window.clearInterval(id)
  }, [])

  React.useEffect(() => {
    const onFs = () => setIsFs(Boolean(document.fullscreenElement))
    document.addEventListener("fullscreenchange", onFs)
    return () => document.removeEventListener("fullscreenchange", onFs)
  }, [])

  const isOffline = Boolean(streamError) || offlineConfirmed
  const hasAlert = alerts.length > 0
  const pinned = editMode || hasAlert || isOffline
  const visible = open || pinned

  const clearHideTimer = React.useCallback(() => {
    if (hideTimerRef.current !== null) {
      window.clearTimeout(hideTimerRef.current)
      hideTimerRef.current = null
    }
  }, [])

  const scheduleHide = React.useCallback(
    (delayMs: number) => {
      clearHideTimer()
      hideTimerRef.current = window.setTimeout(() => {
        hideTimerRef.current = null
        if (!hoverInsideRef.current) setOpen(false)
      }, delayMs)
    },
    [clearHideTimer]
  )

  const openWithAutoHide = React.useCallback(
    (autoHide: boolean) => {
      setOpen(true)
      if (autoHide) {
        scheduleHide(TOUCH_AUTO_HIDE_MS)
      } else {
        clearHideTimer()
      }
    },
    [clearHideTimer, scheduleHide]
  )

  const bumpAutoHide = React.useCallback(() => {
    if (!hoverInsideRef.current) {
      scheduleHide(TOUCH_AUTO_HIDE_MS)
    }
  }, [scheduleHide])

  // Close when tapping/clicking anywhere outside the pill or trigger handle
  React.useEffect(() => {
    if (!open || pinned) return
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node | null
      if (!target) return
      if (pillRef.current?.contains(target) || triggerRef.current?.contains(target)) return
      clearHideTimer()
      setOpen(false)
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        clearHideTimer()
        setOpen(false)
      }
    }
    window.addEventListener("pointerdown", onDown, { capture: true })
    window.addEventListener("keydown", onKey)
    return () => {
      window.removeEventListener("pointerdown", onDown, { capture: true })
      window.removeEventListener("keydown", onKey)
    }
  }, [open, pinned, clearHideTimer])

  React.useEffect(() => () => clearHideTimer(), [clearHideTimer])

  const toggleFs = () => {
    bumpAutoHide()
    if (document.fullscreenElement) {
      void document.exitFullscreen()
    } else {
      void document.documentElement.requestFullscreen().catch(() => {})
    }
  }

  const dotClass = cn(
    "size-1.5 shrink-0 rounded-full",
    isOffline || hasAlert
      ? "bg-thermal-hot animate-pulse"
      : paused
        ? "bg-thermal-warm"
        : "bg-thermal-cool"
  )

  return (
    <>
      {/* Invisible top-center touch & hover trigger zone (224x28px, 0 visual clutter) */}
      <div
        ref={triggerRef}
        role="button"
        tabIndex={0}
        aria-label="Open menu"
        aria-expanded={visible}
        data-dynamic-pill-trigger
        onPointerEnter={(e) => {
          if (e.pointerType === "mouse") {
            hoverInsideRef.current = true
            openWithAutoHide(false)
          }
        }}
        onPointerLeave={(e) => {
          if (e.pointerType === "mouse") {
            hoverInsideRef.current = false
            if (!pinned) scheduleHide(MOUSE_LEAVE_HIDE_MS)
          }
        }}
        onPointerDown={(e) => {
          triggerDragYRef.current = e.clientY
        }}
        onPointerMove={(e) => {
          if (triggerDragYRef.current !== null && e.clientY - triggerDragYRef.current > 10) {
            triggerDragYRef.current = null
            openWithAutoHide(e.pointerType !== "mouse")
          }
        }}
        onPointerUp={() => {
          triggerDragYRef.current = null
        }}
        onClick={(e) => {
          e.stopPropagation()
          openWithAutoHide(!hoverInsideRef.current)
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault()
            openWithAutoHide(true)
          }
        }}
        className="fixed top-0 left-1/2 z-40 h-7 w-56 -translate-x-1/2 cursor-pointer touch-none select-none"
      />

      {/* Floating Dynamic Pill (pt-2.5 top bridge eliminates hover gap at y=0..10px) */}
      <div
        ref={pillRef}
        data-dynamic-pill
        data-open={visible ? "true" : "false"}
        onPointerEnter={(e) => {
          if (e.pointerType === "mouse") {
            hoverInsideRef.current = true
            clearHideTimer()
          }
        }}
        onPointerLeave={(e) => {
          if (e.pointerType === "mouse") {
            hoverInsideRef.current = false
            if (!pinned) scheduleHide(MOUSE_LEAVE_HIDE_MS)
          }
        }}
        onPointerDown={(e) => {
          pillDragYRef.current = e.clientY
        }}
        onPointerMove={(e) => {
          if (!pinned && pillDragYRef.current !== null && e.clientY - pillDragYRef.current < -14) {
            pillDragYRef.current = null
            clearHideTimer()
            setOpen(false)
          }
        }}
        onPointerUp={() => {
          pillDragYRef.current = null
        }}
        className={cn(
          "fixed top-0 left-1/2 z-50 max-w-[calc(100vw-1rem)] -translate-x-1/2 safe-area-top select-none",
          "transition-[transform,translate,scale,opacity] duration-[320ms] ease-[cubic-bezier(0.16,1,0.3,1)] will-change-[translate,transform,opacity]",
          visible
            ? "pointer-events-auto translate-y-0 scale-100 opacity-100"
            : "pointer-events-none -translate-y-[120%] scale-95 opacity-0"
        )}
      >
        <div
          className={cn(
            "flex max-w-full items-center gap-1.5 overflow-x-auto rounded-full border bg-card/95 px-2.5 py-1.5 text-xs shadow-xl backdrop-blur-md no-scrollbar",
            hasAlert || isOffline
              ? "border-thermal-hot/60"
              : editMode
                ? "border-chart-3/60"
                : "border-border/80"
          )}
        >
        {mode === "panel" && editMode ? (
          <>
            <span className="hidden shrink-0 items-center gap-1.5 px-1.5 font-medium text-chart-3 sm:flex">
              <span className="size-1.5 rounded-full bg-chart-3" />
              Editing
            </span>
            {pages && pages.length > 0 && (
              <>
                <span className="hidden h-4 w-px shrink-0 bg-border sm:block" />
                <div className="flex shrink-0 items-center gap-0.5 rounded-full bg-muted/60 p-0.5">
                  {pages.map((p) => {
                    const active = p.id === activePageId
                    return (
                      <button
                        key={p.id}
                        type="button"
                        onClick={() => onSelectPage?.(p.id)}
                        className={cn(
                          "max-w-20 truncate rounded-full px-2 py-0.5 text-[11px] transition-colors",
                          active
                            ? "bg-background font-semibold text-foreground shadow-xs"
                            : "text-muted-foreground hover:text-foreground"
                        )}
                      >
                        {p.name}
                      </button>
                    )
                  })}
                  {canAddPage && onAddPage && (
                    <button
                      type="button"
                      onClick={onAddPage}
                      className="inline-flex shrink-0 items-center gap-0.5 rounded-full px-2 py-0.5 text-[11px] font-medium text-chart-3 transition-colors hover:bg-background/70"
                    >
                      <PlusIcon className="size-3" />
                      Page
                    </button>
                  )}
                </div>
              </>
            )}
            <span className="h-4 w-px shrink-0 bg-border" />
            <Button
              variant="secondary"
              size="sm"
              className="rounded-full"
              onClick={onOpenCatalog}
            >
              <PlusIcon data-icon="inline-start" />
              Widget
            </Button>
            <Button
              variant="outline"
              size="sm"
              className="rounded-full"
              onClick={onResetLayout}
            >
              <RotateCcwIcon data-icon="inline-start" />
              Reset
            </Button>
            <Button
              variant="default"
              size="sm"
              className="rounded-full"
              onClick={() => {
                setOpen(false)
                onExitEdit?.()
              }}
            >
              <CheckIcon data-icon="inline-start" />
              Done
            </Button>
          </>
        ) : (
          <>
            {/* Status / Clock / Alert */}
            <div className="flex items-center gap-1.5 px-1.5 font-mono tabular-nums">
              {hasAlert ? (
                <span className="flex items-center gap-1 font-sans font-semibold text-thermal-hot">
                  <AlertTriangleIcon className="size-3.5" />
                  {alerts[0].title}
                </span>
              ) : isOffline ? (
                <span className="flex items-center gap-1.5 font-sans font-medium text-thermal-hot">
                  <span className={dotClass} />
                  Offline
                </span>
              ) : mode === "panel" ? (
                <>
                  <span className={dotClass} />
                  <span className="font-semibold text-foreground">{clock}</span>
                </>
              ) : (
                <>
                  <span className={dotClass} />
                  <span className="font-sans text-muted-foreground">
                    {paused ? "Paused" : "Live"}
                  </span>
                </>
              )}

              {mode === "full" && health && !hasAlert && !isOffline && (
                <Tooltip>
                  <TooltipTrigger
                    render={
                      <span className="ml-0.5 hidden cursor-default items-center gap-1 rounded-full border border-border/70 px-1.5 py-0.5 text-[11px] text-muted-foreground sm:inline-flex" />
                    }
                  >
                    <ActivityIcon className="size-3" />
                    {health.heapMb} MB
                  </TooltipTrigger>
                  <TooltipContent>
                    Private {health.heapMb} MB · WS {health.rssMb} MB · Up {health.uptimeSec}s
                  </TooltipContent>
                </Tooltip>
              )}
            </div>

            <span className="h-4 w-px bg-border" />

            {/* Mode-specific primary actions */}
            {mode === "panel" ? (
              <>
                {pages && pages.length > 1 && (
                  <>
                    <div className="flex shrink-0 items-center gap-0.5 rounded-full bg-muted/60 p-0.5">
                      {pages.map((p) => {
                        const active = p.id === activePageId
                        return (
                          <button
                            key={p.id}
                            type="button"
                            onClick={() => {
                              bumpAutoHide()
                              onSelectPage?.(p.id)
                            }}
                            className={cn(
                              "max-w-18 truncate rounded-full px-2 py-0.5 text-[11px] transition-colors",
                              active
                                ? "bg-background font-semibold text-foreground shadow-xs"
                                : "text-muted-foreground hover:text-foreground"
                            )}
                          >
                            {p.name}
                          </button>
                        )
                      })}
                    </div>
                    <span className="h-4 w-px shrink-0 bg-border" />
                  </>
                )}
                <Button
                  variant="ghost"
                  size="sm"
                  className="rounded-full"
                  onClick={() => {
                    clearHideTimer()
                    setOpen(false)
                    onEnterEdit?.()
                  }}
                >
                  <LayoutGridIcon data-icon="inline-start" />
                  Edit
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  className="rounded-full"
                  onClick={() => {
                    clearHideTimer()
                    setOpen(false)
                    onToggleMode()
                  }}
                >
                  <LayoutDashboardIcon data-icon="inline-start" />
                  Full
                </Button>
              </>
            ) : (
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  className="rounded-full"
                  onClick={() => {
                    clearHideTimer()
                    setOpen(false)
                    onToggleMode()
                  }}
                >
                  <MonitorIcon data-icon="inline-start" />
                  Panel
                </Button>
                {showRefresh && (
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    className="rounded-full"
                    disabled={refreshing}
                    onClick={() => {
                      bumpAutoHide()
                      onRefresh?.()
                    }}
                    aria-label="Refresh"
                  >
                    <RefreshCwIcon className={cn(refreshing && "animate-spin")} />
                  </Button>
                )}
                <Button
                  variant="ghost"
                  size="sm"
                  className="rounded-full"
                  onClick={() => {
                    bumpAutoHide()
                    onTogglePause?.()
                  }}
                >
                  {paused ? (
                    <>
                      <PlayIcon data-icon="inline-start" />
                      Resume
                    </>
                  ) : (
                    <>
                      <PauseIcon data-icon="inline-start" />
                      Pause
                    </>
                  )}
                </Button>
              </>
            )}

            {/* Elevate button when running without admin rights */}
            {health && !health.elevated && onElevate && (
              <Button
                variant="secondary"
                size="sm"
                className="rounded-full"
                onClick={() => {
                  clearHideTimer()
                  setOpen(false)
                  onElevate()
                }}
              >
                <ShieldIcon data-icon="inline-start" />
                Admin
              </Button>
            )}

            {/* LAN QR + Theme + Fullscreen */}
            {onOpenQr && (
              <Button
                variant="ghost"
                size="icon-sm"
                className="rounded-full"
                onClick={() => {
                  clearHideTimer()
                  setOpen(false)
                  onOpenQr()
                }}
                aria-label="LAN QR code"
              >
                <QrCodeIcon />
              </Button>
            )}
            <Button
              variant="ghost"
              size="icon-sm"
              className="rounded-full"
              onClick={() => {
                bumpAutoHide()
                onCycleTheme()
              }}
              aria-label="Theme"
            >
              {theme === "oled" ? (
                <SparklesIcon />
              ) : theme === "dark" ? (
                <MoonIcon />
              ) : (
                <SunIcon />
              )}
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              className="rounded-full"
              onClick={toggleFs}
              aria-label="Fullscreen"
            >
              {isFs ? <Minimize2Icon /> : <Maximize2Icon />}
            </Button>
          </>
        )}
        </div>
      </div>
    </>
  )
}
