import * as React from "react"
import { cn } from "cn"
import {
  PlusIcon,
  RotateCcwIcon,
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
import { DynamicPill } from "@/components/DynamicPill"
import { PanelWidgetRenderer } from "@/components/PanelWidgets"
import {
  DEFAULT_PANEL_LAYOUT,
  findSpaceForWidget,
  GRID_COLS,
  GRID_ROWS,
  panelLayoutStore,
  tryMoveWidget,
  tryResizeWidget,
  WIDGET_CATALOG,
  WIDGET_ORDER,
  type PanelWidgetItem,
  type WidgetId,
} from "@/lib/panelLayout"
import type {
  ChartPoint,
  HealthResponse,
  MetricStats,
  RangeKey,
  Snapshot,
  ThemeMode,
} from "@/types"

interface PanelViewProps {
  snapshot: Snapshot | null
  connected: boolean
  streamError: string | null
  range: RangeKey
  onRangeChange: (r: RangeKey) => void
  activePoints: ChartPoint[]
  cpuStats: MetricStats
  theme: ThemeMode
  onCycleTheme: () => void
  onSwitchToFull: () => void
  onOpenQr: () => void
  onElevate: () => void
  health: HealthResponse | null
  onMediaAction: (action: "toggle" | "next" | "prev") => void
  onAudioChange: (patch: { volume?: number; mute?: boolean; micMute?: boolean }) => void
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

export function PanelView({
  snapshot,
  connected,
  streamError,
  range,
  onRangeChange,
  activePoints,
  cpuStats,
  theme,
  onCycleTheme,
  onSwitchToFull,
  onOpenQr,
  onElevate,
  health,
  onMediaAction,
  onAudioChange,
}: PanelViewProps) {
  const layout = React.useSyncExternalStore(panelLayoutStore.subscribe, panelLayoutStore.get)
  const [editMode, setEditMode] = React.useState(false)
  const [catalogOpen, setCatalogOpen] = React.useState(false)

  const [activeDragId, setActiveDragId] = React.useState<WidgetId | null>(null)
  const [activeResizeId, setActiveResizeId] = React.useState<WidgetId | null>(null)
  const [movePreview, setMovePreview] = React.useState<MovePreview | null>(null)

  const gridRef = React.useRef<HTMLDivElement>(null)
  const cardRefs = React.useRef<Partial<Record<WidgetId, HTMLDivElement | null>>>({})
  const longPressTimerRef = React.useRef<number | null>(null)
  const longPressOriginRef = React.useRef<{ x: number; y: number } | null>(null)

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

  React.useEffect(() => {
    if (!editMode) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !catalogOpen) setEditMode(false)
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [editMode, catalogOpen])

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
    commitLayout(DEFAULT_PANEL_LAYOUT)
  }

  const alerts = snapshot?.alerts ?? []
  const activeIds = React.useMemo(() => new Set(layout.map((x) => x.id)), [layout])

  return (
    <div className="relative flex h-dvh w-screen flex-col overflow-hidden bg-background p-2.5 text-foreground select-none">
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
      />

      {/* Main 1-Screen Editable 12×6 Grid */}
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
                    (isBusy
                      ? "ring-2 ring-chart-3"
                      : "ring-1 ring-border/80")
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
                  cpuStats={cpuStats}
                  onMediaAction={onMediaAction}
                  onAudioChange={onAudioChange}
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

                  {/* Top-right size badge (straddles top border, never covers card badges) */}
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
          <div className="col-span-12 row-span-6 flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed text-center">
            <p className="text-sm text-muted-foreground">No widgets</p>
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
        )}
      </div>

      {/* Widget Catalog Dialog */}
      <Dialog open={catalogOpen} onOpenChange={setCatalogOpen}>
        <DialogContent className="sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>Widgets</DialogTitle>
          </DialogHeader>
          <div className="grid max-h-[60vh] grid-cols-1 gap-2 overflow-y-auto pr-1 sm:grid-cols-2">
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
        </DialogContent>
      </Dialog>
    </div>
  )
}
