import type { AudioState, MediaState } from "@/types"

type Listener = () => void

let audioState: AudioState | null = null
let mediaState: MediaState | null = null
const audioListeners = new Set<Listener>()
const mediaListeners = new Set<Listener>()

export function sameAudio(a: AudioState | null, b: AudioState | null): boolean {
  if (a === b) return true
  if (!a || !b) return false
  return (
    a.volume === b.volume &&
    a.muted === b.muted &&
    a.micMuted === b.micMuted &&
    a.hasMic === b.hasMic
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
    a.thumbVer === b.thumbVer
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
