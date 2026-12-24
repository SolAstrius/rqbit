/*
 * Play a file out of a torrent that is still downloading.
 *
 * `GET /torrents/{id}/stream/{file_id}` serves HTTP ranges and moves the
 * piece picker to follow the read head, so seeking into an undownloaded part
 * fetches that part next rather than failing. No other client in this stack can
 * do that, and qBittorrent's API has no equivalent to model it on.
 */

import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { api } from "@/lib/api"
import { isRiskyContainer, mediaKind } from "@/lib/media"
import { copyText, formatBytes } from "@/lib/utils"
import { AlertTriangle, Copy, ExternalLink } from "lucide-react"
import { useState } from "react"
import { toast } from "sonner"

export interface StreamTarget {
  torrentId: string
  fileId: number
  name: string
  length: number
}

export function StreamDialog({
  target,
  onClose,
}: {
  target: StreamTarget | null
  onClose: () => void
}) {
  const [failed, setFailed] = useState(false)
  const open = target !== null
  if (!target) return null

  const kind = mediaKind(target.name)
  // Absolute, so the copied URL is usable from a player on another machine.
  const relative = api.streamUrl(target.torrentId, target.fileId, target.name)
  const url = new URL(relative, window.location.href).toString()

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          setFailed(false)
          onClose()
        }
      }}
    >
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader className="min-w-0">
          <DialogTitle>Play while downloading</DialogTitle>
          <DialogDescription className="truncate">
            {target.name} · {formatBytes(target.length)}
          </DialogDescription>
        </DialogHeader>

        {kind && !failed ? (
          kind === "video" ? (
            <video
              src={url}
              controls
              autoPlay
              className="max-h-[60vh] w-full rounded-md bg-black"
              onError={() => setFailed(true)}
            />
          ) : (
            <audio src={url} controls autoPlay className="w-full" onError={() => setFailed(true)} />
          )
        ) : (
          <div className="flex flex-col items-center gap-2 rounded-md border bg-muted/30 p-6 text-center">
            <AlertTriangle className="h-5 w-5 text-yellow-500" />
            <p className="max-w-md text-xs text-muted-foreground">
              {failed
                ? "The browser could not decode this file — most often an HEVC or AC3 track inside a container it otherwise supports. The stream itself is fine; open it in a real player."
                : "Not a media file the browser will play. The stream URL still works in any player that speaks HTTP ranges."}
            </p>
          </div>
        )}

        {kind && !failed && isRiskyContainer(target.name) && (
          <p className="text-[11px] text-muted-foreground">
            Matroska playback depends on the codecs inside. If this stays black, the stream is
            still fine — open the URL below in IINA or VLC.
          </p>
        )}

        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            className="h-8 gap-1.5 text-xs"
            onClick={() => {
              void copyText(url)
              toast.success("Stream URL copied")
            }}
          >
            <Copy className="h-3.5 w-3.5" /> Copy stream URL
          </Button>
          <Button variant="outline" size="sm" className="h-8 gap-1.5 text-xs" asChild>
            <a href={url} target="_blank" rel="noreferrer">
              <ExternalLink className="h-3.5 w-3.5" /> Open directly
            </a>
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
