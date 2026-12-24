/*
 * The table shell is qui's TorrentTableOptimized / TorrentTableRow /
 * TableColumnHeader (GPL-2.0-or-later): absolutely-positioned virtualized flex
 * rows inside a scroll container, a sticky `bg-background border-b` header,
 * zebra striping on odd rows, `hover:bg-accent/40`, and the same cell padding
 * in normal vs dense mode.
 */

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Checkbox } from "@/components/ui/checkbox"
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu"
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { usePersisted } from "@/hooks/usePersisted"
import type { TorrentRow } from "@/lib/derive"
import { cn } from "@/lib/utils"
import { useColumnDnd } from "@/hooks/torrent-table/useColumnDnd"
import type { ColumnFilter } from "@/lib/column-filter-utils"
import { closestCenter, DndContext } from "@dnd-kit/core"
import { restrictToHorizontalAxis } from "@dnd-kit/modifiers"
import { horizontalListSortingStrategy, SortableContext } from "@dnd-kit/sortable"
import {
  flexRender,
  getCoreRowModel,
  getSortedRowModel,
  useReactTable,
  type Row as TanstackRow,
  type SortingState,
  type VisibilityState,
} from "@tanstack/react-table"
import { DraggableTableHeader } from "./DraggableTableHeader"
import { useVirtualizer } from "@tanstack/react-virtual"
import {
  Columns3,
  Eye,
  FolderOpen,
  Pause,
  Play,
  Rows3,
  Search,
  Table as TableIcon,
  Tag,
  Trash2,
  X,
} from "lucide-react"
import { memo, useCallback, useMemo, useRef, useState } from "react"
import { DEFAULT_COLUMN_ORDER, DEFAULT_VISIBLE_COLUMNS, torrentColumns } from "./columns"

export interface TorrentActions {
  onPause: (rows: TorrentRow[]) => void
  onStart: (rows: TorrentRow[]) => void
  onForget: (rows: TorrentRow[]) => void
  onDelete: (rows: TorrentRow[]) => void
  onPeek: (row: TorrentRow) => void
  onTag: (rows: TorrentRow[]) => void
}

interface Props {
  rows: TorrentRow[]
  totalCount: number
  selectedHash: string | null
  onSelect: (row: TorrentRow | null) => void
  search: string
  onSearchChange: (s: string) => void
  actions: TorrentActions
  isLoading: boolean
  columnFilters: ColumnFilter[]
  onColumnFiltersChange: (f: ColumnFilter[]) => void
}

/**
 * One table row.
 *
 * The cells are built INSIDE the memo, not passed in as `children` — a children
 * prop is a fresh element tree on every parent render, so a memo that takes one
 * can never skip anything. With the row objects kept referentially stable by
 * useTorrents, an unchanged torrent now costs a single Object.is check per poll
 * instead of ~17 cell renders.
 */
const Row = memo(function Row({
  row,
  torrent,
  virtualStart,
  virtualSize,
  minTableWidth,
  isSelected,
  isChecked,
  isStriped,
  dense,
  onSelect,
  onToggleChecked,
}: {
  row: TanstackRow<TorrentRow>
  torrent: TorrentRow
  virtualStart: number
  virtualSize: number
  minTableWidth: number
  isSelected: boolean
  isChecked: boolean
  isStriped: boolean
  dense: boolean
  onSelect: (t: TorrentRow) => void
  onToggleChecked: (hash: string) => void
}) {
  return (
    <div
      className={cn(
        "flex cursor-pointer hover:bg-accent/40",
        isSelected || isChecked ? "bg-accent" : isStriped ? "bg-muted/40" : ""
      )}
      style={{
        position: "absolute",
        top: 0,
        left: 0,
        minWidth: `${minTableWidth}px`,
        height: `${virtualSize}px`,
        transform: `translateY(${virtualStart}px)`,
      }}
      onClick={() => onSelect(torrent)}
    >
      <div
        className="flex items-center justify-center flex-shrink-0"
        style={{ width: 40 }}
        onClick={(e) => e.stopPropagation()}
      >
        <Checkbox checked={isChecked} onCheckedChange={() => onToggleChecked(torrent.infoHash)} />
      </div>
      {row.getVisibleCells().map((cell) => (
        <div
          key={cell.id}
          data-torrent-column-measure={cell.column.id}
          style={{ width: cell.column.getSize(), flexShrink: 0 }}
          className={cn(
            "flex items-center overflow-hidden min-w-0",
            dense ? "px-2 py-0.5" : "px-3 py-2"
          )}
        >
          {flexRender(cell.column.columnDef.cell, cell.getContext())}
        </div>
      ))}
    </div>
  )
})

