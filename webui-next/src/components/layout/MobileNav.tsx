/*
 * Bottom navigation for phone-width screens, after qui's MobileFooterNav
 * (GPL-2.0-or-later): a fixed bar sitting above the home indicator, icons over
 * labels, the active item tinted with the primary colour.
 */

import { cn } from "@/lib/utils"
import { Gauge, ListTree, Radio, SlidersHorizontal } from "lucide-react"
import type { Page } from "./Sidebar"

const items: Array<{ id: Page; title: string; icon: React.ComponentType<{ className?: string }> }> = [
  { id: "torrents", title: "Torrents", icon: ListTree },
  { id: "session", title: "Session", icon: Gauge },
  { id: "peers", title: "Transport", icon: Radio },
]

export function MobileNav({
  page,
  onNavigate,
  onOpenFilters,
  activeFilterCount,
}: {
  page: Page
  onNavigate: (p: Page) => void
  onOpenFilters: () => void
  activeFilterCount: number
}) {
  return (
    <nav
      className="flex flex-shrink-0 items-stretch border-t bg-sidebar"
      style={{ paddingBottom: "env(safe-area-inset-bottom)" }}
    >
      {items.map((item) => {
        const Icon = item.icon
        const isActive = page === item.id
        return (
          <button
            key={item.id}
            onClick={() => onNavigate(item.id)}
            className={cn(
              "flex flex-1 flex-col items-center gap-0.5 py-2 text-[10px] font-medium transition-colors",
              isActive ? "text-primary" : "text-sidebar-foreground/60"
            )}
          >
            <Icon className="h-5 w-5" />
            {item.title}
          </button>
        )
      })}
      <button
        onClick={onOpenFilters}
        className={cn(
          "relative flex flex-1 flex-col items-center gap-0.5 py-2 text-[10px] font-medium transition-colors",
          activeFilterCount > 0 ? "text-primary" : "text-sidebar-foreground/60"
        )}
      >
        <SlidersHorizontal className="h-5 w-5" />
        Filters
        {activeFilterCount > 0 && (
          <span className="absolute right-[22%] top-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[9px] font-semibold text-primary-foreground tabular-nums">
            {activeFilterCount}
          </span>
        )}
      </button>
    </nav>
  )
}
