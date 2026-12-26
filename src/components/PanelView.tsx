import * as React from "react"
import { cn } from "cn"
import {
  PlusIcon,
  RotateCcwIcon,
  SparklesIcon,
  Trash2Icon,
  XIcon,
} from "lucide-react"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { DynamicPill } from "@/components/DynamicPill"
import { PanelWidgetRenderer } from "@/components/PanelWidgets"
import {
  findSpaceForWidget,
  GRID_COLS,
  GRID_ROWS,
  MAX_PAGES,
  PANEL_TEMPLATES,
  panelLayoutStore,
  tryMoveWidget,
  tryResizeWidget,
  WIDGET_CATALOG,
  WIDGET_ORDER,
  type PanelWidgetItem,
  type WidgetId,
} from "@/lib/panelLayout"
import type {
  AudioPatch,
  ChartPoint,
  HealthResponse,
  MediaAction,
  MetricStats,
  RangeKey,
  Snapshot,
  SystemAction,
  ThemeMode,
} from "@/types"

interface PanelViewProps {
  snapshot: Snapshot | null
  connected: boolean
  streamError: string | null
  range: RangeKey
  onRangeChange: (r: RangeKey) => void
  activePoints: ChartPoint[]
  frametimePoints: number[]
  cpuStats: MetricStats
  theme: ThemeMode
  onCycleTheme: () => void
  onSwitchToFull: () => void
  onOpenQr: () => void
  onElevate: () => void
  health: HealthResponse | null
  onMediaAction: (action: MediaAction, sourceId?: string) => void
  onAudioChange: (patch: AudioPatch) => void
  onSystemAction: (action: SystemAction, scene?: string) => void
}

const GRID_GAP_PX = 10
const GUIDE_CELLS = Array.from({ length: GRID_COLS * GRID_ROWS }, (_, i) => i)

interface MovePreview {
  col: number
  row: number
  colSpan: number
  rowSpan: number
  valid: boolean
  swappedWith?: WidgetId
}

const MOBILE_MQ = "(max-width: 639px)"

function subscribeMobilePortrait(callback: () => void): () => void {
  if (typeof window === "undefined") return () => {}
  const mq = window.matchMedia(MOBILE_MQ)
  mq.addEventListener("change", callback)
  return () => mq.removeEventListener("change", callback)
}

function getMobilePortraitSnapshot(): boolean {
  return typeof window !== "undefined" ? window.matchMedia(MOBILE_MQ).matches : false
}

function useIsMobilePortrait(): boolean {
  return React.useSyncExternalStore(
    subscribeMobilePortrait,
    getMobilePortraitSnapshot,
    () => false
  )
}

function getMobileCardHeight(id: WidgetId): number {
  switch (id) {
    case "chart":
      return 220
    case "mixer":
      return 210
    case "actions":
      return 190
    case "procs":
      return 185
    case "ai":
      return 176
    case "deck":
      return 175
    case "disks":
    case "spikes":
      return 170
    case "fans":
      return 168
    case "system":
      return 165
    case "fps":
      return 156
    default:
      return 148
  }
}

function parseMatchAppsInput(raw: string): string[] {
  return raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean)
}

