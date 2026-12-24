import * as React from "react"

export interface BoxSize {
  w: number
  h: number
}

/**
 * Lightweight ResizeObserver hook returning rounded pixel dimensions of a widget box.
 * Only triggers re-render when rounded w or h actually changes.
 */
export function useBoxSize<T extends HTMLElement = HTMLDivElement>() {
  const ref = React.useRef<T | null>(null)
  const [size, setSize] = React.useState<BoxSize>({ w: 0, h: 0 })

  React.useEffect(() => {
    const el = ref.current
    if (!el) return

    const measure = () => {
      const w = Math.round(el.clientWidth)
      const h = Math.round(el.clientHeight)
      setSize((prev) => (prev.w === w && prev.h === h ? prev : { w, h }))
    }

    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  return [ref, size] as const
}
