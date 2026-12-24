/*
 * Card list for narrow screens. Card chrome, spacing and the coloured
 * up/down chevrons follow qui's TorrentCardsMobile (GPL-2.0-or-later); the
 * facts on the card are rqbit's.
 */

import { Badge } from "@/components/ui/badge"
import { Checkbox } from "@/components/ui/checkbox"
import { Progress } from "@/components/ui/progress"
import { STATE_LABEL, type DisplayState, type TorrentRow } from "@/lib/derive"
import { cn, formatBytes, formatDuration, formatSpeed, getRatioColor } from "@/lib/utils"
import { useVirtualizer } from "@tanstack/react-virtual"
import { ChevronDown, ChevronUp, Clock, Eye, Tag } from "lucide-react"
import { memo, useRef } from "react"

function badgeVariant(state: DisplayState): "default" | "secondary" | "destructive" | "outline" {
  switch (state) {
    case "downloading":
    case "seeding":
      return "default"
    case "paused":
    case "checking":
      return "secondary"
    case "error":
      return "destructive"
    default:
      return "outline"
  }
}

const Card = memo(function Card({
  torrent,
  isSelected,
  isChecked,
  selectionMode,
  compact,
  onOpen,
  onToggleChecked,
}: {
  torrent: TorrentRow
  isSelected: boolean
  isChecked: boolean
  selectionMode: boolean
  compact: boolean
  onOpen: (t: TorrentRow) => void
  onToggleChecked: (hash: string) => void
}) {
  return (
    <div
      className={cn(
        "bg-card rounded-lg border cursor-pointer transition-all relative overflow-hidden select-none",
        compact ? "p-2" : "p-4"
      )}
      onClick={() => (selectionMode ? onToggleChecked(torrent.infoHash) : onOpen(torrent))}
    >
      {(isSelected || isChecked) && (
        <div className="absolute inset-0 rounded-lg ring-2 ring-primary ring-inset pointer-events-none" />
      )}
      {selectionMode && (
        <div className="absolute right-2 top-1/2 z-10 -translate-y-1/2">
          <Checkbox
            checked={isChecked}
            onCheckedChange={() => onToggleChecked(torrent.infoHash)}
            className="h-5 w-5"
            onClick={(e) => e.stopPropagation()}
          />
        </div>
      )}

      <div className={cn("flex items-start gap-2", compact ? "mb-1" : "mb-3")}>
        <h3
          className={cn(
            "min-w-0 flex-1 font-medium leading-snug break-words",
            compact ? "text-xs line-clamp-1" : "text-sm line-clamp-2"
          )}
        >
          {torrent.name}
        </h3>
        {torrent.peekPieces > 0 && (
          <span className="flex flex-shrink-0 items-center gap-0.5 text-[10px] text-chart-2">
            <Eye className="h-3 w-3" />
            {torrent.peekPieces}
          </span>
        )}
        <Badge
          variant={badgeVariant(torrent.state)}
          className={cn(
            "flex-shrink-0",
            compact ? "h-4 px-1 py-0 text-[10px]" : "text-xs",
            torrent.state === "inactive" && "text-yellow-500 border-yellow-500/40 bg-yellow-500/10"
          )}
        >
          {STATE_LABEL[torrent.state]}
        </Badge>
      </div>

      {!compact && (
        <div className="mb-3">
          <div className="mb-1 flex items-center justify-between">
            <span className="text-xs text-muted-foreground">
              {formatBytes(torrent.downloaded)} / {formatBytes(torrent.size)}
            </span>
            <div className="flex items-center gap-2">
              {torrent.etaSeconds != null && torrent.state === "downloading" && (
                <div className="flex items-center gap-1">
                  <Clock className="h-3 w-3 text-muted-foreground" />
                  <span className="text-xs text-muted-foreground">
                    {formatDuration(torrent.etaSeconds)}
                  </span>
                </div>
              )}
              <span className="text-xs font-medium tabular-nums">
                {Math.round(torrent.progress * 100)}%
              </span>
            </div>
          </div>
          <Progress value={torrent.progress * 100} className="h-2" />
        </div>
      )}

      <div className={cn("flex items-center justify-between gap-2 text-xs", compact && "text-[10px]")}>
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex items-center gap-1">
            <span className="text-muted-foreground">Ratio</span>
            <span className="font-medium tabular-nums" style={{ color: getRatioColor(torrent.ratio) }}>
              {torrent.ratio.toFixed(2)}
            </span>
          </div>
          {torrent.downloadSpeed > 0 && (
            <div className="flex items-center gap-1">
              <ChevronDown className="h-3 w-3 [color:var(--chart-2)]" />
              <span className="font-medium tabular-nums">{formatSpeed(torrent.downloadSpeed)}</span>
            </div>
          )}
          {torrent.uploadSpeed > 0 && (
            <div className="flex items-center gap-1">
              <ChevronUp className="h-3 w-3 [color:var(--chart-3)]" />
              <span className="font-medium tabular-nums">{formatSpeed(torrent.uploadSpeed)}</span>
            </div>
          )}
        </div>
        <div className="flex flex-shrink-0 items-center gap-2 text-muted-foreground">
          {compact && <span className="tabular-nums">{Math.round(torrent.progress * 100)}%</span>}
          {torrent.tags.length > 0 && (
            <span className="flex min-w-0 items-center gap-1">
              <Tag className="h-3 w-3 flex-shrink-0" />
              <span className="truncate max-w-24">{torrent.tags.join(", ")}</span>
            </span>
          )}
        </div>
      </div>
    </div>
  )
})

export function TorrentCards({
  rows,
  selectedHash,
  checked,
  selectionMode,
  compact,
  onOpen,
  onToggleChecked,
  isLoading,
}: {
  rows: TorrentRow[]
  selectedHash: string | null
  checked: Set<string>
  selectionMode: boolean
  compact: boolean
  onOpen: (t: TorrentRow) => void
  onToggleChecked: (hash: string) => void
  isLoading: boolean
}) {
  const scrollRef = useRef<HTMLDivElement>(null)
  // Card height varies with how far the name wraps, so measure rather than
  // estimate — a fixed size leaves visible gaps and overlaps as you scroll.
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => (compact ? 62 : 138),
    measureElement: (el) => el.getBoundingClientRect().height,
    overscan: 6,
  })

  if (rows.length === 0) {
    return (
      <div className="flex h-full items-center justify-center px-6 text-center text-sm text-muted-foreground">
        {isLoading ? "Loading torrents…" : "No torrents match these filters."}
      </div>
    )
  }

  return (
    <div ref={scrollRef} className="h-full overflow-auto overscroll-contain px-3 pb-3">
      <div style={{ height: `${virtualizer.getTotalSize()}px`, position: "relative" }}>
        {virtualizer.getVirtualItems().map((v) => {
          const torrent = rows[v.index]
          return (
            <div
              key={torrent.infoHash}
              data-index={v.index}
              ref={virtualizer.measureElement}
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                width: "100%",
                transform: `translateY(${v.start}px)`,
                paddingBottom: compact ? 6 : 10,
              }}
            >
              <Card
                torrent={torrent}
                isSelected={torrent.infoHash === selectedHash}
                isChecked={checked.has(torrent.infoHash)}
                selectionMode={selectionMode}
                compact={compact}
                onOpen={onOpen}
                onToggleChecked={onToggleChecked}
              />
            </div>
          )
        })}
      </div>
    </div>
  )
}
