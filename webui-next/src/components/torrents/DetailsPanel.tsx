/*
 * Panel chrome, tab strip and the two-column stat grid follow qui's
 * TorrentDetailsPanel / GeneralTabHorizontal / StatRow (GPL-2.0-or-later).
 * The tabs are rqbit's: General, Files, Peers, Pieces. There is no Trackers tab
 * because rqbit does not expose the tracker list (it holds one internally), and
 * the Peers tab shows the transport kind, which qBittorrent's peer list has no
 * field for.
 */

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Progress } from "@/components/ui/progress"
import { ScrollArea } from "@/components/ui/scroll-area"
import { Separator } from "@/components/ui/separator"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { api } from "@/lib/api"
import { STATE_LABEL, type TorrentRow } from "@/lib/derive"
import { copyText, formatBytes, formatDuration, formatSpeed, getRatioColor } from "@/lib/utils"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Copy, Download, Eye, ListMusic, X } from "lucide-react"
import { useMemo } from "react"
import { toast } from "sonner"
import { FileRow } from "./FileRow"
import { PieceGrid } from "./PieceGrid"

function StatRow({ label, value, hint }: { label: string; value: React.ReactNode; hint?: string }) {
  const content = (
    <div className="flex items-baseline justify-between gap-3 py-1">
      <span className="text-xs text-muted-foreground shrink-0">{label}</span>
      <span className="text-xs tabular-nums text-right truncate">{value}</span>
    </div>
  )
  if (!hint) return content
  return (
    <Tooltip>
      <TooltipTrigger asChild>{content}</TooltipTrigger>
      <TooltipContent className="max-w-xs text-xs">{hint}</TooltipContent>
    </Tooltip>
  )
}

