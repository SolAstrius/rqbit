/*
 * App shell: fixed sidebar, resizable filter rail + table + details panel.
 * The three-pane layout, the ResizablePanelGroup split and the header bar are
 * qui's (GPL-2.0-or-later).
 */

import { DhtPanel, RateLimits } from "@/components/SessionControls"
import { IconRail } from "@/components/layout/IconRail"
import { MobileNav } from "@/components/layout/MobileNav"
import { navigation, Sidebar, type Page } from "@/components/layout/Sidebar"
import { AddTorrentDialog } from "@/components/torrents/AddTorrentDialog"
import { DetailsHorizontal } from "@/components/torrents/DetailsHorizontal"
import { DetailsPanel } from "@/components/torrents/DetailsPanel"
import { applyFilters, EMPTY_FILTERS, FilterSidebar, type Filters } from "@/components/torrents/FilterSidebar"
import { PeekDialog } from "@/components/torrents/PeekDialog"
import { StreamDialog, type StreamTarget } from "@/components/torrents/StreamDialog"
import { TagEditor } from "@/components/torrents/TagEditor"
import { TorrentCards } from "@/components/torrents/TorrentCards"
import { TorrentTable } from "@/components/torrents/TorrentTable"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog"
import { Sheet, SheetContent, SheetHeader, SheetTitle } from "@/components/ui/sheet"
import { Toaster } from "@/components/ui/sonner"
import { TooltipProvider } from "@/components/ui/tooltip"
import { useFoldGeometry, useIsSquarish } from "@/hooks/useFoldable"
import { useIsMobile, useIsNarrow } from "@/hooks/useMediaQuery"
import { usePersisted } from "@/hooks/usePersisted"
import { useSessionStats, useTorrents } from "@/hooks/useTorrents"
import { api } from "@/lib/api"
import type { ColumnFilter } from "@/lib/column-filter-utils"
import { matchesColumnFilters } from "@/lib/column-filter-utils"
import type { TorrentRow } from "@/lib/derive"
import { cn, formatBytes, formatDuration, formatSpeed } from "@/lib/utils"
import { useQueryClient } from "@tanstack/react-query"
import { ChevronDown, ChevronUp, ListMusic, Plus, Search, SlidersHorizontal, X } from "lucide-react"
import { useCallback, useMemo, useState } from "react"
import { toast } from "sonner"

function SessionStrip() {
  const { data } = useSessionStats()
  if (!data) return null
  return (
    <div className="hidden items-center gap-3 text-xs text-muted-foreground sm:flex">
      <span className="flex items-center gap-1">
        <ChevronDown className="h-3 w-3" />
        <span className="tabular-nums">{formatSpeed(data.download_speed.mbps * 1024 * 1024)}</span>
      </span>
      <span className="flex items-center gap-1">
        <ChevronUp className="h-3 w-3" />
        <span className="tabular-nums">{formatSpeed(data.upload_speed.mbps * 1024 * 1024)}</span>
      </span>
      <span className="tabular-nums">{data.peers.live} peers</span>
    </div>
  )
}

