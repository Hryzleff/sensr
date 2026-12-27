import * as React from "react"
import { CheckIcon, CopyIcon, RefreshCwIcon, ShieldOffIcon } from "lucide-react"
import { encode } from "uqr"

import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Skeleton } from "@/components/ui/skeleton"

interface QrDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  url: string
  healthLoaded?: boolean
  isLocalHost?: boolean
  authEnabled?: boolean
}

function copyTextFallback(text: string): boolean {
  try {
    const ta = document.createElement("textarea")
    ta.value = text
    ta.style.position = "fixed"
    ta.style.opacity = "0"
    document.body.appendChild(ta)
    ta.focus()
    ta.select()
    const ok = document.execCommand("copy")
    document.body.removeChild(ta)
    return ok
  } catch {
    return false
  }
}

export function QrDialog({
  open,
  onOpenChange,
  url,
  healthLoaded = true,
  isLocalHost = false,
  authEnabled = true,
}: QrDialogProps) {
  const [copied, setCopied] = React.useState(false)
  const [pairUrl, setPairUrl] = React.useState<string | null>(null)
  const [mintedLanUrl, setMintedLanUrl] = React.useState<string | null>(null)
  const [minting, setMinting] = React.useState(false)
  const [mintFailed, setMintFailed] = React.useState(false)
  const [revoking, setRevoking] = React.useState(false)
  const [revokeStatus, setRevokeStatus] = React.useState<"idle" | "ok" | "error">("idle")

  const mintPairCode = React.useCallback(async () => {
    if (!isLocalHost || !authEnabled) {
      setPairUrl(null)
      setMintedLanUrl(null)
      return
    }
    setMinting(true)
    setMintFailed(false)
    try {
      const res = await fetch("/api/pair-code", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-Sensr-Requested": "1",
        },
        body: "{}",
      })
      if (res.ok) {
        const data = (await res.json()) as {
          ok?: boolean
          lanUrl?: string
          pairUrl?: string
        }
        if (data.lanUrl) setMintedLanUrl(data.lanUrl)
        setPairUrl(data.pairUrl ?? null)
      } else {
        setMintFailed(true)
      }
    } catch {
      setMintFailed(true)
    } finally {
      setMinting(false)
    }
  }, [isLocalHost, authEnabled])

  React.useEffect(() => {
    if (!open || !healthLoaded || !isLocalHost || !authEnabled) return
    let cancelled = false
    fetch("/api/pair-code", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-Sensr-Requested": "1",
      },
      body: "{}",
    })
      .then(async (res) => {
        if (cancelled) return
        if (res.ok) {
          const data = (await res.json()) as {
            ok?: boolean
            lanUrl?: string
            pairUrl?: string
          }
          if (cancelled) return
          if (data.lanUrl) setMintedLanUrl(data.lanUrl)
          setPairUrl(data.pairUrl ?? null)
          setMintFailed(false)
        } else {
          setMintFailed(true)
        }
      })
      .catch(() => {
        if (!cancelled) setMintFailed(true)
      })
    return () => {
      cancelled = true
    }
  }, [open, healthLoaded, isLocalHost, authEnabled])

  const handleOpenChange = React.useCallback(
    (nextOpen: boolean) => {
      if (!nextOpen) {
        setPairUrl(null)
        setMintedLanUrl(null)
        setMintFailed(false)
        setRevokeStatus("idle")
      }
      onOpenChange(nextOpen)
    },
    [onOpenChange]
  )

  const shownUrl = mintedLanUrl || url || window.location.origin
  const targetUrl = pairUrl || shownUrl
  const loadingQr =
    !healthLoaded ||
    (open && isLocalHost && authEnabled && !pairUrl && !mintFailed) ||
    (minting && !pairUrl)

  const qr = React.useMemo(() => {
    const res = encode(targetUrl, { ecc: "M", border: 2 })
    const paths: string[] = []
    for (let y = 0; y < res.size; y++) {
      const row = res.data[y]
      for (let x = 0; x < res.size; x++) {
        if (row[x]) paths.push(`M${x},${y}h1v1h-1z`)
      }
    }
    return { size: res.size, d: paths.join("") }
  }, [targetUrl])

  const copyUrl = async () => {
    let ok = false
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(targetUrl)
        ok = true
      }
    } catch {
      ok = false
    }
    if (!ok) {
      ok = copyTextFallback(targetUrl)
    }
    if (ok) {
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1800)
    }
  }

  const handleRevoke = async () => {
    if (!isLocalHost || revoking) return
    setRevoking(true)
    setRevokeStatus("idle")
    try {
      const res = await fetch("/api/auth/rotate", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-Sensr-Requested": "1",
        },
        body: "{}",
      })
      if (res.ok) {
        setRevokeStatus("ok")
        await mintPairCode()
        window.setTimeout(() => setRevokeStatus("idle"), 3000)
      } else {
        setRevokeStatus("error")
        window.setTimeout(() => setRevokeStatus("idle"), 4000)
      }
    } catch {
      setRevokeStatus("error")
      window.setTimeout(() => setRevokeStatus("idle"), 4000)
    } finally {
      setRevoking(false)
    }
  }

  const description = !authEnabled
    ? "Scan on the same Wi-Fi network"
    : isLocalHost
      ? "One-time 5-minute pairing code — scan on the same Wi-Fi"
      : "Open QR on the host PC to pair additional devices"

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent className="sm:max-w-xs">
        <DialogHeader>
          <DialogTitle>Open on tablet or phone</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>

        <div className="flex flex-col items-center gap-3.5 pt-1">
          <div className="overflow-hidden rounded-2xl border bg-white p-3 shadow-sm">
            {loadingQr ? (
              <Skeleton className="size-48 rounded-lg bg-zinc-200" />
            ) : (
              <svg
                viewBox={`0 0 ${qr.size} ${qr.size}`}
                className="size-48"
                shapeRendering="crispEdges"
                role="img"
                aria-label={`QR code for ${shownUrl}`}
              >
                <rect width={qr.size} height={qr.size} fill="#ffffff" />
                <path d={qr.d} fill="#09090b" />
              </svg>
            )}
          </div>

          <div className="flex w-full items-center gap-1.5 rounded-lg border bg-muted/40 px-2.5 py-1.5">
            <span className="min-w-0 flex-1 truncate font-mono text-xs text-foreground">
              {loadingQr ? "Detecting LAN IP..." : shownUrl}
            </span>
            <Button
              variant="secondary"
              size="xs"
              className="shrink-0"
              disabled={loadingQr}
              onClick={() => void copyUrl()}
            >
              {copied ? (
                <>
                  <CheckIcon data-icon="inline-start" />
                  Copied
                </>
              ) : (
                <>
                  <CopyIcon data-icon="inline-start" />
                  Copy
                </>
              )}
            </Button>
          </div>

          {isLocalHost && authEnabled && (
            <div className="flex w-full items-center justify-between gap-2 pt-0.5">
              <Button
                variant="ghost"
                size="xs"
                disabled={minting || revoking}
                onClick={() => void mintPairCode()}
              >
                <RefreshCwIcon data-icon="inline-start" className={minting ? "animate-spin" : ""} />
                New code
              </Button>
              <Button
                variant="ghost"
                size="xs"
                className={
                  revokeStatus === "error"
                    ? "text-destructive hover:text-destructive"
                    : "text-muted-foreground hover:text-destructive"
                }
                disabled={revoking}
                onClick={() => void handleRevoke()}
              >
                <ShieldOffIcon data-icon="inline-start" />
                {revokeStatus === "ok"
                  ? "Devices revoked"
                  : revokeStatus === "error"
                    ? "Revoke failed"
                    : "Revoke devices"}
              </Button>
            </div>
          )}
        </div>
      </DialogContent>
    </Dialog>
  )
}
