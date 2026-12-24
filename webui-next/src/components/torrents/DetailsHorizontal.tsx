/*
 * The details pane for a foldable's bottom half.
 *
 * Laid out for a wide, short box rather than a tall, narrow one: the stat
 * groups sit side by side in a 2/4-column grid under uppercase group headings,
 * following qui's GeneralTabHorizontal (GPL-2.0-or-later). The vertical
 * DetailsPanel puts the same numbers in one column, which would need ~700px of
 * height it does not have here.
 */

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Progress } from "@/components/ui/progress"
import { ScrollArea } from "@/components/ui/scroll-area"
import { Separator } from "@/components/ui/separator"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { api } from "@/lib/api"
import { STATE_LABEL, type TorrentRow } from "@/lib/derive"
import { copyText, formatBytes, formatDuration, formatSpeed, getRatioColor } from "@/lib/utils"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Copy, Download, Eye, ListMusic, X } from "lucide-react"
import { useMemo } from "react"
import { toast } from "sonner"
import { FileRow } from "./FileRow"
import { PieceGrid } from "./PieceGrid"

function Group({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="space-y-1">
      <h4 className="mb-1.5 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
        {title}
      </h4>
      {children}
    </div>
  )
}

function Stat({
  label,
  value,
  style,
}: {
  label: string
  value: React.ReactNode
  style?: React.CSSProperties
}) {
  return (
    <div className="flex items-baseline justify-between gap-3">
      <span className="text-xs text-muted-foreground">{label}</span>
      <span className="truncate text-xs tabular-nums" style={style}>
        {value}
      </span>
    </div>
  )
}