function PageSettingsBar({
  pageId,
  pageName,
  matchApps,
  autoSwitch,
  canDelete,
  draftRef,
}: {
  pageId: string
  pageName: string
  matchApps?: string[]
  autoSwitch: boolean
  canDelete: boolean
  draftRef: React.MutableRefObject<{ pageId: string; name: string; apps: string } | null>
}) {
  const [nameDraft, setNameDraft] = React.useState(pageName)
  const [appsDraft, setAppsDraft] = React.useState((matchApps ?? []).join(", "))

  React.useEffect(() => {
    draftRef.current = { pageId, name: nameDraft, apps: appsDraft }
  }, [draftRef, pageId, nameDraft, appsDraft])

  return (
    <div className="flex flex-col gap-2.5 rounded-xl border bg-muted/25 p-3">
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex min-w-36 flex-1 items-center gap-2">
          <span className="shrink-0 text-xs font-medium text-muted-foreground">Page</span>
          <Input
            value={nameDraft}
            onChange={(e) => setNameDraft(e.target.value)}
            onBlur={() => {
              const trimmed = nameDraft.trim()
              if (trimmed) panelLayoutStore.renamePage(pageId, trimmed)
              else setNameDraft(pageName)
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                const trimmed = nameDraft.trim()
                if (trimmed) panelLayoutStore.renamePage(pageId, trimmed)
                ;(e.currentTarget as HTMLInputElement).blur()
              }
            }}
            placeholder="Page name"
            className="h-7 text-xs"
          />
        </div>
        <Button
          type="button"
          variant={autoSwitch ? "secondary" : "outline"}
          size="sm"
          className={cn(
            "gap-1.5 text-xs",
            autoSwitch && "border-chart-3/50 text-foreground"
          )}
          onClick={() => panelLayoutStore.setAutoSwitch(!autoSwitch)}
        >
          <span
            className={cn(
              "size-1.5 rounded-full",
              autoSwitch ? "bg-thermal-cool" : "bg-muted-foreground/50"
            )}
          />
          Auto-switch: {autoSwitch ? "On" : "Off"}
        </Button>
        {canDelete && (
          <Button
            type="button"
            variant="destructive"
            size="sm"
            onClick={() => {
              draftRef.current = null
              panelLayoutStore.deletePage(pageId)
            }}
          >
            <Trash2Icon data-icon="inline-start" />
            Delete
          </Button>
        )}
      </div>
      <div className="flex items-center gap-2">
        <span className="shrink-0 text-xs text-muted-foreground">Match apps</span>
        <Input
          value={appsDraft}
          onChange={(e) => setAppsDraft(e.target.value)}
          onBlur={() =>
            panelLayoutStore.setPageMatchApps(pageId, parseMatchAppsInput(appsDraft))
          }
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              panelLayoutStore.setPageMatchApps(pageId, parseMatchAppsInput(appsDraft))
              ;(e.currentTarget as HTMLInputElement).blur()
            }
          }}
          placeholder="Cyberpunk2077, cs2"
          className="h-7 font-mono text-xs"
        />
      </div>
    </div>
  )
}

