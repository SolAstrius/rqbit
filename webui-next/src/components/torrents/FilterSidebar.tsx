/*
 * Accordion sections, row grid, checkbox + count layout and the dense/normal
 * spacing switch are qui's FilterSidebar (GPL-2.0-or-later). The facets are
 * rqbit's: state and tags. There is no Categories section because rqbit has no
 * categories, and no Trackers section because rqbit does not expose the tracker
 * list — inventing either would mean showing the user a filter that filters
 * nothing.
 */

import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion"
import { Checkbox } from "@/components/ui/checkbox"
import { ScrollArea } from "@/components/ui/scroll-area"
import { STATE_LABEL, STATE_ORDER, type DisplayState, type TorrentRow } from "@/lib/derive"
import { groupTags, isMachineTag, parseTag } from "@/lib/tags"
import { cn } from "@/lib/utils"
import {
  AlertCircle,
  CircleSlash,
  Download,
  Loader2,
  Lock,
  Pause,
  Tag,
  Upload,
  Zap,
} from "lucide-react"
import { useMemo } from "react"

const STATE_ICON: Record<DisplayState, React.ComponentType<{ className?: string }>> = {
  downloading: Download,
  seeding: Upload,
  idle: Zap,
  checking: Loader2,
  paused: Pause,
  inactive: CircleSlash,
  error: AlertCircle,
}

export interface Filters {
  states: DisplayState[]
  tags: string[]
}

export const EMPTY_FILTERS: Filters = { states: [], tags: [] }

interface Props {
  rows: TorrentRow[]
  filters: Filters
  onFiltersChange: (f: Filters) => void
  dense: boolean
  className?: string
}

