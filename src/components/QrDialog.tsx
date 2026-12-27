import * as React from "react"
import { CheckIcon, CopyIcon } from "lucide-react"
import { encode } from "uqr"

import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"

interface QrDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  url: string
  pairUrl?: string
}

export function QrDialog({ open, onOpenChange, url, pairUrl }: QrDialogProps) {
  const [copied, setCopied] = React.useState(false)
  const targetUrl = pairUrl || url || window.location.origin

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
    try {
      await navigator.clipboard.writeText(targetUrl)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1800)
    } catch {
      // ignore clipboard errors on insecure HTTP
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-xs">
        <DialogHeader>
          <DialogTitle>Open on tablet or phone</DialogTitle>
          <DialogDescription>
            {pairUrl
              ? "Scan on the same Wi-Fi — pairs automatically"
              : "Scan on the same Wi-Fi network"}
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-col items-center gap-3.5 pt-1">
          <div className="overflow-hidden rounded-2xl border bg-white p-3 shadow-sm">
            <svg
              viewBox={`0 0 ${qr.size} ${qr.size}`}
              className="size-48"
              shapeRendering="crispEdges"
              role="img"
              aria-label={`QR code for ${url}`}
            >
              <rect width={qr.size} height={qr.size} fill="#ffffff" />
              <path d={qr.d} fill="#09090b" />
            </svg>
          </div>

          <div className="flex w-full items-center gap-1.5 rounded-lg border bg-muted/40 px-2.5 py-1.5">
            <span className="min-w-0 flex-1 truncate font-mono text-xs text-foreground">
              {url}
            </span>
            <Button
              variant="secondary"
              size="xs"
              className="shrink-0"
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
        </div>
      </DialogContent>
    </Dialog>
  )
}