export function PanelView({
  snapshot,
  connected,
  streamError,
  range,
  onRangeChange,
  activePoints,
  frametimePoints,
  cpuStats,
  theme,
  onCycleTheme,
  onSwitchToFull,
  onOpenQr,
  onElevate,
  health,
  onMediaAction,
  onAudioChange,
  onSystemAction,
}: PanelViewProps) {
  const config = React.useSyncExternalStore(
    panelLayoutStore.subscribe,
    panelLayoutStore.getConfig
  )
  const isMobilePortrait = useIsMobilePortrait()

  const pages = config.pages
  const activePageIdx = Math.max(
    0,
    pages.findIndex((p) => p.id === config.activePageId)
  )
  const activePage = pages[activePageIdx] ?? pages[0]
  const layout = activePage.items

  const [editMode, setEditMode] = React.useState(false)
  const [catalogOpen, setCatalogOpen] = React.useState(false)
  const pageDraftRef = React.useRef<{ pageId: string; name: string; apps: string } | null>(null)

  const [activeDragId, setActiveDragId] = React.useState<WidgetId | null>(null)
  const [activeResizeId, setActiveResizeId] = React.useState<WidgetId | null>(null)
  const [movePreview, setMovePreview] = React.useState<MovePreview | null>(null)

  const gridRef = React.useRef<HTMLDivElement>(null)
  const cardRefs = React.useRef<Partial<Record<WidgetId, HTMLDivElement | null>>>({})
  const longPressTimerRef = React.useRef<number | null>(null)
  const longPressOriginRef = React.useRef<{ x: number; y: number } | null>(null)
  const swipeRef = React.useRef<{
    pointerId: number
    startX: number
    startY: number
  } | null>(null)
  const prevFgAppRef = React.useRef<string | null | undefined>(undefined)

  const moveStateRef = React.useRef<{
    id: WidgetId
    orig: PanelWidgetItem
    baseLayout: PanelWidgetItem[]
    startX: number
    startY: number
    stepX: number
    stepY: number
    lastCol: number
    lastRow: number
    pendingLayout: PanelWidgetItem[] | null
  } | null>(null)

  const resizeStateRef = React.useRef<{
    id: WidgetId
    orig: PanelWidgetItem
    baseLayout: PanelWidgetItem[]
    startX: number
    startY: number
    stepX: number
    stepY: number
    lastDesiredCols: number
    lastDesiredRows: number
    lastValidLayout: PanelWidgetItem[]
  } | null>(null)

  const handleCatalogOpenChange = React.useCallback((nextOpen: boolean) => {
    if (!nextOpen && pageDraftRef.current) {
      const { pageId, name, apps } = pageDraftRef.current
      const trimmed = name.trim()
      if (trimmed) panelLayoutStore.renamePage(pageId, trimmed)
      panelLayoutStore.setPageMatchApps(pageId, parseMatchAppsInput(apps))
      pageDraftRef.current = null
    }
    setCatalogOpen(nextOpen)
  }, [])

  // Auto-switch ONLY on snapshot.foregroundApp transitions
  const fgApp = snapshot?.foregroundApp ?? null
  React.useEffect(() => {
    const prevFg = prevFgAppRef.current
    prevFgAppRef.current = fgApp
    if (prevFg === undefined || prevFg === fgApp) return
    if (!config.autoSwitch || editMode) return

    const cfg = panelLayoutStore.getConfig()
    if (cfg.pages.length <= 1) return

    const findMatchingPage = (appName: string | null) => {
      if (!appName) return undefined
      const lower = appName.toLowerCase()
      return cfg.pages.find((p) =>
        (p.matchApps ?? []).some((pat) => {
          const trimmed = pat.trim().toLowerCase()
          return trimmed.length > 0 && lower.includes(trimmed)
        })
      )
    }

    const nextMatch = findMatchingPage(fgApp)
    const prevMatch = findMatchingPage(prevFg)
    if (nextMatch) {
      if (cfg.activePageId !== nextMatch.id) {
        panelLayoutStore.setActivePage(nextMatch.id)
      }
    } else if (prevMatch) {
      const homePage =
        cfg.pages.find((p) => !p.matchApps || p.matchApps.length === 0) ?? cfg.pages[0]
      if (homePage && cfg.activePageId !== homePage.id) {
        panelLayoutStore.setActivePage(homePage.id)
      }
    }
  }, [fgApp, config.autoSwitch, editMode])

  const stepPage = React.useCallback((delta: -1 | 1) => {
    const cfg = panelLayoutStore.getConfig()
    if (cfg.pages.length <= 1) return
    const idx = Math.max(
      0,
      cfg.pages.findIndex((p) => p.id === cfg.activePageId)
    )
    const nextIdx = Math.max(0, Math.min(cfg.pages.length - 1, idx + delta))
    if (nextIdx !== idx) {
      panelLayoutStore.setActivePage(cfg.pages[nextIdx].id)
    }
  }, [])

  // Keyboard navigation: Escape exits edit mode; ArrowLeft/ArrowRight switch pages
  React.useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (editMode) {
        if (e.key === "Escape" && !catalogOpen) setEditMode(false)
        return
      }
      if (catalogOpen || pages.length <= 1) return
      const el = document.activeElement as HTMLElement | null
      if (el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.isContentEditable)) {
        return
      }
      if (e.key === "ArrowLeft") {
        e.preventDefault()
        stepPage(-1)
      } else if (e.key === "ArrowRight") {
        e.preventDefault()
        stepPage(1)
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [editMode, catalogOpen, pages.length, stepPage])

  React.useEffect(() => {
    return () => {
      if (longPressTimerRef.current !== null) {
        window.clearTimeout(longPressTimerRef.current)
      }
    }
  }, [])

  const commitLayout = React.useCallback((next: PanelWidgetItem[]) => {
    panelLayoutStore.commit(next)
  }, [])

  const cancelLongPress = React.useCallback(() => {
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current)
      longPressTimerRef.current = null
    }
    longPressOriginRef.current = null
  }, [])

  const handleCardLongPressDown = (e: React.PointerEvent) => {
    if (editMode || e.button !== 0) return
    const target = e.target as HTMLElement | null
    if (target?.closest('button, [role="slider"], [role="button"], input, a')) return

    cancelLongPress()
    longPressOriginRef.current = { x: e.clientX, y: e.clientY }
    longPressTimerRef.current = window.setTimeout(() => {
      longPressTimerRef.current = null
      longPressOriginRef.current = null
      setEditMode(true)
      if (typeof navigator !== "undefined" && "vibrate" in navigator) {
        try {
          navigator.vibrate(15)
        } catch {
          // ignore
        }
      }
    }, 450)
  }

  const handleCardLongPressMove = (e: React.PointerEvent) => {
    const origin = longPressOriginRef.current
    if (!origin) return
    if (Math.hypot(e.clientX - origin.x, e.clientY - origin.y) > 8) {
      cancelLongPress()
    }
  }

  // --- Horizontal Page Swipe ---
  const handleSwipePointerDown = (e: React.PointerEvent) => {
    if (editMode || catalogOpen || pages.length <= 1) return
    if (e.pointerType === "mouse" && e.button !== 0) return
    const target = e.target as HTMLElement | null
    if (
      target?.closest(
        'button, [role="slider"], [role="button"], input, textarea, select, a, [data-dynamic-pill], [data-dynamic-pill-trigger]'
      )
    ) {
      return
    }
    swipeRef.current = { pointerId: e.pointerId, startX: e.clientX, startY: e.clientY }
  }

  const handleSwipePointerUp = (e: React.PointerEvent) => {
    const st = swipeRef.current
    if (!st || st.pointerId !== e.pointerId) return
    swipeRef.current = null
    const dx = e.clientX - st.startX
    const dy = e.clientY - st.startY
    if (Math.abs(dx) > 56 && Math.abs(dx) > 1.5 * Math.abs(dy)) {
      cancelLongPress()
      stepPage(dx < 0 ? 1 : -1)
    }
  }

  const handleSwipePointerCancel = () => {
    swipeRef.current = null
  }

  const getGridStep = () => {
    const rect = gridRef.current?.getBoundingClientRect()
    if (!rect) return { stepX: 80, stepY: 80 }
    const cellW = (rect.width - GRID_GAP_PX * (GRID_COLS - 1)) / GRID_COLS
    const cellH = (rect.height - GRID_GAP_PX * (GRID_ROWS - 1)) / GRID_ROWS
    return { stepX: cellW + GRID_GAP_PX, stepY: cellH + GRID_GAP_PX }
  }

  // --- Drag to Move / Swap ---
  const startMove = (e: React.PointerEvent, item: PanelWidgetItem) => {
    if (!editMode || e.button !== 0) return
    e.stopPropagation()
    e.currentTarget.setPointerCapture(e.pointerId)
    const { stepX, stepY } = getGridStep()
    moveStateRef.current = {
      id: item.id,
      orig: item,
      baseLayout: layout,
      startX: e.clientX,
      startY: e.clientY,
      stepX,
      stepY,
      lastCol: item.col,
      lastRow: item.row,
      pendingLayout: null,
    }
    setActiveDragId(item.id)
    setMovePreview({
      col: item.col,
      row: item.row,
      colSpan: item.colSpan,
      rowSpan: item.rowSpan,
      valid: true,
    })
  }

  const handleMovePointerMove = (e: React.PointerEvent) => {
    const st = moveStateRef.current
    if (!st) return
    const dx = e.clientX - st.startX
    const dy = e.clientY - st.startY
    const el = cardRefs.current[st.id]
    if (el) {
      el.style.transform = `translate3d(${dx.toFixed(1)}px, ${dy.toFixed(1)}px, 0) scale(1.025)`
    }

    const rawCol = st.orig.col + Math.round(dx / st.stepX)
    const rawRow = st.orig.row + Math.round(dy / st.stepY)
    const clampedCol = Math.max(1, Math.min(GRID_COLS - st.orig.colSpan + 1, rawCol))
    const clampedRow = Math.max(1, Math.min(GRID_ROWS - st.orig.rowSpan + 1, rawRow))

    if (clampedCol === st.lastCol && clampedRow === st.lastRow) return
    st.lastCol = clampedCol
    st.lastRow = clampedRow

    const res = tryMoveWidget(st.baseLayout, st.id, clampedCol, clampedRow)
    if (res) {
      st.pendingLayout = res.layout
      const nextSelf = res.layout.find((x) => x.id === st.id)!
      setMovePreview({
        col: nextSelf.col,
        row: nextSelf.row,
        colSpan: nextSelf.colSpan,
        rowSpan: nextSelf.rowSpan,
        valid: true,
        swappedWith: res.swappedWith,
      })
    } else {
      st.pendingLayout = null
      setMovePreview({
        col: clampedCol,
        row: clampedRow,
        colSpan: st.orig.colSpan,
        rowSpan: st.orig.rowSpan,
        valid: false,
      })
    }
  }

  const finishMove = () => {
    const st = moveStateRef.current
    if (!st) return
    const el = cardRefs.current[st.id]
    if (el) el.style.transform = ""
    if (st.pendingLayout) {
      commitLayout(st.pendingLayout)
    }
    moveStateRef.current = null
    setActiveDragId(null)
    setMovePreview(null)
  }

  // --- Corner Handle Elastic Resize ---
  const startResize = (e: React.PointerEvent, item: PanelWidgetItem) => {
    if (!editMode || e.button !== 0) return
    e.stopPropagation()
    e.currentTarget.setPointerCapture(e.pointerId)
    const { stepX, stepY } = getGridStep()
    resizeStateRef.current = {
      id: item.id,
      orig: item,
      baseLayout: layout,
      startX: e.clientX,
      startY: e.clientY,
      stepX,
      stepY,
      lastDesiredCols: item.colSpan,
      lastDesiredRows: item.rowSpan,
      lastValidLayout: layout,
    }
    setActiveResizeId(item.id)
  }

  const handleResizePointerMove = (e: React.PointerEvent) => {
    const st = resizeStateRef.current
    if (!st) return
    const dx = e.clientX - st.startX
    const dy = e.clientY - st.startY
    const desiredCols = st.orig.colSpan + Math.round(dx / st.stepX)
    const desiredRows = st.orig.rowSpan + Math.round(dy / st.stepY)

    if (desiredCols === st.lastDesiredCols && desiredRows === st.lastDesiredRows) return
    st.lastDesiredCols = desiredCols
    st.lastDesiredRows = desiredRows

    const next = tryResizeWidget(st.baseLayout, st.id, desiredCols, desiredRows)
    if (next) {
      st.lastValidLayout = next
      panelLayoutStore.setPreview(next)
    }
  }

  const finishResize = () => {
    const st = resizeStateRef.current
    if (!st) return
    panelLayoutStore.commit(st.lastValidLayout)
    resizeStateRef.current = null
    setActiveResizeId(null)
  }

  const removeWidget = (id: WidgetId) => {
    commitLayout(layout.filter((it) => it.id !== id))
  }

  const addWidget = (id: WidgetId) => {
    const slot = findSpaceForWidget(layout, id)
    if (!slot) return
    commitLayout([...layout, slot])
  }

  const resetLayout = () => {
    panelLayoutStore.resetActivePage()
  }

  const handleSelectPage = React.useCallback((id: string) => {
    panelLayoutStore.setActivePage(id)
  }, [])

  const handleAddPage = React.useCallback(() => {
    panelLayoutStore.addPage()
  }, [])

  const alerts = snapshot?.alerts ?? []
  const activeIds = React.useMemo(() => new Set(layout.map((x) => x.id)), [layout])
  const sortedMobileItems = React.useMemo(
    () => [...layout].sort((a, b) => a.row - b.row || a.col - b.col),
    [layout]
  )
  const pillPages = React.useMemo(
    () => pages.map((p) => ({ id: p.id, name: p.name })),
    [pages]
  )

  const renderEmptyState = () => (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 rounded-xl border border-dashed p-6 text-center">
      <p className="text-sm font-medium text-muted-foreground">Empty page — {activePage.name}</p>
      <div className="flex flex-wrap items-center justify-center gap-1.5">
        {PANEL_TEMPLATES.map((tpl) => (
          <Button
            key={tpl.id}
            variant="secondary"
            size="xs"
            onClick={() => panelLayoutStore.applyTemplate(tpl.id)}
          >
            <SparklesIcon data-icon="inline-start" />
            {tpl.name}
          </Button>
        ))}
      </div>
      <div className="flex items-center gap-2">
        <Button size="sm" onClick={() => setCatalogOpen(true)}>
          <PlusIcon data-icon="inline-start" />
          Add widget
        </Button>
        <Button variant="outline" size="sm" onClick={resetLayout}>
          <RotateCcwIcon data-icon="inline-start" />
          Reset
        </Button>
      </div>
    </div>
  )

  return (
    <div
      onPointerDown={handleSwipePointerDown}
      onPointerUp={handleSwipePointerUp}
      onPointerCancel={handleSwipePointerCancel}
      className={cn(
        "relative flex h-dvh w-screen flex-col overflow-hidden bg-background text-foreground select-none",
        !isMobilePortrait && "safe-area-panel touch-pan-y"
      )}
    >
      <DynamicPill
        mode="panel"
        connected={connected}
        streamError={streamError}
        alerts={alerts}
        theme={theme}
        onCycleTheme={onCycleTheme}
        onToggleMode={onSwitchToFull}
        onOpenQr={onOpenQr}
        onElevate={onElevate}
        health={health}
        editMode={editMode}
        onEnterEdit={() => setEditMode(true)}
        onExitEdit={() => setEditMode(false)}
        onOpenCatalog={() => setCatalogOpen(true)}
        onResetLayout={resetLayout}
        pages={pillPages}
        activePageId={activePage.id}
        onSelectPage={handleSelectPage}
        onAddPage={handleAddPage}
        canAddPage={pages.length < MAX_PAGES}
      />

      {isMobilePortrait ? (
        /* iOS / Mobile Portrait Scrollable Card Stack */
        <div
          onContextMenu={(e) => e.preventDefault()}
          className={cn(
            "flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto overscroll-y-contain touch-pan-y safe-area-panel",
            pages.length > 1 && "pb-9"
          )}
        >
          {sortedMobileItems.length === 0 ? (
            renderEmptyState()
          ) : (
            sortedMobileItems.map((item, idx) => (
              <div
                key={item.id}
                data-widget-id={item.id}
                style={{
                  height: getMobileCardHeight(item.id),
                  animationDelay: editMode ? `${(idx % 5) * 45}ms` : undefined,
                }}
                onPointerDown={handleCardLongPressDown}
                onPointerMove={handleCardLongPressMove}
                onPointerUp={cancelLongPress}
                onPointerCancel={cancelLongPress}
                className={cn(
                  "relative shrink-0 min-w-0",
                  editMode && "animate-ios-wiggle"
                )}
              >
                <div
                  className={cn(
                    "h-full w-full rounded-xl transition-shadow duration-200",
                    editMode && "ring-1 ring-border/80"
                  )}
                >
                  <PanelWidgetRenderer
                    id={item.id}
                    colSpan={4}
                    rowSpan={2}
                    snapshot={snapshot}
                    range={range}
                    onRangeChange={onRangeChange}
                    activePoints={activePoints}
                    frametimePoints={frametimePoints}
                    cpuStats={cpuStats}
                    onMediaAction={onMediaAction}
                    onAudioChange={onAudioChange}
                    onSystemAction={onSystemAction}
                  />
                </div>
                {editMode && (
                  <button
                    type="button"
                    aria-label={`Remove ${WIDGET_CATALOG[item.id].title}`}
                    onPointerDown={(e) => e.stopPropagation()}
                    onClick={(e) => {
                      e.stopPropagation()
                      removeWidget(item.id)
                    }}
                    className="absolute -top-2 -left-1.5 z-30 flex size-6 items-center justify-center rounded-full border border-background bg-destructive text-destructive-foreground shadow-md transition-transform duration-150 ease-[cubic-bezier(0.22,1,0.36,1)] after:absolute after:-inset-2 active:scale-90"
                  >
                    <XIcon className="size-3.5" />
                  </button>
                )}
              </div>
            ))
          )}
        </div>
      ) : (
        /* Main 1-Screen Editable 12×6 Grid */
        <div
          ref={gridRef}
          onContextMenu={(e) => e.preventDefault()}
          onClick={(e) => {
            if (editMode && e.target === gridRef.current) setEditMode(false)
          }}
          className="relative grid min-h-0 flex-1 grid-cols-12 grid-rows-6 gap-2.5"
        >
          {/* Subtle 12×6 snap grid guides in Edit Mode */}
          {editMode && (
            <div className="pointer-events-none absolute inset-0 grid grid-cols-12 grid-rows-6 gap-2.5">
              {GUIDE_CELLS.map((idx) => (
                <div
                  key={idx}
                  className="rounded-xl border border-dashed border-border/35 bg-muted/10"
                />
              ))}
            </div>
          )}

          {/* Drop / Swap target highlight during Move */}
          {editMode && movePreview && (
            <div
              style={{
                gridColumn: `${movePreview.col} / span ${movePreview.colSpan}`,
                gridRow: `${movePreview.row} / span ${movePreview.rowSpan}`,
              }}
              className={cn(
                "pointer-events-none z-10 rounded-xl border-2 border-dashed transition-colors duration-150",
                movePreview.valid
                  ? "border-chart-3 bg-chart-3/12"
                  : "border-destructive/80 bg-destructive/12"
              )}
            />
          )}

          {/* Widgets */}
          {layout.map((item, idx) => {
            const isDragging = activeDragId === item.id
            const isResizing = activeResizeId === item.id
            const isBusy = isDragging || isResizing

            return (
              <div
                key={item.id}
                ref={(el) => {
                  cardRefs.current[item.id] = el
                }}
                data-widget-id={item.id}
                style={{
                  gridColumn: `${item.col} / span ${item.colSpan}`,
                  gridRow: `${item.row} / span ${item.rowSpan}`,
                  animationDelay: editMode && !isBusy ? `${(idx % 5) * 45}ms` : undefined,
                }}
                onPointerDown={handleCardLongPressDown}
                onPointerMove={handleCardLongPressMove}
                onPointerUp={cancelLongPress}
                onPointerCancel={cancelLongPress}
                className={cn(
                  "relative min-h-0 min-w-0",
                  editMode && !isBusy && "animate-ios-wiggle",
                  isDragging && "z-50 shadow-2xl",
                  isResizing && "z-40"
                )}
              >
                <div
                  className={cn(
                    "h-full w-full rounded-xl transition-shadow duration-200",
                    editMode &&
                      (isBusy ? "ring-2 ring-chart-3" : "ring-1 ring-border/80")
                  )}
                >
                  <PanelWidgetRenderer
                    id={item.id}
                    colSpan={item.colSpan}
                    rowSpan={item.rowSpan}
                    snapshot={snapshot}
                    range={range}
                    onRangeChange={onRangeChange}
                    activePoints={activePoints}
                    frametimePoints={frametimePoints}
                    cpuStats={cpuStats}
                    onMediaAction={onMediaAction}
                    onAudioChange={onAudioChange}
                    onSystemAction={onSystemAction}
                  />
                </div>

                {/* Edit mode drag shield + iOS controls */}
                {editMode && (
                  <>
                    {/* Drag surface covering card internals */}
                    <div
                      onPointerDown={(e) => startMove(e, item)}
                      onPointerMove={handleMovePointerMove}
                      onPointerUp={finishMove}
                      onPointerCancel={finishMove}
                      className="absolute inset-0 z-20 cursor-grab rounded-xl touch-none active:cursor-grabbing"
                    />

                    {/* Top-left iOS Remove button */}
                    <button
                      type="button"
                      aria-label={`Remove ${WIDGET_CATALOG[item.id].title}`}
                      onPointerDown={(e) => e.stopPropagation()}
                      onClick={(e) => {
                        e.stopPropagation()
                        removeWidget(item.id)
                      }}
                      className="absolute -top-2 -left-1.5 z-30 flex size-6 items-center justify-center rounded-full border border-background bg-destructive text-destructive-foreground shadow-md transition-transform duration-150 ease-[cubic-bezier(0.22,1,0.36,1)] after:absolute after:-inset-2 active:scale-90"
                    >
                      <XIcon className="size-3.5" />
                    </button>

                    {/* Top-right size badge */}
                    <span
                      className={cn(
                        "pointer-events-none absolute -top-2 right-2 z-30 rounded-full border bg-background px-1.5 py-0.5 font-mono text-[10px] leading-none tabular-nums shadow-sm",
                        isResizing
                          ? "border-chart-3 text-chart-3"
                          : "border-border text-muted-foreground"
                      )}
                    >
                      {item.colSpan}×{item.rowSpan}
                    </span>

                    {/* Bottom-right iOS curved resize grip */}
                    <div
                      role="button"
                      tabIndex={0}
                      aria-label={`Resize ${WIDGET_CATALOG[item.id].title}`}
                      data-resize-handle={item.id}
                      onPointerDown={(e) => startResize(e, item)}
                      onPointerMove={handleResizePointerMove}
                      onPointerUp={finishResize}
                      onPointerCancel={finishResize}
                      className="absolute right-0 bottom-0 z-30 flex size-10 cursor-nwse-resize items-end justify-end p-1.5 touch-none"
                    >
                      <span className="size-4 rounded-br-lg border-r-[2.5px] border-b-[2.5px] border-chart-3 transition-transform duration-150 active:scale-110" />
                    </div>
                  </>
                )}
              </div>
            )
          })}

          {/* Empty state if user removes all widgets */}
          {layout.length === 0 && (
            <div className="col-span-12 row-span-6 flex">{renderEmptyState()}</div>
          )}
        </div>
      )}

      {/* Subtle Floating Page Dots */}
      {pages.length > 1 && (
        <div
          role="tablist"
          aria-label="Panel pages"
          className="fixed left-1/2 z-30 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-border/50 bg-card/75 px-2 py-1 shadow-sm backdrop-blur-md safe-area-bottom-dot"
        >
          {pages.map((p) => {
            const active = p.id === activePage.id
            return (
              <button
                key={p.id}
                type="button"
                role="tab"
                aria-selected={active}
                aria-label={`Switch to ${p.name}`}
                title={p.name}
                onClick={() => handleSelectPage(p.id)}
                className={cn(
                  "h-1.5 rounded-full transition-all duration-200",
                  active
                    ? "w-4 bg-foreground"
                    : "w-1.5 bg-muted-foreground/45 hover:bg-muted-foreground/80"
                )}
              />
            )
          })}
        </div>
      )}

      {/* Widgets, Templates & Page Settings Dialog */}
      <Dialog open={catalogOpen} onOpenChange={handleCatalogOpenChange}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>Widgets &amp; Pages</DialogTitle>
          </DialogHeader>

          <div className="flex max-h-[72vh] flex-col gap-4 overflow-y-auto pr-1">
            {/* (a) Page settings bar */}
            {catalogOpen && (
              <PageSettingsBar
                key={activePage.id}
                pageId={activePage.id}
                pageName={activePage.name}
                matchApps={activePage.matchApps}
                autoSwitch={config.autoSwitch}
                canDelete={pages.length > 1}
                draftRef={pageDraftRef}
              />
            )}

            {/* (b) Layout Templates */}
            <div className="flex flex-col gap-2">
              <span className="text-xs font-medium text-muted-foreground">Layout Templates</span>
              <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                {PANEL_TEMPLATES.map((tpl) => (
                  <button
                    key={tpl.id}
                    type="button"
                    onClick={() => panelLayoutStore.applyTemplate(tpl.id)}
                    className="flex flex-col items-start gap-0.5 rounded-xl border bg-card p-2.5 text-left transition-colors hover:border-chart-3/50 hover:bg-muted/40"
                  >
                    <span className="text-xs font-semibold text-foreground">{tpl.name}</span>
                    <span className="line-clamp-2 text-[11px] leading-snug text-muted-foreground">
                      {tpl.description}
                    </span>
                  </button>
                ))}
              </div>
            </div>

            {/* (c) Widget Grid */}
            <div className="flex flex-col gap-2">
              <span className="text-xs font-medium text-muted-foreground">Widgets</span>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                {WIDGET_ORDER.map((id) => {
                  const meta = WIDGET_CATALOG[id]
                  const onBoard = activeIds.has(id)
                  const canFit = !onBoard && findSpaceForWidget(layout, id) !== null

                  return (
                    <div
                      key={id}
                      className={cn(
                        "flex items-center justify-between gap-2.5 rounded-xl border p-2.5 transition-colors",
                        onBoard ? "border-chart-3/40 bg-chart-3/5" : "bg-card"
                      )}
                    >
                      <div className="flex min-w-0 flex-col gap-0.5">
                        <div className="flex items-center gap-1.5">
                          <span className="truncate text-xs font-semibold">{meta.title}</span>
                          <Badge variant="outline" className="font-mono text-[10px]">
                            {meta.defaultColSpan}×{meta.defaultRowSpan}
                          </Badge>
                        </div>
                        <span className="truncate text-[11px] text-muted-foreground">
                          {meta.description}
                        </span>
                      </div>
                      {onBoard ? (
                        <Button
                          variant="outline"
                          size="xs"
                          className="shrink-0"
                          onClick={() => removeWidget(id)}
                        >
                          Remove
                        </Button>
                      ) : (
                        <Button
                          variant="default"
                          size="xs"
                          className="shrink-0"
                          disabled={!canFit}
                          onClick={() => addWidget(id)}
                        >
                          {canFit ? "Add" : "Full"}
                        </Button>
                      )}
                    </div>
                  )
                })}
              </div>
            </div>
          </div>
        </DialogContent>
      </Dialog>
    </div>
  )
}
