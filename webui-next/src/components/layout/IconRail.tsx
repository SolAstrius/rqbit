/*
 * Icon-only navigation for the foldable layout.
 *
 * The full sidebar is 256px. On a ~950px-wide square screen that is 27% of the
 * width spent on four labels, and the table needs every pixel it can get for
 * torrent names. This rail is 56px and keeps the same active treatment
 * (`bg-sidebar-primary`) and hover states, with the labels moved into tooltips
 * and the session speeds moved into the header strip.
 */

import { Button } from "@/components/ui/button"
import { Separator } from "@/components/ui/separator"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { useTheme } from "@/hooks/useTheme"
import { cn } from "@/lib/utils"
import { Activity, Moon, SlidersHorizontal, Sun } from "lucide-react"
import { navigation, type Page } from "./Sidebar"

export function IconRail({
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
  const { resolved, setTheme } = useTheme()

  return (
    <div className="flex h-full w-14 flex-shrink-0 flex-col items-center border-r border-sidebar-border bg-sidebar py-3">
      <Activity className="mb-3 h-5 w-5 text-sidebar-foreground" />
      <Separator className="mb-3 w-8" />

      <nav className="flex flex-1 flex-col items-center gap-1">
        {navigation.map((item) => {
          const Icon = item.icon
          const isActive = page === item.id
          return (
            <Tooltip key={item.id}>
              <TooltipTrigger asChild>
                <button
                  onClick={() => onNavigate(item.id)}
                  aria-label={item.title}
                  className={cn(
                    "flex h-10 w-10 items-center justify-center rounded-md transition-all duration-200 ease-out",
                    isActive
                      ? "bg-sidebar-primary text-sidebar-primary-foreground"
                      : "text-sidebar-foreground hover:bg-sidebar-accent hover:text-sidebar-accent-foreground"
                  )}
                >
                  <Icon className="h-4 w-4" />
                </button>
              </TooltipTrigger>
              <TooltipContent side="right">{item.title}</TooltipContent>
            </Tooltip>
          )
        })}

        {page === "torrents" && (
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                onClick={onOpenFilters}
                aria-label="Filters"
                className={cn(
                  "relative flex h-10 w-10 items-center justify-center rounded-md transition-all duration-200 ease-out",
                  activeFilterCount > 0
                    ? "text-primary"
                    : "text-sidebar-foreground hover:bg-sidebar-accent hover:text-sidebar-accent-foreground"
                )}
              >
                <SlidersHorizontal className="h-4 w-4" />
                {activeFilterCount > 0 && (
                  <span className="absolute right-1 top-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-primary px-1 text-[9px] font-semibold tabular-nums text-primary-foreground">
                    {activeFilterCount}
                  </span>
                )}
              </button>
            </TooltipTrigger>
            <TooltipContent side="right">Filters</TooltipContent>
          </Tooltip>
        )}
      </nav>

      <Button
        variant="ghost"
        size="icon"
        className="h-8 w-8 text-sidebar-foreground/40 hover:text-sidebar-foreground"
        onClick={() => setTheme(resolved === "dark" ? "light" : "dark")}
        aria-label="Toggle theme"
      >
        {resolved === "dark" ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
      </Button>
    </div>
  )
}