export function TorrentTable({
  rows,
  totalCount,
  selectedHash,
  onSelect,
  search,
  onSearchChange,
  actions,
  isLoading,
  columnFilters,
  onColumnFiltersChange,
}: Props) {
  const [dense, setDense] = usePersisted("rqbit-ui-dense", false)
  const [columnVisibility, setColumnVisibility] = usePersisted<VisibilityState>(
    "rqbit-ui-columns",
    DEFAULT_VISIBLE_COLUMNS
  )
  const [sorting, setSorting] = usePersisted<SortingState>("rqbit-ui-sort", [
    { id: "name", desc: false },
  ])
  const [checked, setChecked] = useState<Set<string>>(new Set())
  const scrollRef = useRef<HTMLDivElement>(null)
  const tableRef = useRef<{ leafIds: string[] }>({ leafIds: [] })
  // Read through a ref so handleSelect never changes identity on selection.
  const selectedHashRef = useRef(selectedHash)
  selectedHashRef.current = selectedHash

  const { columnOrder, setColumnOrder, sensors, onDragEnd } = useColumnDnd({
    defaultColumnOrder: DEFAULT_COLUMN_ORDER,
    getLeafColumnIds: () => tableRef.current.leafIds,
  })

  const table = useReactTable({
    data: rows,
    columns: torrentColumns,
    state: { sorting, columnVisibility, columnOrder },
    onColumnOrderChange: setColumnOrder,
    onSortingChange: (updater) =>
      setSorting(typeof updater === "function" ? updater(sorting) : updater),
    onColumnVisibilityChange: (updater) =>
      setColumnVisibility(typeof updater === "function" ? updater(columnVisibility) : updater),
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getRowId: (row) => row.infoHash,
    columnResizeMode: "onChange",
  })

  tableRef.current.leafIds = table.getAllLeafColumns().map((c) => c.id)

  const tableRows = table.getRowModel().rows
  const rowHeight = dense ? 28 : 40

  const virtualizer = useVirtualizer({
    count: tableRows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 12,
  })

  const minTableWidth = useMemo(
    () => table.getVisibleLeafColumns().reduce((acc, c) => acc + c.getSize(), 40),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [table, columnVisibility, dense]
  )

  const checkedRows = useMemo(
    () => rows.filter((r) => checked.has(r.infoHash)),
    [rows, checked]
  )

  const handleSelect = useCallback(
    (torrent: TorrentRow) => onSelect(torrent.infoHash === selectedHashRef.current ? null : torrent),
    [onSelect]
  )

  const toggleChecked = useCallback((hash: string) => {
    setChecked((prev) => {
      const next = new Set(prev)
      if (next.has(hash)) next.delete(hash)
      else next.add(hash)
      return next
    })
  }, [])

  const targetsFor = (row: TorrentRow) =>
    checked.has(row.infoHash) && checkedRows.length > 0 ? checkedRows : [row]

  return (
    <div className="relative h-full flex flex-col">
      <div className="flex flex-col gap-2 flex-shrink-0 px-3 pt-3">
        <div className="flex items-center gap-2">
          <div className="relative flex-1 min-w-0">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={search}
              onChange={(e) => onSearchChange(e.target.value)}
              placeholder="Filter by name or info hash…"
              className="h-8 pl-8 text-sm"
            />
            {search && (
              <Button
                variant="ghost"
                size="icon"
                className="absolute right-1 top-1/2 h-6 w-6 -translate-y-1/2"
                onClick={() => onSearchChange("")}
              >
                <X className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>

          {checkedRows.length > 0 && (
            <div className="flex items-center gap-1">
              <Badge variant="secondary" className="h-8 px-2 text-xs">
                {checkedRows.length} selected
              </Badge>
              <Button variant="outline" size="sm" className="h-8" onClick={() => actions.onStart(checkedRows)}>
                <Play className="h-3.5 w-3.5" />
              </Button>
              <Button variant="outline" size="sm" className="h-8" onClick={() => actions.onPause(checkedRows)}>
                <Pause className="h-3.5 w-3.5" />
              </Button>
              <Button
                variant="outline"
                size="sm"
                className="h-8"
                onClick={() => actions.onTag(checkedRows)}
                title="Edit tags"
              >
                <Tag className="h-3.5 w-3.5" />
              </Button>
              <Button variant="ghost" size="sm" className="h-8" onClick={() => setChecked(new Set())}>
                <X className="h-3.5 w-3.5" />
              </Button>
            </div>
          )}

          <Button
            variant="outline"
            size="sm"
            className="h-8 gap-1.5 text-xs"
            onClick={() => setDense(!dense)}
          >
            {dense ? <Rows3 className="h-3.5 w-3.5" /> : <TableIcon className="h-3.5 w-3.5" />}
            <span className="hidden sm:inline">{dense ? "Dense" : "Normal"}</span>
          </Button>

          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="outline" size="icon" className="h-8 w-8">
                <Columns3 className="h-4 w-4" />
                <span className="sr-only">Toggle columns</span>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-48">
              {table.getAllLeafColumns().map((column) => (
                <DropdownMenuCheckboxItem
                  key={column.id}
                  checked={column.getIsVisible()}
                  onCheckedChange={(v) => column.toggleVisibility(!!v)}
                  onSelect={(e) => e.preventDefault()}
                >
                  <span className="truncate">{String(column.columnDef.header)}</span>
                </DropdownMenuCheckboxItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>

      <div className="flex flex-col flex-1 min-h-0 mt-2 overflow-hidden">
        <div
          ref={scrollRef}
          className="relative flex-1 overflow-auto select-none will-change-transform contain-paint"
        >
          <div className="sticky top-0 bg-background border-b" style={{ zIndex: 50 }}>
            <DndContext
              sensors={sensors}
              collisionDetection={closestCenter}
              onDragEnd={onDragEnd}
              modifiers={[restrictToHorizontalAxis]}
            >
              {table.getHeaderGroups().map((headerGroup) => (
                <SortableContext
                  key={headerGroup.id}
                  items={headerGroup.headers.map((h) => h.column.id)}
                  strategy={horizontalListSortingStrategy}
                >
                  <div className="flex" style={{ minWidth: `${minTableWidth}px` }}>
                    <div
                      className={cn(
                        "flex items-center justify-center flex-shrink-0",
                        dense ? "h-7" : "h-10"
                      )}
                      style={{ width: 40 }}
                    >
                      <Checkbox
                        checked={checked.size > 0 && checked.size === rows.length}
                        onCheckedChange={(v) =>
                          setChecked(v ? new Set(rows.map((r) => r.infoHash)) : new Set())
                        }
                      />
                    </div>
                    {headerGroup.headers.map((header) => (
                      <DraggableTableHeader
                        key={header.id}
                        header={header}
                        columnFilters={columnFilters}
                        viewMode={dense ? "dense" : "normal"}
                        onFilterChange={(columnId, filter) => {
                          if (filter === null) {
                            onColumnFiltersChange(columnFilters.filter((f) => f.columnId !== columnId))
                          } else {
                            const existing = columnFilters.findIndex((f) => f.columnId === columnId)
                            if (existing >= 0) {
                              const next = [...columnFilters]
                              next[existing] = filter
                              onColumnFiltersChange(next)
                            } else {
                              onColumnFiltersChange([...columnFilters, filter])
                            }
                          }
                        }}
                      />
                    ))}
                  </div>
                </SortableContext>
              ))}
            </DndContext>
          </div>

          {tableRows.length === 0 ? (
            <div className="flex h-64 items-center justify-center">
              <div className="text-center text-muted-foreground space-y-2">
                <p className="text-sm">
                  {isLoading
                    ? "Loading torrents…"
                    : totalCount === 0
                      ? "No torrents in this session yet — add one, or drop a .torrent anywhere."
                      : "No torrents match these filters."}
                </p>
              </div>
            </div>
          ) : (
            <div style={{ height: `${virtualizer.getTotalSize()}px`, position: "relative" }}>
              {virtualizer.getVirtualItems().map((virtualRow) => {
                const row = tableRows[virtualRow.index]
                const torrent = row.original

                return (
                  <ContextMenu key={row.id}>
                    <ContextMenuTrigger asChild>
                      <div>
                        <Row
                          row={row}
                          torrent={torrent}
                          virtualStart={virtualRow.start}
                          virtualSize={virtualRow.size}
                          minTableWidth={minTableWidth}
                          isSelected={torrent.infoHash === selectedHash}
                          isChecked={checked.has(torrent.infoHash)}
                          isStriped={virtualRow.index % 2 === 1}
                          dense={dense}
                          onSelect={handleSelect}
                          onToggleChecked={toggleChecked}
                        />
                      </div>
                    </ContextMenuTrigger>
                    <ContextMenuContent className="w-56">
                      <ContextMenuItem onClick={() => actions.onStart(targetsFor(torrent))}>
                        <Play className="mr-2 h-4 w-4" /> Start
                      </ContextMenuItem>
                      <ContextMenuItem onClick={() => actions.onPause(targetsFor(torrent))}>
                        <Pause className="mr-2 h-4 w-4" /> Pause
                      </ContextMenuItem>
                      <ContextMenuSeparator />
                      <ContextMenuItem onClick={() => actions.onPeek(torrent)}>
                        <Eye className="mr-2 h-4 w-4" /> Inspect file…
                      </ContextMenuItem>
                      <ContextMenuItem onClick={() => actions.onTag(targetsFor(torrent))}>
                        <Tag className="mr-2 h-4 w-4" /> Edit tags…
                      </ContextMenuItem>
                      <ContextMenuItem onClick={() => handleSelect(torrent)}>
                        <FolderOpen className="mr-2 h-4 w-4" /> Show details
                      </ContextMenuItem>
                      <ContextMenuSeparator />
                      <ContextMenuItem onClick={() => actions.onForget(targetsFor(torrent))}>
                        <X className="mr-2 h-4 w-4" /> Forget (keep files)
                      </ContextMenuItem>
                      <ContextMenuItem
                        variant="destructive"
                        onClick={() => actions.onDelete(targetsFor(torrent))}
                      >
                        <Trash2 className="mr-2 h-4 w-4" /> Delete with files
                      </ContextMenuItem>
                    </ContextMenuContent>
                  </ContextMenu>
                )
              })}
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 px-2 py-1.5 border-t flex-shrink-0 select-none">
          <div className="flex items-center gap-3 text-xs text-muted-foreground">
            <Tooltip>
              <TooltipTrigger asChild>
                <span className="tabular-nums cursor-default">
                  {rows.length === totalCount
                    ? `${totalCount} torrents`
                    : `${rows.length} of ${totalCount} torrents`}
                </span>
              </TooltipTrigger>
              <TooltipContent className="text-xs">
                Filtering and sorting happen in the browser. rqbit returns the whole list with
                stats in one read, so there is no server-side paging to wait on.
              </TooltipContent>
            </Tooltip>
          </div>
        </div>
      </div>
    </div>
  )
}