/** The phone search field. The desktop toolbar lives inside TorrentTable. */
function MobileSearch({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  return (
    <div className="relative">
      <Search className="pointer-events-none absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
      <Input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="Filter by name or info hash…"
        className="h-9 pl-8 text-sm"
      />
      {value && (
        <Button
          variant="ghost"
          size="icon"
          className="absolute right-1 top-1/2 h-7 w-7 -translate-y-1/2"
          onClick={() => onChange("")}
        >
          <X className="h-3.5 w-3.5" />
        </Button>
      )}
    </div>
  )
}

function SessionPage() {
  const { data: stats } = useSessionStats()
  if (!stats) return <div className="p-6 text-sm text-muted-foreground">Loading session stats…</div>

  const families = [
    { label: "TCP", value: stats.connections.tcp },
    { label: "uTP", value: stats.connections.utp },
    { label: "SOCKS", value: stats.connections.socks },
  ]

  return (
    <div className="space-y-6 overflow-auto p-6">
      <section>
        <h2 className="mb-3 text-sm font-semibold">Session</h2>
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          {[
            { label: "Download", value: formatSpeed(stats.download_speed.mbps * 1024 * 1024) },
            { label: "Upload", value: formatSpeed(stats.upload_speed.mbps * 1024 * 1024) },
            { label: "Fetched", value: formatBytes(stats.counters.fetched_bytes) },
            { label: "Uploaded", value: formatBytes(stats.counters.uploaded_bytes) },
            { label: "Uptime", value: formatDuration(stats.uptime_seconds) },
            { label: "Peers live", value: String(stats.peers.live) },
            { label: "Peers seen", value: String(stats.peers.seen) },
            { label: "Peers dead", value: String(stats.peers.dead) },
          ].map((card) => (
            <div key={card.label} className="rounded-lg border bg-card p-4">
              <p className="text-xs text-muted-foreground">{card.label}</p>
              <p className="mt-1 text-lg font-semibold tabular-nums">{card.value}</p>
            </div>
          ))}
        </div>
      </section>

      <section>
        <h2 className="mb-1 text-sm font-semibold">Playlist</h2>
        <p className="mb-3 text-xs text-muted-foreground">
          Every playable file in the session as one M3U, for handing straight to IINA or VLC.
        </p>
        <Button variant="outline" size="sm" className="h-8 gap-1.5 text-xs" asChild>
          <a href={api.playlistUrl()} target="_blank" rel="noreferrer">
            <ListMusic className="h-3.5 w-3.5" /> Open session playlist
          </a>
        </Button>
      </section>

      <RateLimits />

      <DhtPanel />

      <section>
        <h2 className="mb-1 text-sm font-semibold">Transport</h2>
        <p className="mb-3 text-xs text-muted-foreground">
          Connection outcomes split by transport and address family. rqbit-only: qBittorrent's API
          has no equivalent, which matters when peers are reached over uTP through a SOCKS proxy.
        </p>
        <div className="overflow-x-auto rounded-lg border">
          <table className="w-full text-xs">
            <thead className="border-b bg-muted/40 text-muted-foreground">
              <tr>
                <th className="px-3 py-2 text-left font-medium">Transport</th>
                <th className="px-3 py-2 text-right font-medium">v4 ok / try</th>
                <th className="px-3 py-2 text-right font-medium">v4 errors</th>
                <th className="px-3 py-2 text-right font-medium">v6 ok / try</th>
                <th className="px-3 py-2 text-right font-medium">v6 errors</th>
              </tr>
            </thead>
            <tbody>
              {families.map((f, i) => (
                <tr key={f.label} className={i % 2 === 1 ? "bg-muted/40" : ""}>
                  <td className="px-3 py-2 font-medium">{f.label}</td>
                  <td className="px-3 py-2 text-right tabular-nums">
                    {f.value.v4.successes} / {f.value.v4.attempts}
                  </td>
                  <td className="px-3 py-2 text-right tabular-nums">{f.value.v4.errors}</td>
                  <td className="px-3 py-2 text-right tabular-nums">
                    {f.value.v6.successes} / {f.value.v6.attempts}
                  </td>
                  <td className="px-3 py-2 text-right tabular-nums">{f.value.v6.errors}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  )
}

export default function App() {
  const [page, setPage] = useState<Page>("torrents")
  const [filters, setFilters] = usePersisted<Filters>("rqbit-ui-filters", EMPTY_FILTERS)
  const [search, setSearch] = useState("")
  const [columnFilters, setColumnFilters] = useState<ColumnFilter[]>([])
  const [selectedHash, setSelectedHash] = useState<string | null>(null)
  const [addOpen, setAddOpen] = useState(false)
  const [filtersOpen, setFiltersOpen] = useState(false)
  const [mobileChecked, setMobileChecked] = useState<Set<string>>(new Set())
  const isMobile = useIsMobile()
  // Below xl a permanent filter rail no longer fits beside the table. An
  // unfolded Pixel Fold (~950 CSS px, near 1:1) is exactly this case: room for
  // the nav and the table, not for a third column.
  const isNarrow = useIsNarrow()
  // A near-square viewport at tablet width or above: the unfolded Fold, and
  // any window shaped like it. Gets its own layout, not a squeezed desktop one.
  const isSquarish = useIsSquarish()
  const fold = useFoldGeometry()
  const isFoldable = isSquarish && !isMobile
  const [peekTarget, setPeekTarget] = useState<TorrentRow | null>(null)
  const [streamTarget, setStreamTarget] = useState<StreamTarget | null>(null)
  const [tagTargets, setTagTargets] = useState<TorrentRow[] | null>(null)
  const [deleteTargets, setDeleteTargets] = useState<TorrentRow[] | null>(null)
  const [dragging, setDragging] = useState(false)

  const queryClient = useQueryClient()
  const { rows, isLoading, error } = useTorrents()

  const filtered = useMemo(
    () => applyFilters(rows, filters, search).filter((row) => matchesColumnFilters(row, columnFilters)),
    [rows, filters, search, columnFilters]
  )
  const selected = useMemo(
    () => rows.find((r) => r.infoHash === selectedHash) ?? null,
    [rows, selectedHash]
  )

  const refresh = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: ["torrents"] })
  }, [queryClient])

  const runBulk = useCallback(
    async (targets: TorrentRow[], verb: string, fn: (hash: string) => Promise<void>) => {
      const results = await Promise.allSettled(targets.map((t) => fn(t.infoHash)))
      const failed = results.filter((r) => r.status === "rejected").length
      if (failed > 0) toast.error(`${verb} failed for ${failed} of ${targets.length}`)
      else toast.success(`${verb} ${targets.length} torrent${targets.length === 1 ? "" : "s"}`)
      refresh()
    },
    [refresh]
  )

  const actions = useMemo(
    () => ({
      onStart: (t: TorrentRow[]) => void runBulk(t, "Started", api.start),
      onPause: (t: TorrentRow[]) => void runBulk(t, "Paused", api.pause),
      onForget: (t: TorrentRow[]) => void runBulk(t, "Forgot", api.forget),
      onDelete: (t: TorrentRow[]) => setDeleteTargets(t),
      onPeek: (t: TorrentRow) => setPeekTarget(t),
      onTag: (t: TorrentRow[]) => setTagTargets(t),
    }),
    [runBulk]
  )

  const activeFilterCount = filters.states.length + filters.tags.length + columnFilters.length

  const allTags = useMemo(() => {
    const set = new Set<string>()
    for (const row of rows) for (const tag of row.tags) set.add(tag)
    return [...set].sort((a, b) => a.localeCompare(b))
  }, [rows])

  const handlePlay = useCallback(
    async (torrent: TorrentRow, fileId: number) => {
      try {
        const details = await queryClient.fetchQuery({
          queryKey: ["torrent-details", torrent.infoHash],
          queryFn: () => api.torrentDetails(torrent.infoHash),
        })
        const file = details.files[fileId]
        setStreamTarget({
          torrentId: torrent.infoHash,
          fileId,
          name: file?.on_disk_name || file?.name || `file ${fileId}`,
          length: file?.length ?? 0,
        })
      } catch (e) {
        toast.error(`Could not open the stream: ${(e as Error).message}`)
      }
    },
    [queryClient]
  )

  const toggleMobileChecked = useCallback((hash: string) => {
    setMobileChecked((prev) => {
      const next = new Set(prev)
      if (next.has(hash)) next.delete(hash)
      else next.add(hash)
      return next
    })
  }, [])

  return (
    <TooltipProvider delayDuration={200}>
      <div
        className="flex h-full w-full flex-col overflow-hidden"
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes("Files")) {
            e.preventDefault()
            setDragging(true)
          }
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) setDragging(false)
        }}
        onDrop={(e) => {
          e.preventDefault()
          setDragging(false)
          const files = [...e.dataTransfer.files].filter((f) => f.name.endsWith(".torrent"))
          if (files.length === 0) {
            toast.error("Only .torrent files can be dropped here.")
            return
          }
          void (async () => {
            let added = 0
            for (const file of files) {
              try {
                await api.addTorrent(file, {})
                added++
              } catch (err) {
                toast.error(`${file.name}: ${(err as Error).message}`)
              }
            }
            if (added > 0) {
              toast.success(`Added ${added} torrent${added === 1 ? "" : "s"}`)
              refresh()
            }
          })()
        }}
      >
        {dragging && (
          <div className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-background/70 backdrop-blur-sm">
            <div className="rounded-lg border-2 border-dashed border-primary px-8 py-6 text-sm font-medium">
              Drop .torrent files to add them
            </div>
          </div>
        )}
      <div className="flex min-h-0 w-full flex-1 overflow-hidden">
        {isFoldable ? (
          <IconRail
            page={page}
            onNavigate={setPage}
            onOpenFilters={() => setFiltersOpen(true)}
            activeFilterCount={activeFilterCount}
          />
        ) : (
          <div className="hidden md:block">
            <Sidebar page={page} onNavigate={setPage} />
          </div>
        )}

        <div className="flex min-w-0 flex-1 flex-col">
          <header className="flex h-14 flex-shrink-0 items-center justify-between gap-3 border-b px-4">
            <div className="flex min-w-0 items-center gap-4">
              <h1 className="truncate text-sm font-semibold">
                {navigation.find((n) => n.id === page)?.title}
              </h1>
              {isFoldable && <SessionStrip />}
            </div>
            <div className="flex flex-shrink-0 items-center gap-2">
              {page === "torrents" && isNarrow && !isMobile && !isFoldable && (
                <Button
                  variant="outline"
                  size="sm"
                  className="h-8 gap-1.5 text-xs"
                  onClick={() => setFiltersOpen(true)}
                >
                  <SlidersHorizontal className="h-3.5 w-3.5" />
                  Filters
                  {activeFilterCount > 0 && (
                    <span className="rounded-full bg-primary px-1.5 text-[10px] font-semibold text-primary-foreground tabular-nums">
                      {activeFilterCount}
                    </span>
                  )}
                </Button>
              )}
              <Button size="sm" className="h-8 gap-1.5 text-xs" onClick={() => setAddOpen(true)}>
                <Plus className="h-3.5 w-3.5" />
                <span className="hidden sm:inline">Add torrent</span>
                <span className="sm:hidden">Add</span>
              </Button>
            </div>
          </header>

          {error && (
            <div className="border-b border-destructive/40 bg-destructive/10 px-4 py-2 text-xs text-destructive">
              Cannot reach rqbit: {(error as Error).message}
            </div>
          )}

          {page === "torrents" ? (
            isMobile ? (
              /* Phone: cards, not a 17-column table. The filter rail and the
                 details panel become sheets — there is no width to spare for
                 either as a permanent column. */
              <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
                <div className="flex-shrink-0 px-3 pt-3">
                  <MobileSearch value={search} onChange={setSearch} />
                </div>
                <div className="mt-2 min-h-0 flex-1">
                  <TorrentCards
                    rows={filtered}
                    selectedHash={selectedHash}
                    checked={mobileChecked}
                    selectionMode={mobileChecked.size > 0}
                    compact={false}
                    onOpen={(t) => setSelectedHash(t.infoHash)}
                    onToggleChecked={toggleMobileChecked}
                    isLoading={isLoading}
                  />
                </div>
                <div className="flex-shrink-0 border-t px-3 py-1.5 text-[11px] text-muted-foreground">
                  {filtered.length === rows.length
                    ? `${rows.length} torrents`
                    : `${filtered.length} of ${rows.length} torrents`}
                </div>
              </div>
            ) : isFoldable ? (
              /*
               * Square screen: split top/bottom, not left/right. Both panes keep
               * the full width — a torrent name needs it and a stats grid uses
               * it — and the height, which is the plentiful dimension here, is
               * what gets divided. When the device reports a hinge the split is
               * pinned to it, so no pane straddles the crease.
               */
              <ResizablePanelGroup direction="vertical" className="min-h-0 flex-1">
                <ResizablePanel
                  defaultSize={
                    selected
                      ? fold.hasHinge
                        ? `${((fold.hingeTop / window.innerHeight) * 100).toFixed(1)}%`
                        : "58%"
                      : "100%"
                  }
                  minSize="25%"
                >
                  <TorrentTable
                    rows={filtered}
                    totalCount={rows.length}
                    selectedHash={selectedHash}
                    onSelect={(row) => setSelectedHash(row?.infoHash ?? null)}
                    search={search}
                    onSearchChange={setSearch}
                    actions={actions}
                    isLoading={isLoading}
                    columnFilters={columnFilters}
                    onColumnFiltersChange={setColumnFilters}
                  />
                </ResizablePanel>
                {selected && (
                  <>
                    <ResizableHandle withHandle />
                    <ResizablePanel minSize="20%">
                      <DetailsHorizontal
                        torrent={selected}
                        onClose={() => setSelectedHash(null)}
                        onPeek={() => setPeekTarget(selected)}
                        onPlay={(fileId) => void handlePlay(selected, fileId)}
                      />
                    </ResizablePanel>
                  </>
                )}
              </ResizablePanelGroup>
            ) : (
              <div className="flex min-h-0 flex-1 overflow-hidden">
                {/* The rail is a column only at xl and up; below that it lives
                    in the sheet opened from the header. */}
                <FilterSidebar
                  rows={rows}
                  filters={filters}
                  onFiltersChange={setFilters}
                  dense={false}
                  className="hidden xl:flex"
                />
                <ResizablePanelGroup direction="horizontal" className="min-w-0 flex-1">
                  <ResizablePanel defaultSize={selected ? "60%" : "100%"} minSize="30%">
                    <TorrentTable
                      rows={filtered}
                      totalCount={rows.length}
                      selectedHash={selectedHash}
                      onSelect={(row) => setSelectedHash(row?.infoHash ?? null)}
                      search={search}
                      onSearchChange={setSearch}
                      actions={actions}
                      isLoading={isLoading}
                      columnFilters={columnFilters}
                      onColumnFiltersChange={setColumnFilters}
                    />
                  </ResizablePanel>
                  {selected && !isNarrow && (
                    <>
                      <ResizableHandle withHandle />
                      <ResizablePanel defaultSize="40%" minSize="20%" maxSize="60%">
                        <DetailsPanel
                          torrent={selected}
                          onClose={() => setSelectedHash(null)}
                          onPeek={() => setPeekTarget(selected)}
                          onPlay={(fileId) => void handlePlay(selected, fileId)}
                        />
                      </ResizablePanel>
                    </>
                  )}
                </ResizablePanelGroup>
              </div>
            )
          ) : (
            <SessionPage />
          )}
        </div>
      </div>
      {isMobile && (
        <MobileNav
          page={page}
          onNavigate={setPage}
          onOpenFilters={() => setFiltersOpen(true)}
          activeFilterCount={activeFilterCount}
        />
      )}
      </div>

      {/* Filters, wherever the rail is not a column. */}
      <Sheet open={filtersOpen} onOpenChange={setFiltersOpen}>
        <SheetContent side="left" className="w-[min(22rem,90vw)] p-0">
          <SheetHeader className="sr-only">
            <SheetTitle>Filters</SheetTitle>
          </SheetHeader>
          <FilterSidebar
            rows={rows}
            filters={filters}
            onFiltersChange={setFilters}
            dense={false}
            className="flex"
          />
        </SheetContent>
      </Sheet>

      {/* Details, wherever a side panel would leave the table unusable. */}
      <Sheet
        open={Boolean(selected) && isNarrow && !isFoldable}
        onOpenChange={(open) => !open && setSelectedHash(null)}
      >
        <SheetContent
          side={isMobile ? "bottom" : "right"}
          className={cn("p-0", isMobile ? "h-[85vh]" : "w-[min(30rem,92vw)]")}
        >
          <SheetHeader className="sr-only">
            <SheetTitle>Torrent details</SheetTitle>
          </SheetHeader>
          {selected && (
            <DetailsPanel
              torrent={selected}
              onClose={() => setSelectedHash(null)}
              onPeek={() => setPeekTarget(selected)}
              onPlay={(fileId) => void handlePlay(selected, fileId)}
            />
          )}
        </SheetContent>
      </Sheet>

      <AddTorrentDialog open={addOpen} onOpenChange={setAddOpen} />
      <StreamDialog target={streamTarget} onClose={() => setStreamTarget(null)} />
      <TagEditor targets={tagTargets} allTags={allTags} onClose={() => setTagTargets(null)} />

      <AlertDialog
        open={deleteTargets !== null}
        onOpenChange={(open) => !open && setDeleteTargets(null)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete with files?</AlertDialogTitle>
            <AlertDialogDescription>
              {deleteTargets?.length === 1
                ? deleteTargets[0].name
                : `${deleteTargets?.length ?? 0} torrents`}{" "}
              will be removed from the session and their data deleted from disk. This cannot be
              undone. To keep the files, use Forget instead.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
              onClick={() => {
                if (deleteTargets) void runBulk(deleteTargets, "Deleted", api.remove)
                setDeleteTargets(null)
              }}
            >
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      <PeekDialog
        torrentId={peekTarget?.infoHash ?? null}
        torrentName={peekTarget?.name ?? ""}
        onClose={() => setPeekTarget(null)}
      />
      <Toaster position="bottom-right" />
    </TooltipProvider>
  )
}