export function FilterSidebar({ rows, filters, onFiltersChange, dense, className }: Props) {
  const accordionTriggerClass = dense ? "px-2 py-1" : "px-3 py-2"
  const accordionContentClass = dense ? "px-2 pb-1" : "px-3 pb-2"
  const filterItemClass = dense ? "px-1.5 py-0.5" : "px-2 py-1.5"
  const filterRowClass = "grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-2"

  const { stateCounts, tagCounts } = useMemo(() => {
    const stateCounts = new Map<DisplayState, number>()
    const tagCounts = new Map<string, number>()
    for (const row of rows) {
      stateCounts.set(row.state, (stateCounts.get(row.state) ?? 0) + 1)
      for (const tag of row.tags) tagCounts.set(tag, (tagCounts.get(tag) ?? 0) + 1)
    }
    return { stateCounts, tagCounts }
  }, [rows])

  // Grouped by namespace: five real labels were being buried under one
  // `aa-used:<timestamp>` per download, a set that grows without bound.
  const tagGroups = useMemo(() => groupTags([...tagCounts.keys()]), [tagCounts])
  const hasFilters = filters.states.length > 0 || filters.tags.length > 0

  const toggleState = (state: DisplayState) => {
    const next = filters.states.includes(state)
      ? filters.states.filter((s) => s !== state)
      : [...filters.states, state]
    onFiltersChange({ ...filters, states: next })
  }

  const toggleTag = (tag: string) => {
    const next = filters.tags.includes(tag)
      ? filters.tags.filter((t) => t !== tag)
      : [...filters.tags, tag]
    onFiltersChange({ ...filters, tags: next })
  }

  return (
    <div
      // No display utility in the base list: `flex` here silently beat the
      // caller's `hidden` under tailwind-merge, so the rail rendered at every
      // width and pushed the table off screen.
      className={cn(
        "h-full w-full flex-col xl:max-w-xs xl:flex-shrink-0 xl:border-r xl:bg-muted/10",
        className
      )}
    >
      <ScrollArea className="h-full flex-1 overscroll-contain select-none">
        <div className={dense ? "px-3 py-2" : "p-4"}>
          <div className={cn("flex items-center justify-between", dense ? "mb-2" : "mb-4")}>
            <h3 className="font-semibold">Filters</h3>
            {hasFilters && (
              <button
                onClick={() => onFiltersChange(EMPTY_FILTERS)}
                className="text-xs text-muted-foreground hover:text-foreground shrink-0"
              >
                Clear
              </button>
            )}
          </div>

          <Accordion type="multiple" defaultValue={["status", "tags:labels"]} className={dense ? "space-y-1" : "space-y-2"}>
            <AccordionItem value="status" className="border rounded-lg">
              <AccordionTrigger className={cn(accordionTriggerClass, "hover:no-underline")}>
                <div className="flex items-center justify-between w-full">
                  <span className="text-sm font-medium">Status</span>
                  {filters.states.length > 0 && (
                    <span className="mr-2 text-xs text-muted-foreground tabular-nums">
                      {filters.states.length}
                    </span>
                  )}
                </div>
              </AccordionTrigger>
              <AccordionContent className={accordionContentClass}>
                <div className="flex flex-col">
                  {STATE_ORDER.map((state) => {
                    const Icon = STATE_ICON[state]
                    const active = filters.states.includes(state)
                    return (
                      <label
                        key={state}
                        className={cn(
                          filterRowClass,
                          "rounded w-full min-w-0 cursor-pointer hover:bg-muted",
                          filterItemClass
                        )}
                      >
                        <Checkbox checked={active} onCheckedChange={() => toggleState(state)} />
                        <span className="text-sm flex-1 min-w-0 flex items-center gap-2">
                          <Icon className="h-4 w-4 shrink-0" />
                          <span className="truncate">{STATE_LABEL[state]}</span>
                        </span>
                        <span className="text-xs tabular-nums shrink-0 text-muted-foreground">
                          {stateCounts.get(state) ?? 0}
                        </span>
                      </label>
                    )
                  })}
                </div>
              </AccordionContent>
            </AccordionItem>

            {tagGroups.map((group) => {
              const key = `tags:${group.namespace ?? "labels"}`
              const selectedHere = group.tags.filter((t) => filters.tags.includes(t)).length
              return (
                <AccordionItem key={key} value={key} className="border rounded-lg">
                  <AccordionTrigger className={cn(accordionTriggerClass, "hover:no-underline")}>
                    <div className="flex items-center justify-between w-full">
                      <span className="flex items-center gap-1.5 text-sm font-medium">
                        {group.namespace && <Lock className="h-3 w-3 opacity-50" />}
                        {group.label}
                      </span>
                      <span className="mr-2 text-xs text-muted-foreground tabular-nums">
                        {selectedHere > 0 ? `${selectedHere}/` : ""}
                        {group.tags.length}
                      </span>
                    </div>
                  </AccordionTrigger>
                  <AccordionContent className={accordionContentClass}>
                    <div className="flex flex-col">
                      {group.tags.map((tag) => {
                        const parsed = parseTag(tag)
                        return (
                          <label
                            key={tag}
                            className={cn(
                              filterRowClass,
                              "rounded w-full min-w-0 cursor-pointer hover:bg-muted",
                              filterItemClass
                            )}
                            title={tag}
                          >
                            <Checkbox
                              checked={filters.tags.includes(tag)}
                              onCheckedChange={() => toggleTag(tag)}
                            />
                            <span className="text-sm flex-1 min-w-0 flex items-center gap-2">
                              <Tag className="h-4 w-4 shrink-0" />
                              <span
                                className={cn("truncate", isMachineTag(tag) && "font-mono text-xs")}
                              >
                                {parsed.display}
                              </span>
                            </span>
                            <span className="text-xs tabular-nums shrink-0 text-muted-foreground">
                              {tagCounts.get(tag) ?? 0}
                            </span>
                          </label>
                        )
                      })}
                    </div>
                  </AccordionContent>
                </AccordionItem>
              )
            })}

            {tagGroups.length === 0 && (
              <div className="rounded-lg border px-3 py-2 text-xs text-muted-foreground italic">
                No tags on any torrent
              </div>
            )}
          </Accordion>
        </div>
      </ScrollArea>
    </div>
  )
}

export function applyFilters(rows: TorrentRow[], filters: Filters, search: string): TorrentRow[] {
  const needle = search.trim().toLowerCase()
  return rows.filter((row) => {
    if (filters.states.length > 0 && !filters.states.includes(row.state)) return false
    if (filters.tags.length > 0 && !filters.tags.some((t) => row.tags.includes(t))) return false
    if (needle && !row.name.toLowerCase().includes(needle) && !row.infoHash.includes(needle)) return false
    return true
  })
}