export function DetailsHorizontal({
  torrent,
  onClose,
  onPeek,
  onPlay,
}: {
  torrent: TorrentRow
  onClose: () => void
  onPeek: () => void
  onPlay: (fileId: number) => void
}) {
  const queryClient = useQueryClient()

  const { data: details } = useQuery({
    queryKey: ["torrent-details", torrent.infoHash],
    queryFn: () => api.torrentDetails(torrent.infoHash),
  })

  const { data: stats } = useQuery({
    queryKey: ["torrent-stats", torrent.infoHash],
    queryFn: () => api.torrentStats(torrent.infoHash),
    refetchInterval: 3000,
  })
  const fileProgress = stats?.file_progress ?? []

  const { data: peers } = useQuery({
    queryKey: ["peer-stats", torrent.infoHash],
    queryFn: () => api.peerStats(torrent.infoHash, "live"),
    refetchInterval: 3000,
  })

  const updateOnlyFiles = useMutation({
    mutationFn: (only: number[]) => api.updateOnlyFiles(torrent.infoHash, only),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["torrent-details", torrent.infoHash] })
      queryClient.invalidateQueries({ queryKey: ["torrents"] })
    },
    onError: (e: Error) => toast.error(`Could not change file selection: ${e.message}`),
  })

  const files = details?.files ?? []
  const includedIndices = useMemo(
    () => files.map((f, i) => (f.included ? i : -1)).filter((i) => i >= 0),
    [files]
  )
  const peerEntries = useMemo(
    () => Object.entries(peers?.peers ?? {}).sort(([a], [b]) => a.localeCompare(b)),
    [peers]
  )

  const toggleFile = (index: number) => {
    const next = includedIndices.includes(index)
      ? includedIndices.filter((i) => i !== index)
      : [...includedIndices, index].sort((a, b) => a - b)
    updateOnlyFiles.mutate(next)
  }

  return (
    <div className="flex h-full flex-col border-t bg-background">
      <div className="flex items-center gap-3 border-b px-3 py-2">
        <Badge variant="outline" className="flex-shrink-0 text-[11px]">
          {STATE_LABEL[torrent.state]}
        </Badge>
        <h3 className="min-w-0 flex-1 truncate text-sm font-semibold" title={torrent.name}>
          {torrent.name}
        </h3>
        <Progress value={torrent.progress * 100} className="hidden w-32 flex-shrink-0 sm:block" />
        <span className="flex-shrink-0 text-xs tabular-nums text-muted-foreground">
          {Math.round(torrent.progress * 100)}%
        </span>
        <div className="flex flex-shrink-0 items-center gap-1">
          <Button size="sm" variant="outline" className="h-7 gap-1.5 text-xs" onClick={onPeek}>
            <Eye className="h-3.5 w-3.5" /> Inspect
          </Button>
          <Button size="sm" variant="ghost" className="h-7 w-7 p-0" asChild>
            <a href={api.playlistUrl(torrent.infoHash)} target="_blank" rel="noreferrer" title="Playlist">
              <ListMusic className="h-3.5 w-3.5" />
            </a>
          </Button>
          <Button size="sm" variant="ghost" className="h-7 w-7 p-0" asChild>
            <a href={api.metadataUrl(torrent.infoHash)} title="Download .torrent">
              <Download className="h-3.5 w-3.5" />
            </a>
          </Button>
          <Button variant="ghost" size="icon" className="h-7 w-7" onClick={onClose}>
            <X className="h-4 w-4" />
          </Button>
        </div>
      </div>

      <Tabs defaultValue="general" className="flex min-h-0 flex-1 flex-col">
        <div className="px-3 pt-2">
          <TabsList>
            <TabsTrigger value="general">General</TabsTrigger>
            <TabsTrigger value="files">Files</TabsTrigger>
            <TabsTrigger value="peers">Peers</TabsTrigger>
            <TabsTrigger value="pieces">Pieces</TabsTrigger>
          </TabsList>
        </div>

        <TabsContent value="general" className="min-h-0 flex-1">
          <ScrollArea className="h-full">
            <div className="space-y-3 p-3">
              <div className="flex items-start gap-2">
                <span className="shrink-0 whitespace-nowrap text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                  Info hash
                </span>
                <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">
                  {torrent.infoHash}
                </span>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-5 w-5 shrink-0"
                  onClick={() => {
                    void copyText(torrent.infoHash)
                    toast.success("Info hash copied")
                  }}
                >
                  <Copy className="h-4 w-4" />
                </Button>
              </div>
              <div className="flex items-start gap-2">
                <span className="shrink-0 whitespace-nowrap text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                  Output folder
                </span>
                <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">
                  {torrent.outputFolder}
                </span>
              </div>

              <Separator className="opacity-30" />

              <div className="grid grid-cols-2 gap-x-6 gap-y-4 md:grid-cols-4 md:gap-y-0">
                <Group title="Transfer">
                  <Stat label="Size" value={formatBytes(torrent.size)} />
                  <Stat
                    label="Selected"
                    value={torrent.nothingSelected ? "nothing" : formatBytes(torrent.selectedSize)}
                  />
                  <Stat label="Downloaded" value={formatBytes(torrent.downloaded)} />
                  <Stat label="Uploaded" value={formatBytes(torrent.uploaded)} />
                  <Stat
                    label="Ratio"
                    value={torrent.ratio.toFixed(3)}
                    style={{ color: getRatioColor(torrent.ratio) }}
                  />
                </Group>

                <Group title="Speed">
                  <Stat label="Download" value={formatSpeed(torrent.downloadSpeed)} />
                  <Stat label="Upload" value={formatSpeed(torrent.uploadSpeed)} />
                  <Stat
                    label="ETA"
                    value={torrent.etaSeconds == null ? "∞" : formatDuration(torrent.etaSeconds)}
                  />
                </Group>

                <Group title="Swarm">
                  <Stat label="Peers live" value={torrent.peersLive} />
                  <Stat label="Peers seen" value={torrent.peersSeen} />
                  <Stat label="Peers queued" value={torrent.peersQueued} />
                </Group>

                <Group title="Pieces">
                  <Stat label="Total" value={torrent.totalPieces} />
                  <Stat label="Peeking" value={torrent.peekPieces} />
                  <Stat
                    label="Completed"
                    value={
                      torrent.finishedAt
                        ? new Date(torrent.finishedAt * 1000).toLocaleDateString()
                        : "—"
                    }
                  />
                  <Stat label="Tags" value={torrent.tags.length ? torrent.tags.join(", ") : "—"} />
                </Group>
              </div>

              {torrent.error && (
                <p className="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-xs text-destructive">
                  {torrent.error}
                </p>
              )}
            </div>
          </ScrollArea>
        </TabsContent>

        <TabsContent value="files" className="min-h-0 flex-1">
          <ScrollArea className="h-full">
            <div className="p-3">
              {files.length === 0 ? (
                <p className="text-xs text-muted-foreground">Metadata not resolved yet.</p>
              ) : (
                // Two columns of files: the pane is wide and short, so a single
                // column would need twice the scrolling for no reason.
                <div className="grid gap-x-6 md:grid-cols-2">
                  {files.map((file, index) => (
                    <FileRow
                      key={index}
                      file={file}
                      index={index}
                      progressBytes={fileProgress[index]}
                      disabled={updateOnlyFiles.isPending}
                      onToggle={toggleFile}
                      onPlay={onPlay}
                    />
                  ))}
                </div>
              )}
            </div>
          </ScrollArea>
        </TabsContent>

        <TabsContent value="peers" className="min-h-0 flex-1">
          <ScrollArea className="h-full">
            <div className="p-3">
              {peerEntries.length === 0 ? (
                <p className="text-xs text-muted-foreground">No live peers.</p>
              ) : (
                <div className="grid gap-x-6 md:grid-cols-2">
                  {peerEntries.map(([addr, stats]) => (
                    <div
                      key={addr}
                      className="grid grid-cols-[minmax(0,1fr)_56px_76px_76px] items-center gap-2 rounded px-2 py-1 text-[11px] hover:bg-muted"
                    >
                      <span className="truncate font-mono">{addr}</span>
                      <span>
                        {stats.conn_kind ? (
                          <Badge variant="secondary" className="px-1.5 py-0 text-[10px] uppercase">
                            {stats.conn_kind}
                          </Badge>
                        ) : (
                          <span className="text-muted-foreground">—</span>
                        )}
                      </span>
                      <span className="text-right tabular-nums">
                        {formatBytes(stats.counters.fetched_bytes)}
                      </span>
                      <span className="text-right tabular-nums">
                        {formatBytes(stats.counters.uploaded_bytes)}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </ScrollArea>
        </TabsContent>

        <TabsContent value="pieces" className="min-h-0 flex-1">
          <div className="p-3">
            <PieceGrid id={torrent.infoHash} details={details} />
          </div>
        </TabsContent>
      </Tabs>
    </div>
  )
}
