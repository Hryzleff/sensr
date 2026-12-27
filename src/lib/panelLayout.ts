export const GRID_COLS = 12
export const GRID_ROWS = 6
export const MAX_PAGES = 12
const STORAGE_KEY_V1 = "sensr-panel-layout-v1"
const STORAGE_KEY_V2 = "sensr-panel-layout-v2"

export type WidgetId =
  | "cpu"
  | "gpu"
  | "fps"
  | "system"
  | "chart"
  | "procs"
  | "deck"
  | "mixer"
  | "actions"
  | "ai"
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

export interface PanelPage {
  id: string
  name: string
  items: PanelWidgetItem[]
  matchApps?: string[]
}

export interface PanelConfig {
  version: 2
  activePageId: string
  autoSwitch: boolean
  pages: PanelPage[]
}

export interface PanelTemplate {
  id: string
  name: string
  description: string
  items: PanelWidgetItem[]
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
  mixer: {
    id: "mixer",
    title: "Mixer",
    description: "Per-app volume & outputs",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
  fps: {
    id: "fps",
    title: "FPS",
    description: "RTSS FPS, 1% low & frametime",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 1,
    minRowSpan: 1,
  },
  actions: {
    id: "actions",
    title: "Controls",
    description: "Lock, display, sleep & OBS",
    defaultColSpan: 4,
    defaultRowSpan: 2,
    minColSpan: 2,
    minRowSpan: 1,
  },
  ai: {
    id: "ai",
    title: "AI Agents",
    description: "Active coding agent sessions",
    defaultColSpan: 4,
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
  "fps",
  "system",
  "chart",
  "procs",
  "deck",
  "mixer",
  "actions",
  "ai",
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

export const PANEL_TEMPLATES: PanelTemplate[] = [
  {
    id: "default",
    name: "Default",
    description: "Thermals, chart, processes & media",
    items: DEFAULT_PANEL_LAYOUT,
  },
  {
    id: "gaming",
    name: "Gaming",
    description: "CPU, GPU, RTSS FPS, network & mixer",
    items: [
      { id: "cpu", col: 1, row: 1, colSpan: 3, rowSpan: 2 },
      { id: "gpu", col: 4, row: 1, colSpan: 3, rowSpan: 2 },
      { id: "fps", col: 7, row: 1, colSpan: 3, rowSpan: 2 },
      { id: "network", col: 10, row: 1, colSpan: 3, rowSpan: 2 },
      { id: "chart", col: 1, row: 3, colSpan: 7, rowSpan: 4 },
      { id: "mixer", col: 8, row: 3, colSpan: 5, rowSpan: 2 },
      { id: "deck", col: 8, row: 5, colSpan: 5, rowSpan: 2 },
    ],
  },
  {
    id: "mixer-desk",
    name: "Mixer Desk",
    description: "Full audio mixer, media & vitals",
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
    id: "minimal-oled",
    name: "Minimal OLED",
    description: "Clock, CPU, GPU, media & mixer",
    items: [
      { id: "clock", col: 1, row: 1, colSpan: 4, rowSpan: 3 },
      { id: "cpu", col: 5, row: 1, colSpan: 4, rowSpan: 3 },
      { id: "gpu", col: 9, row: 1, colSpan: 4, rowSpan: 3 },
      { id: "deck", col: 1, row: 4, colSpan: 6, rowSpan: 3 },
      { id: "mixer", col: 7, row: 4, colSpan: 6, rowSpan: 3 },
    ],
  },
  {
    id: "creator-dev",
    name: "Creator & Dev",
    description: "AI agents, OBS controls, mixer & procs",
    items: [
      { id: "cpu", col: 1, row: 1, colSpan: 3, rowSpan: 2 },
      { id: "gpu", col: 4, row: 1, colSpan: 3, rowSpan: 2 },
      { id: "ai", col: 7, row: 1, colSpan: 6, rowSpan: 2 },
      { id: "actions", col: 1, row: 3, colSpan: 6, rowSpan: 2 },
      { id: "mixer", col: 7, row: 3, colSpan: 6, rowSpan: 2 },
      { id: "deck", col: 1, row: 5, colSpan: 6, rowSpan: 2 },
      { id: "procs", col: 7, row: 5, colSpan: 6, rowSpan: 2 },
    ],
  },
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
    Number.isInteger(item.col) &&
    Number.isInteger(item.row) &&
    Number.isInteger(item.colSpan) &&
    Number.isInteger(item.rowSpan) &&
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
    if (!a || !inBounds(a) || seen.has(a.id)) return false
    seen.add(a.id)
    for (let j = i + 1; j < items.length; j++) {
      if (overlaps(a, items[j])) return false
    }
  }
  return true
}

function cloneItems(items: PanelWidgetItem[]): PanelWidgetItem[] {
  return items.map((it) => ({ ...it }))
}

function normalizeMatchApps(raw: unknown): string[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const seen = new Set<string>()
  const out: string[] = []
  for (const entry of raw) {
    if (typeof entry !== "string") continue
    const trimmed = entry.trim()
    if (!trimmed) continue
    const key = trimmed.toLowerCase()
    if (seen.has(key)) continue
    seen.add(key)
    out.push(trimmed)
  }
  return out.length > 0 ? out : undefined
}

function createDefaultConfig(): PanelConfig {
  return {
    version: 2,
    activePageId: "page-1",
    autoSwitch: false,
    pages: [{ id: "page-1", name: "Main", items: cloneItems(DEFAULT_PANEL_LAYOUT) }],
  }
}

export function parsePanelConfig(raw: unknown): PanelConfig | null {
  if (Array.isArray(raw)) {
    if (!isValidLayout(raw as PanelWidgetItem[])) return null
    return {
      version: 2,
      activePageId: "page-1",
      autoSwitch: false,
      pages: [{ id: "page-1", name: "Main", items: cloneItems(raw as PanelWidgetItem[]) }],
    }
  }

  if (!raw || typeof raw !== "object") return null
  const obj = raw as Record<string, unknown>
  if (!Array.isArray(obj.pages) || obj.pages.length === 0 || obj.pages.length > MAX_PAGES) {
    return null
  }

  const seenIds = new Set<string>()
  const pages: PanelPage[] = []
  for (let i = 0; i < obj.pages.length; i++) {
    const p = obj.pages[i]
    if (!p || typeof p !== "object") return null
    const rec = p as Record<string, unknown>
    const rawId = typeof rec.id === "string" ? rec.id.trim() : ""
    const id = rawId && !seenIds.has(rawId) ? rawId : `page-${i + 1}`
    if (seenIds.has(id)) return null
    seenIds.add(id)

    const rawName = typeof rec.name === "string" ? rec.name.trim() : ""
    const name = rawName || `Page ${i + 1}`
    if (!Array.isArray(rec.items) || !isValidLayout(rec.items as PanelWidgetItem[])) {
      return null
    }

    const matchApps = normalizeMatchApps(rec.matchApps)
    pages.push({
      id,
      name,
      items: cloneItems(rec.items as PanelWidgetItem[]),
      ...(matchApps ? { matchApps } : {}),
    })
  }

  const requestedActive = typeof obj.activePageId === "string" ? obj.activePageId : ""
  const activePageId = pages.some((p) => p.id === requestedActive) ? requestedActive : pages[0].id

  return {
    version: 2,
    activePageId,
    autoSwitch: Boolean(obj.autoSwitch),
    pages,
  }
}

function hasSavedLocalLayout(): boolean {
  try {
    return (
      localStorage.getItem(STORAGE_KEY_V2) !== null ||
      localStorage.getItem(STORAGE_KEY_V1) !== null
    )
  } catch {
    return false
  }
}

export function loadPanelConfig(): PanelConfig {
  try {
    const rawV2 = localStorage.getItem(STORAGE_KEY_V2)
    if (rawV2) {
      const parsedV2 = parsePanelConfig(JSON.parse(rawV2))
      if (parsedV2) return parsedV2
    }
    const rawV1 = localStorage.getItem(STORAGE_KEY_V1)
    if (rawV1) {
      const parsedV1 = parsePanelConfig(JSON.parse(rawV1))
      if (parsedV1) return parsedV1
    }
  } catch {
    // ignore storage errors
  }
  return createDefaultConfig()
}

export function savePanelConfig(config: PanelConfig): void {
  try {
    localStorage.setItem(STORAGE_KEY_V2, JSON.stringify(config))
  } catch {
    // ignore storage errors
  }
}

export function loadPanelLayout(): PanelWidgetItem[] {
  const cfg = loadPanelConfig()
  const active = cfg.pages.find((p) => p.id === cfg.activePageId) ?? cfg.pages[0]
  return active.items
}

export function savePanelLayout(items: PanelWidgetItem[]): void {
  const cfg = loadPanelConfig()
  const next: PanelConfig = {
    ...cfg,
    pages: cfg.pages.map((p) => (p.id === cfg.activePageId ? { ...p, items } : p)),
  }
  savePanelConfig(next)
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

function sameStringList(a?: string[], b?: string[]): boolean {
  const la = a?.length ?? 0
  const lb = b?.length ?? 0
  if (la !== lb) return false
  for (let i = 0; i < la; i++) {
    if (a![i] !== b![i]) return false
  }
  return true
}

function sameConfig(a: PanelConfig, b: PanelConfig): boolean {
  if (a === b) return true
  if (
    a.activePageId !== b.activePageId ||
    a.autoSwitch !== b.autoSwitch ||
    a.pages.length !== b.pages.length
  ) {
    return false
  }
  for (let i = 0; i < a.pages.length; i++) {
    const x = a.pages[i]
    const y = b.pages[i]
    if (
      x.id !== y.id ||
      x.name !== y.name ||
      !sameStringList(x.matchApps, y.matchApps) ||
      !sameLayout(x.items, y.items)
    ) {
      return false
    }
  }
  return true
}

function getActiveItemsFrom(cfg: PanelConfig): PanelWidgetItem[] {
  return (cfg.pages.find((p) => p.id === cfg.activePageId) ?? cfg.pages[0]).items
}

type LayoutListener = () => void
let currentConfig: PanelConfig = loadPanelConfig()
let currentActiveItems: PanelWidgetItem[] = getActiveItemsFrom(currentConfig)
const layoutListeners = new Set<LayoutListener>()
let seededServerOnce = false

function emitLayout() {
  layoutListeners.forEach((l) => l())
}

function setConfigState(next: PanelConfig) {
  currentConfig = next
  currentActiveItems = getActiveItemsFrom(next)
}

function postLayoutToServer(config: PanelConfig) {
  void fetch("/api/layout", {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "X-Sensr-Requested": "1",
    },
    body: JSON.stringify(config),
  }).catch(() => {})
}

function commitConfig(next: PanelConfig, syncServer = true) {
  const changed = !sameConfig(currentConfig, next)
  setConfigState(next)
  savePanelConfig(next)
  if (changed) emitLayout()
  if (syncServer && changed) postLayoutToServer(next)
}

function nextUniquePageId(pages: PanelPage[]): string {
  const used = new Set(pages.map((p) => p.id))
  for (let n = 1; n <= 99; n++) {
    const candidate = `page-${n}`
    if (!used.has(candidate)) return candidate
  }
  return `page-${Date.now().toString(36)}`
}

export const panelLayoutStore = {
  getConfig: () => currentConfig,
  get: () => currentActiveItems,
  subscribe: (listener: LayoutListener) => {
    layoutListeners.add(listener)
    return () => {
      layoutListeners.delete(listener)
    }
  },
  setActivePage: (pageId: string) => {
    if (currentConfig.activePageId === pageId) return
    if (!currentConfig.pages.some((p) => p.id === pageId)) return
    commitConfig({ ...currentConfig, activePageId: pageId }, false)
  },
  addPage: (name?: string, templateId?: string) => {
    if (currentConfig.pages.length >= MAX_PAGES) return null
    const id = nextUniquePageId(currentConfig.pages)
    const trimmed = name?.trim()
    const pageName = trimmed || `Page ${currentConfig.pages.length + 1}`
    const tpl = templateId ? PANEL_TEMPLATES.find((t) => t.id === templateId) : undefined
    const newPage: PanelPage = {
      id,
      name: pageName,
      items: tpl ? cloneItems(tpl.items) : [],
    }
    commitConfig({
      ...currentConfig,
      activePageId: id,
      pages: [...currentConfig.pages, newPage],
    })
    return newPage
  },
  deletePage: (pageId: string) => {
    if (currentConfig.pages.length <= 1) return
    const idx = currentConfig.pages.findIndex((p) => p.id === pageId)
    if (idx === -1) return
    const nextPages = currentConfig.pages.filter((p) => p.id !== pageId)
    const nextActiveId =
      currentConfig.activePageId === pageId
        ? nextPages[Math.min(idx, nextPages.length - 1)].id
        : currentConfig.activePageId
    commitConfig({
      ...currentConfig,
      activePageId: nextActiveId,
      pages: nextPages,
    })
  },
  renamePage: (pageId: string, name: string) => {
    const trimmed = name.trim()
    if (!trimmed) return
    const target = currentConfig.pages.find((p) => p.id === pageId)
    if (!target || target.name === trimmed) return
    commitConfig({
      ...currentConfig,
      pages: currentConfig.pages.map((p) => (p.id === pageId ? { ...p, name: trimmed } : p)),
    })
  },
  setPageMatchApps: (pageId: string, apps: string[]) => {
    const normalized = normalizeMatchApps(apps)
    const target = currentConfig.pages.find((p) => p.id === pageId)
    if (!target || sameStringList(target.matchApps, normalized)) return
    commitConfig({
      ...currentConfig,
      pages: currentConfig.pages.map((p) => {
        if (p.id !== pageId) return p
        const nextPage: PanelPage = { id: p.id, name: p.name, items: p.items }
        if (normalized) nextPage.matchApps = normalized
        return nextPage
      }),
    })
  },
  setAutoSwitch: (enabled: boolean) => {
    if (currentConfig.autoSwitch === enabled) return
    commitConfig({ ...currentConfig, autoSwitch: enabled })
  },
  applyTemplate: (templateId: string) => {
    const tpl = PANEL_TEMPLATES.find((t) => t.id === templateId)
    if (!tpl) return
    const items = cloneItems(tpl.items)
    commitConfig({
      ...currentConfig,
      pages: currentConfig.pages.map((p) =>
        p.id === currentConfig.activePageId ? { ...p, items } : p
      ),
    })
  },
  setPreview: (next: PanelWidgetItem[]) => {
    if (sameLayout(currentActiveItems, next)) return
    const nextCfg: PanelConfig = {
      ...currentConfig,
      pages: currentConfig.pages.map((p) =>
        p.id === currentConfig.activePageId ? { ...p, items: next } : p
      ),
    }
    setConfigState(nextCfg)
    emitLayout()
  },
  commit: (next: PanelWidgetItem[]) => {
    const nextCfg: PanelConfig = {
      ...currentConfig,
      pages: currentConfig.pages.map((p) =>
        p.id === currentConfig.activePageId ? { ...p, items: next } : p
      ),
    }
    commitConfig(nextCfg)
  },
  resetActivePage: () => {
    panelLayoutStore.commit(cloneItems(DEFAULT_PANEL_LAYOUT))
  },
  applyServerLayout: (raw: unknown) => {
    if (raw === null) {
      // First-time sync: if this browser already has a custom local layout, push it to server once
      if (!seededServerOnce && hasSavedLocalLayout()) {
        seededServerOnce = true
        postLayoutToServer(currentConfig)
        return
      }
      const def = createDefaultConfig()
      if (!sameConfig(currentConfig, def)) {
        setConfigState(def)
        savePanelConfig(def)
        emitLayout()
      }
      return
    }

    const parsed = parsePanelConfig(raw)
    if (!parsed) return
    seededServerOnce = true

    const preserveActive = parsed.pages.some((p) => p.id === currentConfig.activePageId)
    const merged: PanelConfig = {
      ...parsed,
      activePageId: preserveActive ? currentConfig.activePageId : parsed.activePageId,
    }
    if (!sameConfig(currentConfig, merged)) {
      setConfigState(merged)
      savePanelConfig(merged)
      emitLayout()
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
