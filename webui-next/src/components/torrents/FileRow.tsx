/*
 * One file inside a torrent: include/exclude, and — for media — a play button.
 * Shared by the vertical and horizontal details panes so streaming is reachable
 * from every layout.
 */

import { Button } from "@/components/ui/button"
import { Checkbox } from "@/components/ui/checkbox"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { mediaKind } from "@/lib/media"
import type { TorrentFile } from "@/lib/types"
import { cn, formatBytes } from "@/lib/utils"
import { Play } from "lucide-react"

export function FileRow({
  file,
  index,
  progressBytes,
  disabled,
  onToggle,
  onPlay,
}: {
  file: TorrentFile
  index: number
  /** Bytes of this file already on disk, when the torrent's stats carry it. */
  progressBytes?: number
  disabled: boolean
  onToggle: (index: number) => void
  onPlay: (index: number) => void
}) {
  const kind = mediaKind(file.name)
  const pct =
    progressBytes !== undefined && file.length > 0
      ? Math.min(100, Math.round((progressBytes / file.length) * 100))
      : null

  return (
    <div className="grid grid-cols-[auto_minmax(0,1fr)_auto_auto] items-center gap-2 rounded px-2 py-1.5 hover:bg-muted">
      <Checkbox checked={file.included} onCheckedChange={() => onToggle(index)} disabled={disabled} />
      <label
        className={cn(
          "min-w-0 cursor-pointer truncate text-xs",
          !file.included && "text-muted-foreground line-through"
        )}
        title={file.name}
        onClick={() => onToggle(index)}
      >
        {file.name}
      </label>
      <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground">
        {pct !== null && pct < 100 ? `${pct}% · ` : ""}
        {formatBytes(file.length)}
      </span>
      {kind ? (
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6 shrink-0"
              onClick={() => onPlay(index)}
              aria-label={`Play ${file.name}`}
            >
              <Play className="h-3.5 w-3.5" />
            </Button>
          </TooltipTrigger>
          <TooltipContent className="max-w-xs text-xs">
            Stream it now. rqbit follows the read head, so seeking into a part that has not been
            downloaded fetches that part next — the torrent does not have to finish first.
          </TooltipContent>
        </Tooltip>
      ) : (
        <span className="w-6" />
      )}
    </div>
  )
}
