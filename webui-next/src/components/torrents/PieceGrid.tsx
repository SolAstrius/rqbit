/*
 * The piece map, as a grid.
 *
 * Prior art, checked rather than assumed:
 *   - Transmission Qt has no piece view at all. Its Details dialog shows
 *     "Availability" as a single percentage label; per-file progress lives in
 *     the Files tab.
 *   - qBittorrent draws one horizontal bar (`DownloadedPiecesBar`).
 *   - uTorrent draws a grid of blocks, and carries TWO meanings: what you have,
 *     and how available each piece is in the swarm.
 *
 * The second is the one that makes it diagnostic rather than decorative. A grey
 * cell means "missing"; a grey cell nobody in the swarm has means "this torrent
 * is never going to finish", and only the availability plane can tell them
 * apart. Both planes come from rqbit (`?fill=true&availability=true`).
 *
 * A bar cannot show either: at 3000 pieces across 800px a piece is a quarter of
 * a pixel, so everything collapses into runs. A grid gives each piece an actual
 * cell until there are more pieces than cells, and only then aggregates — and
 * says so.
 */

import { Badge } from "@/components/ui/badge"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { api, bitGet } from "@/lib/api"
import type { TorrentDetails } from "@/lib/types"
import { cn, formatBytes } from "@/lib/utils"
import { useQuery } from "@tanstack/react-query"
import { useEffect, useMemo, useRef, useState } from "react"

const HAVE = "#22c55e"
const PARTIAL = "#eab308"
const WANTED = "#374151"
const UNWANTED = "#1f2937"
const GRID_BG = "#0b0f14"

// Availability ramp, after uTorrent's: red where nothing in the swarm has it,
// then light-to-dark blue as it gets commoner.
const AVAIL_NONE = "#ef4444"
const AVAIL_RAMP = ["#bfdbfe", "#93c5fd", "#60a5fa", "#3b82f6", "#2563eb", "#1d4ed8"]

const CELL = 9
const GAP = 1

/**
 * Recover the piece length from the two numbers the API does give.
 *
 * `total_pieces = ceil(total_size / piece_length)` and piece lengths are powers
 * of two, so exactly one power of two satisfies it. Returns null rather than
 * guessing when none does — a wrong piece length would put file boundaries in
 * the wrong place, which is worse than not drawing them.
 */
export function derivePieceLength(totalSize: number, totalPieces: number): number | null {
  if (totalSize <= 0 || totalPieces <= 0) return null
  for (let exp = 14; exp <= 30; exp++) {
    const p = 2 ** exp
    if (Math.ceil(totalSize / p) === totalPieces) return p
  }
  return null
}

type Mode = "progress" | "availability"

