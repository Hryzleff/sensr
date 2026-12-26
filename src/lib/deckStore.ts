import type { AudioOutput, AudioSession, AudioState, MediaSource, MediaState } from "@/types"

type Listener = () => void

let audioState: AudioState | null = null
let mediaState: MediaState | null = null
const audioListeners = new Set<Listener>()
const mediaListeners = new Set<Listener>()

function sameSessions(a?: AudioSession[], b?: AudioSession[]): boolean {
  if (a === b) return true
  const la = a?.length ?? 0
  const lb = b?.length ?? 0
  if (la !== lb) return false
  for (let i = 0; i < la; i++) {
    const x = a![i]
    const y = b![i]
    if (x.id !== y.id || x.name !== y.name || x.volume !== y.volume || x.muted !== y.muted) {
      return false
    }
  }
  return true
}

function sameOutputs(a?: AudioOutput[], b?: AudioOutput[]): boolean {
  if (a === b) return true
  const la = a?.length ?? 0
  const lb = b?.length ?? 0
  if (la !== lb) return false
  for (let i = 0; i < la; i++) {
    const x = a![i]
    const y = b![i]
    if (x.id !== y.id || x.name !== y.name || x.active !== y.active) {
      return false
    }
  }
  return true
}

function sameSources(a?: MediaSource[], b?: MediaSource[]): boolean {
  if (a === b) return true
  const la = a?.length ?? 0
  const lb = b?.length ?? 0
  if (la !== lb) return false
  for (let i = 0; i < la; i++) {
    const x = a![i]
    const y = b![i]
    if (x.id !== y.id || x.name !== y.name || x.title !== y.title || x.playing !== y.playing) {
      return false
    }
  }
  return true
}

export function sameAudio(a: AudioState | null, b: AudioState | null): boolean {
  if (a === b) return true
  if (!a || !b) return false
  return (
    a.volume === b.volume &&
    a.muted === b.muted &&
    a.micMuted === b.micMuted &&
    a.hasMic === b.hasMic &&
    sameSessions(a.sessions, b.sessions) &&
    sameOutputs(a.outputs, b.outputs)
  )
}

export function sameMedia(a: MediaState | null, b: MediaState | null): boolean {
  if (a === b) return true
  if (!a || !b) return false
  return (
    a.hasSession === b.hasSession &&
    a.playing === b.playing &&
    a.title === b.title &&
    a.artist === b.artist &&
    a.app === b.app &&
    a.thumbVer === b.thumbVer &&
    (a.sourceId ?? "") === (b.sourceId ?? "") &&
    sameSources(a.sources, b.sources)
  )
}

export const deckStore = {
  getAudio: () => audioState,
  getMedia: () => mediaState,
  subscribeAudio: (listener: Listener) => {
    audioListeners.add(listener)
    return () => {
      audioListeners.delete(listener)
    }
  },
  subscribeMedia: (listener: Listener) => {
    mediaListeners.add(listener)
    return () => {
      mediaListeners.delete(listener)
    }
  },
  setAudio: (next: AudioState | null) => {
    if (sameAudio(audioState, next)) return
    audioState = next
    audioListeners.forEach((l) => l())
  },
  updateAudio: (updater: (prev: AudioState | null) => AudioState | null) => {
    deckStore.setAudio(updater(audioState))
  },
  setMedia: (next: MediaState | null) => {
    if (sameMedia(mediaState, next)) return
    mediaState = next
    mediaListeners.forEach((l) => l())
  },
  updateMedia: (updater: (prev: MediaState | null) => MediaState | null) => {
    deckStore.setMedia(updater(mediaState))
  },
}
