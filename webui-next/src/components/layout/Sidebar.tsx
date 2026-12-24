/*
 * Layout, spacing and class vocabulary follow autobrr/qui's Sidebar
 * (GPL-2.0-or-later). The contents are rqbit's: one session, no instances.
 */

import { Button } from "@/components/ui/button"
import { Separator } from "@/components/ui/separator"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { useSessionStats } from "@/hooks/useTorrents"
import { useTheme } from "@/hooks/useTheme"
import { cn, formatBytes, formatDuration, formatSpeed } from "@/lib/utils"
import {
  Activity,
  ChevronDown,
  ChevronUp,
  Code,
  Gauge,
  ListTree,
  Moon,
  Radio,
  Sun,
} from "lucide-react"

export type Page = "torrents" | "session" | "peers"

export const navigation: Array<{ id: Page; title: string; icon: React.ComponentType<{ className?: string }> }> = [
  { id: "torrents", title: "Torrents", icon: ListTree },
  { id: "session", title: "Session", icon: Gauge },
  { id: "peers", title: "Transport", icon: Radio },
]

export function Sidebar({ page, onNavigate }: { page: Page; onNavigate: (p: Page) => void }) {
  const { data: stats } = useSessionStats()
  const { resolved, setTheme } = useTheme()

  return (
    <div className="flex h-full w-64 flex-col border-r bg-sidebar border-sidebar-border">
      <div className="p-6">
        <h2 className="flex items-center gap-2 text-lg font-semibold text-sidebar-foreground">
          <Activity className="h-5 w-5" />
          rqbit
        </h2>
      </div>

      <nav className="flex flex-1 min-h-0 flex-col overflow-y-auto px-3">
        <div className="space-y-1">
          {navigation.map((item) => {
            const Icon = item.icon
            const isActive = page === item.id
            return (
              <button
                key={item.id}
                onClick={() => onNavigate(item.id)}
                className={cn(
                  "flex w-full items-center gap-3 rounded-md px-3 py-2 text-sm font-medium transition-all duration-200 ease-out",
                  isActive
                    ? "bg-sidebar-primary text-sidebar-primary-foreground"
                    : "text-sidebar-foreground hover:bg-sidebar-accent hover:text-sidebar-accent-foreground"
                )}
              >
                <Icon className="h-4 w-4" />
                {item.title}
              </button>
            )
          })}
        </div>

        <Separator className="my-4" />

        <p className="px-3 text-xs font-semibold uppercase tracking-wider text-sidebar-foreground/70">
          Session
        </p>
        <div className="mt-2 space-y-2 px-3 text-sm">
          <div className="flex items-center gap-2 text-sidebar-foreground">
            <ChevronDown className="h-3.5 w-3.5 text-sidebar-foreground/50" />
            <span className="tabular-nums">{formatSpeed(stats ? stats.download_speed.mbps * 1024 * 1024 : 0)}</span>
            <span className="ml-auto text-xs text-sidebar-foreground/50 tabular-nums">
              {formatBytes(stats?.counters.fetched_bytes ?? 0)}
            </span>
          </div>
          <div className="flex items-center gap-2 text-sidebar-foreground">
            <ChevronUp className="h-3.5 w-3.5 text-sidebar-foreground/50" />
            <span className="tabular-nums">{formatSpeed(stats ? stats.upload_speed.mbps * 1024 * 1024 : 0)}</span>
            <span className="ml-auto text-xs text-sidebar-foreground/50 tabular-nums">
              {formatBytes(stats?.counters.uploaded_bytes ?? 0)}
            </span>
          </div>
          <div className="flex items-center justify-between text-xs text-sidebar-foreground/50">
            <span>peers live</span>
            <span className="tabular-nums">{stats?.peers.live ?? 0}</span>
          </div>
          <div className="flex items-center justify-between text-xs text-sidebar-foreground/50">
            <span>uptime</span>
            <span className="tabular-nums">{formatDuration(stats?.uptime_seconds ?? 0)}</span>
          </div>
        </div>
      </nav>

      <div className="flex-shrink-0 p-3">
        <Separator className="mx-3 mb-3" />
        <div className="flex items-center justify-between px-3 pb-3">
          <div className="flex flex-col gap-1 text-[10px] text-sidebar-foreground/40 select-none">
            <span className="font-medium text-sidebar-foreground/50">rqbit webui-next</span>
            <span>design after autobrr/qui</span>
          </div>
          <div className="flex items-center gap-0.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-6 w-6 text-sidebar-foreground/40 hover:text-sidebar-foreground"
                  onClick={() => setTheme(resolved === "dark" ? "light" : "dark")}
                >
                  {resolved === "dark" ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top" className="text-xs">
                Toggle theme
              </TooltipContent>
            </Tooltip>
            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6 text-sidebar-foreground/40 hover:text-sidebar-foreground"
              asChild
            >
              <a href="https://github.com/ikatson/rqbit" target="_blank" rel="noopener noreferrer" aria-label="rqbit on GitHub">
                <Code className="h-3.5 w-3.5" />
              </a>
            </Button>
          </div>
        </div>
      </div>
    </div>
  )
}