export function PieceGrid({
  id,
  details,
  className,
}: {
  id: number | string
  details?: TorrentDetails
  className?: string
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const wrapRef = useRef<HTMLDivElement>(null)
  const [mode, setMode] = useState<Mode>("progress")
  const [fileId, setFileId] = useState<string>("all")
  const [width, setWidth] = useState(0)
  const [hover, setHover] = useState<string | null>(null)

  const { data, error } = useQuery({
    queryKey: ["piece-map", id],
    queryFn: () => api.pieceMap(id),
    refetchInterval: 2000,
  })

  useEffect(() => {
    const el = wrapRef.current
    if (!el) return
    const ro = new ResizeObserver(() => setWidth(el.clientWidth))
    ro.observe(el)
    setWidth(el.clientWidth)
    return () => ro.disconnect()
  }, [])

  const files = details?.files ?? []
  const totalSize = useMemo(() => files.reduce((a, f) => a + f.length, 0), [files])
  const pieceLength = useMemo(
    () => derivePieceLength(totalSize, details?.total_pieces ?? 0),
    [totalSize, details?.total_pieces]
  )

  // Which pieces belong to the selected file. Requires the piece length; without
  // it the selector is disabled rather than pointing at the wrong pieces.
  const range = useMemo(() => {
    if (fileId === "all" || !pieceLength || !data) return { from: 0, to: data?.len ?? 0 }
    const idx = Number(fileId)
    let offset = 0
    for (let i = 0; i < idx; i++) offset += files[i]?.length ?? 0
    const f = files[idx]
    if (!f) return { from: 0, to: data.len }
    return {
      from: Math.floor(offset / pieceLength),
      to: Math.min(data.len, Math.ceil((offset + f.length) / pieceLength)),
    }
  }, [fileId, pieceLength, files, data])

  const layout = useMemo(() => {
    const count = Math.max(0, range.to - range.from)
    if (!width || count === 0) return null
    const cols = Math.max(1, Math.floor((width + GAP) / (CELL + GAP)))
    // Beyond this many rows the grid stops being scannable and starts being a
    // texture; aggregate instead, and say how much each cell stands for.
    const maxRows = 24
    const perCell = Math.max(1, Math.ceil(count / (cols * maxRows)))
    const cells = Math.ceil(count / perCell)
    const rows = Math.ceil(cells / cols)
    return { cols, rows, perCell, cells, count }
  }, [width, range])

  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas || !data || !layout) return
    const ctx = canvas.getContext("2d")
    if (!ctx) return

    const { cols, rows, perCell, cells } = layout
    const cssW = width
    const cssH = rows * (CELL + GAP) - GAP
    const dpr = window.devicePixelRatio || 1
    canvas.width = Math.max(1, Math.floor(cssW * dpr))
    canvas.height = Math.max(1, Math.floor(cssH * dpr))
    canvas.style.height = `${cssH}px`
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.fillStyle = GRID_BG
    ctx.fillRect(0, 0, cssW, cssH)

    const avail = data.availability
    const fill = data.fill

    for (let c = 0; c < cells; c++) {
      const x = (c % cols) * (CELL + GAP)
      const y = Math.floor(c / cols) * (CELL + GAP)
      const from = range.from + c * perCell
      const to = Math.min(range.to, from + perCell)

      if (mode === "availability") {
        if (!avail) continue
        // Aggregate by the WORST piece in the cell: a cell is only as reachable
        // as its rarest piece, and the rare one is the news.
        let min = 255
        for (let i = from; i < to; i++) min = Math.min(min, avail[i] ?? 0)
        ctx.fillStyle =
          min === 0 ? AVAIL_NONE : AVAIL_RAMP[Math.min(AVAIL_RAMP.length - 1, Math.floor(Math.log2(min + 1)))]
        ctx.fillRect(x, y, CELL, CELL)
        continue
      }

      // Progress mode. Highest-priority state in the cell wins, so a single
      // in-progress piece stays visible inside an aggregated cell.
      let sawHave = false
      let sawPartial = false
      let sawWanted = false
      let partialFill = 0
      for (let i = from; i < to; i++) {
        if (bitGet(data.partial, i)) {
          sawPartial = true
          partialFill = Math.max(partialFill, fill ? fill[i] / 255 : 0.5)
        } else if (bitGet(data.have, i)) sawHave = true
        else if (bitGet(data.selected, i)) sawWanted = true
      }

      if (sawPartial) {
        // uTorrent's touch: an in-progress piece is drawn part-full, so you can
        // see how far along it is rather than just that it started.
        ctx.fillStyle = WANTED
        ctx.fillRect(x, y, CELL, CELL)
        const h = Math.max(1, Math.round(CELL * partialFill))
        ctx.fillStyle = PARTIAL
        ctx.fillRect(x, y + (CELL - h), CELL, h)
      } else {
        ctx.fillStyle = sawHave ? HAVE : sawWanted ? WANTED : UNWANTED
        ctx.fillRect(x, y, CELL, CELL)
      }
    }
  }, [data, layout, width, mode, range])

  if (error) {
    return <p className="text-xs text-muted-foreground">Piece map unavailable: {(error as Error).message}</p>
  }

  const onMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!data || !layout) return
    const rect = e.currentTarget.getBoundingClientRect()
    const col = Math.floor((e.clientX - rect.left) / (CELL + GAP))
    const row = Math.floor((e.clientY - rect.top) / (CELL + GAP))
    const cell = row * layout.cols + col
    if (col < 0 || col >= layout.cols || cell < 0 || cell >= layout.cells) return setHover(null)
    const from = range.from + cell * layout.perCell
    const to = Math.min(range.to, from + layout.perCell)
    const label = layout.perCell === 1 ? `piece ${from}` : `pieces ${from}–${to - 1}`
    const a = data.availability?.[from]
    const f = data.fill?.[from]
    const parts = [label]
    if (f !== undefined) parts.push(f === 255 ? "have" : f === 0 ? "missing" : `${Math.round((f / 255) * 100)}% of piece`)
    if (a !== undefined) parts.push(a === 0 ? "no connected peer has it" : `${a} peer${a === 1 ? "" : "s"} have it`)
    setHover(parts.join(" · "))
  }

  const legend =
    mode === "progress"
      ? [
          { color: HAVE, label: "Have", hint: "verified on disk" },
          { color: PARTIAL, label: "In progress", hint: "part-filled by how much of the piece has arrived" },
          { color: WANTED, label: "Wanted", hint: "selected, still missing" },
          { color: UNWANTED, label: "Not selected", hint: "not selected and not touched" },
        ]
      : [
          { color: AVAIL_NONE, label: "Nobody has it", hint: "no connected peer advertises this piece" },
          { color: AVAIL_RAMP[0], label: "Rare", hint: "few peers" },
          { color: AVAIL_RAMP[AVAIL_RAMP.length - 1], label: "Common", hint: "many peers" },
        ]

  return (
    <div className={cn("space-y-2", className)}>
      <div className="flex flex-wrap items-center gap-2">
        <Tabs value={mode} onValueChange={(v) => setMode(v as Mode)}>
          <TabsList>
            <TabsTrigger value="progress">Progress</TabsTrigger>
            <TabsTrigger value="availability" disabled={!data?.availability}>
              Availability
            </TabsTrigger>
          </TabsList>
        </Tabs>

        {files.length > 1 && (
          <Select value={fileId} onValueChange={setFileId} disabled={!pieceLength}>
            <SelectTrigger className="h-8 w-64 min-w-0 text-xs [&>span]:block [&>span]:truncate">
              <SelectValue />
            </SelectTrigger>
            <SelectContent className="max-h-72 max-w-[min(90vw,40rem)]">
              <SelectItem value="all">All files</SelectItem>
              {files.map((f, i) => (
                <SelectItem key={i} value={String(i)}>
                  <span className="block truncate">
                    {f.name} · {formatBytes(f.length)}
                  </span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}

        {!data?.availability && (
          <Badge variant="outline" className="text-[11px] text-muted-foreground">
            availability needs a live torrent
          </Badge>
        )}
      </div>

      <div ref={wrapRef} className="w-full">
        <canvas
          ref={canvasRef}
          className="w-full rounded border"
          onMouseMove={onMove}
          onMouseLeave={() => setHover(null)}
          aria-label="Piece map"
        />
      </div>

      <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
        {legend.map((item) => (
          <span key={item.label} className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
            <span className="h-2.5 w-2.5 shrink-0 rounded-[2px]" style={{ backgroundColor: item.color }} />
            <span className="text-foreground">{item.label}</span>
            <span className="opacity-70">— {item.hint}</span>
          </span>
        ))}
      </div>

      <p className="text-[11px] tabular-nums text-muted-foreground">
        {hover ??
          (layout
            ? `${layout.count} pieces${layout.perCell > 1 ? `, ${layout.perCell} per cell` : ""}${
                pieceLength ? ` · ${formatBytes(pieceLength)} each` : ""
              }`
            : "…")}
      </p>
    </div>
  )
}
