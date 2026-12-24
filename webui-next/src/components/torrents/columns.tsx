/*
 * Column set and cell presentation follow qui's TorrentTableColumns
 * (GPL-2.0-or-later) — same Progress+percent pairing, same Badge status cell,
 * same tabular-nums numerics, same sizes.
 *
 * There are 20 columns here against qui's 35. The 15 that are missing are the
 * ones rqbit has no answer for (availability, popularity, priority, category,
 * seen_complete, per-torrent limits, session counters, ...). They are absent
 * rather than blank on purpose: a column that is always "—" is worse than no
 * column, because it reads as a bug in the client instead of an absence in the
 * engine.
 */

import { Badge } from "@/components/ui/badge"
import { Progress } from "@/components/ui/progress"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { STATE_LABEL, type DisplayState, type TorrentRow } from "@/lib/derive"
import { isMachineTag, parseTag } from "@/lib/tags"
import { cn, formatBytes, formatDuration, formatSpeed, getRatioColor } from "@/lib/utils"
import type { ColumnDef } from "@tanstack/react-table"
import { Eye } from "lucide-react"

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

function badgeClass(state: DisplayState): string {
  if (state === "inactive") return "text-yellow-500 border-yellow-500/40 bg-yellow-500/10"
  if (state === "idle") return "text-muted-foreground"
  return ""
}

const num = "text-xs tabular-nums"

/**
 * Tags in a fixed-height row.
 *
 * `flex-wrap` was wrong here: a torrent carrying three tags wrapped to three
 * lines inside a 40px row and spilled over its neighbours. Rows in a virtualized
 * table are absolutely positioned at a fixed height, so anything taller than the
 * row does not push the layout — it overlaps the next one.
 *
 * So: one line, never wrapping, and a count for whatever does not fit. The full
 * list stays reachable through the title attribute and the details panel.
 */
function TagsCell({ tags }: { tags: string[] }) {
  if (tags.length === 0) return <span className="text-xs text-muted-foreground">—</span>

  const SHOWN = 2
  const shown = tags.slice(0, SHOWN)
  const rest = tags.length - shown.length

  return (
    <div className="flex min-w-0 items-center gap-1 overflow-hidden" title={tags.join(", ")}>
      {shown.map((t) => {
        const parsed = parseTag(t)
        const machine = isMachineTag(t)
        return (
          <Badge
            key={t}
            variant={machine ? "outline" : "secondary"}
            className={cn(
              "min-w-0 shrink whitespace-nowrap px-1.5 py-0 text-[11px]",
              machine && "font-mono opacity-70"
            )}
          >
            <span className="block truncate">
              {machine ? `${parsed.namespace}:${parsed.display}` : parsed.display}
            </span>
          </Badge>
        )
      })}
      {rest > 0 && (
        <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground">+{rest}</span>
      )}
    </div>
  )
}