export function DetailsPanel({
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
    <div className="flex h-full flex-col border-l bg-background">
      <div className="flex items-start justify-between gap-2 border-b p-3">
        <div className="min-w-0">
          <h3 className="truncate text-sm font-semibold" title={torrent.name}>
            {torrent.name}
          </h3>
          <div className="mt-1 flex items-center gap-2">
            <Badge variant="outline" className="text-[11px]">
              {STATE_LABEL[torrent.state]}
            </Badge>
            <button
              className="flex items-center gap-1 font-mono text-[11px] text-muted-foreground hover:text-foreground"
              onClick={() => {
                void copyText(torrent.infoHash)
                toast.success("Info hash copied")
              }}
            >
              {torrent.infoHash.slice(0, 16)}… <Copy className="h-3 w-3" />
            </button>
          </div>
        </div>
        <Button variant="ghost" size="icon" className="h-7 w-7 shrink-0" onClick={onClose}>
          <X className="h-4 w-4" />
        </Button>
      </div>

      <div className="px-3 py-2">
        <Progress value={torrent.progress * 100} />
      </div>

      <Tabs defaultValue="general" className="flex min-h-0 flex-1 flex-col">
        <div className="px-3">
          <TabsList className="w-full">
            <TabsTrigger value="general">General</TabsTrigger>
            <TabsTrigger value="files">Files</TabsTrigger>
            <TabsTrigger value="peers">Peers</TabsTrigger>
            <TabsTrigger value="pieces">Pieces</TabsTrigger>
          </TabsList>
        </div>

        <TabsContent value="general" className="min-h-0 flex-1">
          <ScrollArea className="h-full">
            <div className="space-y-1 p-3">
              <StatRow label="Size" value={formatBytes(torrent.size)} hint="The whole torrent, regardless of what is selected." />
              <StatRow
                label="Selected"
                value={torrent.nothingSelected ? "nothing" : formatBytes(torrent.selectedSize)}
                hint="Progress is measured against the selection, not the torrent."
              />
              <StatRow label="Downloaded" value={formatBytes(torrent.downloaded)} />
              <StatRow label="Uploaded" value={formatBytes(torrent.uploaded)} />
              <StatRow
                label="Ratio"
                value={<span style={{ color: getRatioColor(torrent.ratio) }}>{torrent.ratio.toFixed(3)}</span>}
              />
              <Separator className="my-2" />
              <StatRow label="Download" value={formatSpeed(torrent.downloadSpeed)} />
              <StatRow label="Upload" value={formatSpeed(torrent.uploadSpeed)} />
              <StatRow
                label="ETA"
                value={torrent.etaSeconds == null ? "∞" : formatDuration(torrent.etaSeconds)}
              />
              <Separator className="my-2" />
              <StatRow label="Peers live" value={torrent.peersLive} />
              <StatRow label="Peers seen" value={torrent.peersSeen} />
              <StatRow label="Peers queued" value={torrent.peersQueued} />
              <StatRow
                label="Peeking"
                value={torrent.peekPieces}
                hint="Pieces with an outstanding sparse read. These bytes are never counted as downloaded."
              />
              <Separator className="my-2" />
              <StatRow label="Pieces" value={torrent.totalPieces} />
              <StatRow
                label="Completed at"
                value={torrent.finishedAt ? new Date(torrent.finishedAt * 1000).toLocaleString() : "—"}
              />
              <StatRow label="Tags" value={torrent.tags.length ? torrent.tags.join(", ") : "—"} />
              <div className="pt-1">
                <span className="text-xs text-muted-foreground">Output folder</span>
                <p className="break-all font-mono text-[11px]">{torrent.outputFolder}</p>
              </div>
              {torrent.error && (
                <p className="mt-2 rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-xs text-destructive">
                  {torrent.error}
                </p>
              )}

              <Separator className="my-3" />
              <div className="flex flex-wrap gap-2">
                <Button size="sm" variant="outline" className="h-8 gap-1.5 text-xs" onClick={onPeek}>
                  <Eye className="h-3.5 w-3.5" /> Peek bytes
                </Button>
                <Button size="sm" variant="outline" className="h-8 gap-1.5 text-xs" asChild>
                  <a href={api.playlistUrl(torrent.infoHash)} target="_blank" rel="noreferrer">
                    <ListMusic className="h-3.5 w-3.5" /> Playlist
                  </a>
                </Button>
                <Button size="sm" variant="outline" className="h-8 gap-1.5 text-xs" asChild>
                  <a href={api.metadataUrl(torrent.infoHash)}>
                    <Download className="h-3.5 w-3.5" /> .torrent
                  </a>
                </Button>
              </div>
            </div>
          </ScrollArea>
        </TabsContent>

        <TabsContent value="files" className="min-h-0 flex-1">
          <ScrollArea className="h-full">
            <div className="p-3">
              {files.length === 0 ? (
                <p className="text-xs text-muted-foreground">Metadata not resolved yet.</p>
              ) : (
                <div className="space-y-0.5">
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
                <div className="space-y-0.5">
                  <div className="grid grid-cols-[minmax(0,1fr)_60px_80px_80px] gap-2 border-b px-2 pb-1 text-[11px] font-medium text-muted-foreground">
                    <span>Address</span>
                    <span>Via</span>
                    <span className="text-right">Down</span>
                    <span className="text-right">Up</span>
                  </div>
                  {peerEntries.map(([addr, stats]) => (
                    <div
                      key={addr}
                      className="grid grid-cols-[minmax(0,1fr)_60px_80px_80px] items-center gap-2 rounded px-2 py-1 text-[11px] hover:bg-muted"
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
              <p className="mt-3 text-[11px] text-muted-foreground">
                The <span className="text-foreground">Via</span> column is rqbit-only: it says
                whether a peer arrived over TCP, uTP or the SOCKS proxy. qBittorrent's peer list has
                no field for it.
              </p>
            </div>
          </ScrollArea>
        </TabsContent>

        <TabsContent value="pieces" className="min-h-0 flex-1">
          <ScrollArea className="h-full">
            <div className="p-3">
              <PieceGrid id={torrent.infoHash} details={details} />
            </div>
          </ScrollArea>
        </TabsContent>
      </Tabs>
    </div>
  )
}
