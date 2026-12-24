export const GRID_COLS = 12
export const GRID_ROWS = 6
const STORAGE_KEY = "sensr-panel-layout-v1"

export type WidgetId =
  | "cpu"
  | "gpu"
  | "system"
  | "chart"
  | "procs"
  | "deck"
  | "clock"
  | "ram"
  | "network"
  | "disks"
  | "fans"
  | "spikes"

export interface PanelWidgetItem {
  id: WidgetId
  col: number // 1..12
  row: number // 1..6
  colSpan: number
  rowSpan: number
}

export interface WidgetMeta {
  id: WidgetId
  title: string
  description: string
  defaultColSpan: number
  defaultRowSpan: number
  minColSpan: number
  minRowSpan: number
}

export const WIDGET_CATALOG: Record<WidgetId, WidgetMeta> = {
  cpu: {
    id: "cpu",
    title: "CPU",
    description: "Temp, load, power, clocks",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  gpu: {
    id: "gpu",
    title: "GPU",
    description: "Core, hot spot, power, fan",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  system: {
    id: "system",
    title: "System",
    description: "RAM, network, drives",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
  chart: {
    id: "chart",
    title: "Chart",
    description: "CPU & GPU history",
    defaultColSpan: 7,
    defaultRowSpan: 4,
    minColSpan: 2,
    minRowSpan: 1,
  },
  procs: {
    id: "procs",
    title: "Processes",
    description: "Top CPU & RAM",
    defaultColSpan: 5,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
  deck: {
    id: "deck",
    title: "Media",
    description: "Playback, volume, mic",
    defaultColSpan: 5,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
  clock: {
    id: "clock",
    title: "Clock",
    description: "Time & date",
    defaultColSpan: 3,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  ram: {
    id: "ram",
    title: "Memory",
    description: "Usage & DIMM temps",
    defaultColSpan: 3,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  network: {
    id: "network",
    title: "Network",
    description: "Speed & session traffic",
    defaultColSpan: 3,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  disks: {
    id: "disks",
    title: "Storage",
    description: "Volumes & NVMe temps",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
  fans: {
    id: "fans",
    title: "Cooling",
    description: "Fans & board temps",
    defaultColSpan: 3,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  spikes: {
    id: "spikes",
    title: "Spikes",
    description: "CPU peaks ≥ 70 °C",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
}

export const WIDGET_ORDER: WidgetId[] = [
  "cpu",
  "gpu",
  "system",
  "chart",
  "procs",
  "deck",
  "clock",
  "ram",
  "network",
  "disks",
  "fans",
  "spikes",
]

export const DEFAULT_PANEL_LAYOUT: PanelWidgetItem[] = [
  { id: "cpu", col: 1, row: 1, colSpan: 4, rowSpan: 2 },
  { id: "gpu", col: 5, row: 1, colSpan: 4, rowSpan: 2 },
  { id: "system", col: 9, row: 1, colSpan: 4, rowSpan: 2 },
  { id: "chart", col: 1, row: 3, colSpan: 7, rowSpan: 4 },
  { id: "procs", col: 8, row: 3, colSpan: 5, rowSpan: 2 },
  { id: "deck", col: 8, row: 5, colSpan: 5, rowSpan: 2 },
]

export function overlaps(a: PanelWidgetItem, b: PanelWidgetItem): boolean {
  return (
    a.col < b.col + b.colSpan &&
    a.col + a.colSpan > b.col &&
    a.row < b.row + b.rowSpan &&
    a.row + a.rowSpan > b.row
  )
}

function inBounds(item: PanelWidgetItem): boolean {
  const meta = WIDGET_CATALOG[item.id]
  if (!meta) return false
  return (
    item.col >= 1 &&
    item.row >= 1 &&
    item.colSpan >= meta.minColSpan &&
    item.rowSpan >= meta.minRowSpan &&
    item.col + item.colSpan - 1 <= GRID_COLS &&
    item.row + item.rowSpan - 1 <= GRID_ROWS
  )
}

export function isValidLayout(items: PanelWidgetItem[]): boolean {
  const seen = new Set<WidgetId>()
  for (let i = 0; i < items.length; i++) {
    const a = items[i]
    if (!inBounds(a) || seen.has(a.id)) return false
    seen.add(a.id)
    for (let j = i + 1; j < items.length; j++) {
      if (overlaps(a, items[j])) return false
    }
  }
  return true
}

function hasSavedLocalLayout(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) !== null
  } catch {
    return false
  }
}

export function loadPanelLayout(): PanelWidgetItem[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return DEFAULT_PANEL_LAYOUT
    const parsed = JSON.parse(raw) as PanelWidgetItem[]
    if (!Array.isArray(parsed)) return DEFAULT_PANEL_LAYOUT
    if (!isValidLayout(parsed)) return DEFAULT_PANEL_LAYOUT
    return parsed
  } catch {
    return DEFAULT_PANEL_LAYOUT
  }
}

export function savePanelLayout(items: PanelWidgetItem[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(items))
  } catch {
    // ignore storage errors
  }
}

function sameLayout(a: PanelWidgetItem[], b: PanelWidgetItem[]): boolean {
  if (a === b) return true
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) {
    const x = a[i]
    const y = b[i]
    if (
      x.id !== y.id ||
      x.col !== y.col ||
      x.row !== y.row ||
      x.colSpan !== y.colSpan ||
      x.rowSpan !== y.rowSpan
    ) {
      return false
    }
  }
  return true
}

type LayoutListener = () => void
let currentLayout: PanelWidgetItem[] = loadPanelLayout()
const layoutListeners = new Set<LayoutListener>()
let seededServerOnce = false

function emitLayout() {
  layoutListeners.forEach((l) => l())
}

function postLayoutToServer(items: PanelWidgetItem[]) {
  void fetch("/api/layout", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(items),
  }).catch(() => {})
}

export const panelLayoutStore = {
  get: () => currentLayout,
  subscribe: (listener: LayoutListener) => {
    layoutListeners.add(listener)
    return () => {
      layoutListeners.delete(listener)
    }
  },
  setPreview: (next: PanelWidgetItem[]) => {
    if (sameLayout(currentLayout, next)) return
    currentLayout = next
    emitLayout()
  },
  commit: (next: PanelWidgetItem[]) => {
    const changed = !sameLayout(currentLayout, next)
    currentLayout = next
    savePanelLayout(next)
    if (changed) emitLayout()
    postLayoutToServer(next)
  },
  applyServerLayout: (raw: unknown) => {
    if (raw === null) {
      // First-time sync: if this browser already has a custom local layout, push it to server once
      if (!seededServerOnce && hasSavedLocalLayout()) {
        seededServerOnce = true
        postLayoutToServer(currentLayout)
        return
      }
      if (!sameLayout(currentLayout, DEFAULT_PANEL_LAYOUT)) {
        currentLayout = DEFAULT_PANEL_LAYOUT
        savePanelLayout(DEFAULT_PANEL_LAYOUT)
        emitLayout()
      }
      return
    }
    if (Array.isArray(raw) && isValidLayout(raw as PanelWidgetItem[])) {
      const next = raw as PanelWidgetItem[]
      seededServerOnce = true
      if (!sameLayout(currentLayout, next)) {
        currentLayout = next
        savePanelLayout(next)
        emitLayout()
      }
    }
  },
}

/**
 * Resize widget to target (colSpan, rowSpan) with elastic neighbor yield on packed grids.
 */
export function tryResizeWidget(
  items: PanelWidgetItem[],
  id: WidgetId,
  rawColSpan: number,
  rawRowSpan: number
): PanelWidgetItem[] | null {
  const idx = items.findIndex((x) => x.id === id)
  if (idx === -1) return null
  const orig = items[idx]
  const meta = WIDGET_CATALOG[id]

  const colSpan = Math.max(meta.minColSpan, Math.min(GRID_COLS - orig.col + 1, rawColSpan))
  const rowSpan = Math.max(meta.minRowSpan, Math.min(GRID_ROWS - orig.row + 1, rawRowSpan))
  if (colSpan === orig.colSpan && rowSpan === orig.rowSpan) return items

  const resized: PanelWidgetItem = { ...orig, colSpan, rowSpan }
  const next = items.map((it) => (it.id === id ? resized : { ...it }))

  const origRight = orig.col + orig.colSpan
  const origBottom = orig.row + orig.rowSpan
  const newRight = resized.col + resized.colSpan
  const newBottom = resized.row + resized.rowSpan

  for (let i = 0; i < next.length; i++) {
    const other = next[i]
    if (other.id === id || !overlaps(resized, other)) continue

    const oMeta = WIDGET_CATALOG[other.id]
    const grewRightInto = newRight > origRight && other.col >= origRight
    const grewDownInto = newBottom > origBottom && other.row >= origBottom

    if (grewRightInto && !grewDownInto) {
      const shift = newRight - other.col
      const trimmedColSpan = other.colSpan - shift
      if (trimmedColSpan < oMeta.minColSpan) return null
      next[i] = { ...other, col: other.col + shift, colSpan: trimmedColSpan }
    } else if (grewDownInto && !grewRightInto) {
      const shift = newBottom - other.row
      const trimmedRowSpan = other.rowSpan - shift
      if (trimmedRowSpan < oMeta.minRowSpan) return null
      next[i] = { ...other, row: other.row + shift, rowSpan: trimmedRowSpan }
    } else if (grewRightInto && grewDownInto) {
      // Corner neighbor: try trimming horizontally first, then vertically
      const hShift = newRight - other.col
      const vShift = newBottom - other.row
      if (other.colSpan - hShift >= oMeta.minColSpan) {
        next[i] = { ...other, col: other.col + hShift, colSpan: other.colSpan - hShift }
      } else if (other.rowSpan - vShift >= oMeta.minRowSpan) {
        next[i] = { ...other, row: other.row + vShift, rowSpan: other.rowSpan - vShift }
      } else {
        return null
      }
    } else {
      return null
    }
  }

  return isValidLayout(next) ? next : null
}

/**
 * Move widget to (col, row), or cleanly swap slots when dropped onto another single widget.
 */
export function tryMoveWidget(
  items: PanelWidgetItem[],
  id: WidgetId,
  rawCol: number,
  rawRow: number
): { layout: PanelWidgetItem[]; swappedWith?: WidgetId } | null {
  const orig = items.find((x) => x.id === id)
  if (!orig) return null

  const col = Math.max(1, Math.min(GRID_COLS - orig.colSpan + 1, rawCol))
  const row = Math.max(1, Math.min(GRID_ROWS - orig.rowSpan + 1, rawRow))
  if (col === orig.col && row === orig.row) return { layout: items }

  const moved: PanelWidgetItem = { ...orig, col, row }
  const colliding = items.filter((it) => it.id !== id && overlaps(moved, it))

  if (colliding.length === 0) {
    const layout = items.map((it) => (it.id === id ? moved : it))
    return isValidLayout(layout) ? { layout } : null
  }

  // Exact single-widget slot swap (works even on a 100% full 12x6 screen)
  if (colliding.length === 1) {
    const other = colliding[0]
    const myMeta = WIDGET_CATALOG[id]
    const otherMeta = WIDGET_CATALOG[other.id]
    if (
      other.colSpan >= myMeta.minColSpan &&
      other.rowSpan >= myMeta.minRowSpan &&
      orig.colSpan >= otherMeta.minColSpan &&
      orig.rowSpan >= otherMeta.minRowSpan
    ) {
      const swapped = items.map((it) => {
        if (it.id === id) {
          return { ...it, col: other.col, row: other.row, colSpan: other.colSpan, rowSpan: other.rowSpan }
        }
        if (it.id === other.id) {
          return { ...it, col: orig.col, row: orig.row, colSpan: orig.colSpan, rowSpan: orig.rowSpan }
        }
        return it
      })
      if (isValidLayout(swapped)) {
        return { layout: swapped, swappedWith: other.id }
      }
    }
  }

  return null
}

/**
 * Find the best free slot on the 12x6 grid for adding a widget (prefers default size,
 * gracefully fits into smaller free gaps down to minColSpan x minRowSpan).
 */
export function findSpaceForWidget(
  items: PanelWidgetItem[],
  id: WidgetId
): PanelWidgetItem | null {
  const meta = WIDGET_CATALOG[id]
  if (!meta || items.some((x) => x.id === id)) return null

  const candidateSizes: Array<[number, number]> = []
  for (let cs = meta.defaultColSpan; cs >= meta.minColSpan; cs--) {
    for (let rs = meta.defaultRowSpan; rs >= meta.minRowSpan; rs--) {
      candidateSizes.push([cs, rs])
    }
  }
  candidateSizes.sort((a, b) => b[0] * b[1] - a[0] * a[1])

  for (const [colSpan, rowSpan] of candidateSizes) {
    for (let row = 1; row <= GRID_ROWS - rowSpan + 1; row++) {
      for (let col = 1; col <= GRID_COLS - colSpan + 1; col++) {
        const candidate: PanelWidgetItem = { id, col, row, colSpan, rowSpan }
        if (items.every((it) => !overlaps(candidate, it))) {
          return candidate
        }
      }
    }
  }

  return null
}