export const torrentColumns: ColumnDef<TorrentRow>[] = [
  {
    accessorKey: "name",
    header: "Name",
    size: 420,
    cell: ({ row }) => (
      <div className="flex min-w-0 items-center gap-2">
        <span className="truncate text-sm" title={row.original.name}>
          {row.original.name}
        </span>
        {row.original.peekPieces > 0 && (
          <Tooltip>
            <TooltipTrigger asChild>
              <span className="flex items-center gap-1 shrink-0 text-[11px] text-chart-2">
                <Eye className="h-3.5 w-3.5" />
                {row.original.peekPieces}
              </span>
            </TooltipTrigger>
            <TooltipContent className="max-w-xs text-xs">
              {row.original.peekPieces} piece(s) have an outstanding sparse read. Peeked bytes are
              never counted as downloaded, so peers can be active on a finished torrent.
            </TooltipContent>
          </Tooltip>
        )}
      </div>
    ),
  },
  {
    accessorKey: "state",
    header: "Status",
    size: 130,
    cell: ({ row }) => {
      const s = row.original.state
      return (
        <Badge variant={badgeVariant(s)} className={cn("text-xs", badgeClass(s))}>
          {STATE_LABEL[s]}
        </Badge>
      )
    },
  },
  {
    accessorKey: "progress",
    header: "Progress",
    size: 130,
    cell: ({ row }) => (
      <div className="flex items-center gap-2">
        <Progress value={row.original.progress * 100} className="w-20" />
        <span className="text-xs text-muted-foreground tabular-nums">
          {row.original.progress >= 0.99 && row.original.progress < 1
            ? (Math.floor(row.original.progress * 1000) / 10).toFixed(1)
            : Math.round(row.original.progress * 100)}
          %
        </span>
      </div>
    ),
  },
  {
    accessorKey: "size",
    header: "Size",
    size: 100,
    cell: ({ row }) => <span className={num}>{formatBytes(row.original.size)}</span>,
  },
  {
    accessorKey: "selectedSize",
    header: "Selected",
    size: 100,
    cell: ({ row }) => (
      <span className={cn(num, row.original.nothingSelected && "text-yellow-500")}>
        {row.original.nothingSelected ? "nothing" : formatBytes(row.original.selectedSize)}
      </span>
    ),
  },
  {
    accessorKey: "downloaded",
    header: "Downloaded",
    size: 110,
    cell: ({ row }) => <span className={num}>{formatBytes(row.original.downloaded)}</span>,
  },
  {
    accessorKey: "uploaded",
    header: "Uploaded",
    size: 110,
    cell: ({ row }) => <span className={num}>{formatBytes(row.original.uploaded)}</span>,
  },
  {
    accessorKey: "downloadSpeed",
    header: "Down",
    size: 100,
    cell: ({ row }) => <span className={num}>{formatSpeed(row.original.downloadSpeed)}</span>,
  },
  {
    accessorKey: "uploadSpeed",
    header: "Up",
    size: 100,
    cell: ({ row }) => <span className={num}>{formatSpeed(row.original.uploadSpeed)}</span>,
  },
  {
    accessorKey: "ratio",
    header: "Ratio",
    size: 80,
    cell: ({ row }) => (
      <span className={num} style={{ color: getRatioColor(row.original.ratio) }}>
        {row.original.ratio.toFixed(2)}
      </span>
    ),
  },
  {
    accessorKey: "etaSeconds",
    header: "ETA",
    size: 90,
    cell: ({ row }) => (
      <span className={cn(num, "text-muted-foreground")}>
        {row.original.etaSeconds == null ? "∞" : formatDuration(row.original.etaSeconds)}
      </span>
    ),
  },
  {
    accessorKey: "peersLive",
    header: "Peers",
    size: 90,
    cell: ({ row }) => (
      <Tooltip>
        <TooltipTrigger asChild>
          <span className={num}>
            {row.original.peersLive}
            <span className="text-muted-foreground"> / {row.original.peersSeen}</span>
          </span>
        </TooltipTrigger>
        <TooltipContent className="text-xs">
          live / seen. rqbit does not classify peers as seeds vs leeches, so there is no
          seed-count column.
        </TooltipContent>
      </Tooltip>
    ),
  },
  {
    accessorKey: "totalPieces",
    header: "Pieces",
    size: 90,
    cell: ({ row }) => <span className={cn(num, "text-muted-foreground")}>{row.original.totalPieces}</span>,
  },
  {
    accessorKey: "tags",
    header: "Tags",
    size: 160,
    cell: ({ row }) => <TagsCell tags={row.original.tags} />,
  },
  {
    accessorKey: "finishedAt",
    header: "Completed",
    size: 150,
    cell: ({ row }) => (
      <span className={cn(num, "text-muted-foreground")}>
        {row.original.finishedAt ? new Date(row.original.finishedAt * 1000).toLocaleString() : "—"}
      </span>
    ),
  },
  {
    accessorKey: "outputFolder",
    header: "Output folder",
    size: 320,
    cell: ({ row }) => (
      <span className="truncate font-mono text-xs text-muted-foreground" title={row.original.outputFolder}>
        {row.original.outputFolder}
      </span>
    ),
  },
  {
    accessorKey: "infoHash",
    header: "Info hash",
    size: 300,
    cell: ({ row }) => (
      <span className="truncate font-mono text-xs text-muted-foreground">{row.original.infoHash}</span>
    ),
  },
]

export const DEFAULT_VISIBLE_COLUMNS: Record<string, boolean> = {
  name: true,
  state: true,
  progress: true,
  size: true,
  selectedSize: false,
  downloaded: false,
  uploaded: true,
  downloadSpeed: true,
  uploadSpeed: true,
  ratio: true,
  etaSeconds: true,
  peersLive: true,
  totalPieces: false,
  tags: true,
  finishedAt: false,
  outputFolder: false,
  infoHash: false,
}

export const DEFAULT_COLUMN_ORDER = torrentColumns.map(
  (c) => ("accessorKey" in c ? String(c.accessorKey) : String(c.id))
)
