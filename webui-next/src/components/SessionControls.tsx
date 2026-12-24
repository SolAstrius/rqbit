/*
 * Global rate limits and DHT health.
 *
 * rqbit's limits are session-wide only — there is no per-torrent update
 * endpoint — so this is the whole of the throttling UI, and it says so rather
 * than implying a per-torrent control exists somewhere else.
 */

import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { api } from "@/lib/api"
import { formatSpeed } from "@/lib/utils"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Loader2 } from "lucide-react"
import { useEffect, useState } from "react"
import { toast } from "sonner"

/** rqbit speaks bytes/sec; people think in MiB/s. Empty means unlimited. */
const MIB = 1024 * 1024
const toField = (bps: number | null | undefined) =>
  bps == null || bps === 0 ? "" : String(+(bps / MIB).toFixed(2))
const toBps = (field: string) => {
  const n = Number(field)
  return field.trim() === "" || !Number.isFinite(n) || n <= 0 ? null : Math.round(n * MIB)
}

export function RateLimits() {
  const queryClient = useQueryClient()
  const { data, isLoading } = useQuery({ queryKey: ["limits"], queryFn: () => api.limits() })
  const [down, setDown] = useState("")
  const [up, setUp] = useState("")

  useEffect(() => {
    if (!data) return
    setDown(toField(data.download_bps))
    setUp(toField(data.upload_bps))
  }, [data])

  const save = useMutation({
    mutationFn: () => api.setLimits({ download_bps: toBps(down), upload_bps: toBps(up) }),
    onSuccess: () => {
      toast.success("Rate limits updated")
      void queryClient.invalidateQueries({ queryKey: ["limits"] })
    },
    onError: (e: Error) => toast.error(`Could not set limits: ${e.message}`),
  })

  return (
    <section>
      <h2 className="mb-1 text-sm font-semibold">Rate limits</h2>
      <p className="mb-3 text-xs text-muted-foreground">
        Session-wide, in MiB/s. Leave a field empty for unlimited. rqbit has no per-torrent limit
        endpoint, so this applies to everything at once.
      </p>
      <div className="flex flex-wrap items-end gap-3 rounded-lg border p-4">
        <div className="space-y-1.5">
          <Label className="text-xs">Download</Label>
          <Input
            value={down}
            onChange={(e) => setDown(e.target.value)}
            placeholder="unlimited"
            className="h-9 w-32 font-mono text-xs"
            disabled={isLoading}
          />
        </div>
        <div className="space-y-1.5">
          <Label className="text-xs">Upload</Label>
          <Input
            value={up}
            onChange={(e) => setUp(e.target.value)}
            placeholder="unlimited"
            className="h-9 w-32 font-mono text-xs"
            disabled={isLoading}
          />
        </div>
        <Button className="h-9" onClick={() => save.mutate()} disabled={save.isPending || isLoading}>
          {save.isPending && <Loader2 className="mr-2 h-4 w-4 animate-spin" />}
          Apply
        </Button>
        <span className="ml-auto text-xs text-muted-foreground">
          now: {data?.download_bps ? formatSpeed(data.download_bps) : "unlimited"} down ·{" "}
          {data?.upload_bps ? formatSpeed(data.upload_bps) : "unlimited"} up
        </span>
      </div>
    </section>
  )
}

export function DhtPanel() {
  const { data, error } = useQuery({
    queryKey: ["dht-stats"],
    queryFn: () => api.dhtStats(),
    refetchInterval: 5000,
    retry: false,
  })

  if (error) {
    return (
      <section>
        <h2 className="mb-1 text-sm font-semibold">DHT</h2>
        <p className="rounded-lg border p-4 text-xs text-muted-foreground">
          DHT is disabled on this session.
        </p>
      </section>
    )
  }

  return (
    <section>
      <h2 className="mb-3 text-sm font-semibold">DHT</h2>
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {[
          { label: "Routing table (v4)", value: data?.routing_table_size ?? "—" },
          { label: "Routing table (v6)", value: data?.routing_table_size_v6 ?? "—" },
          { label: "Outstanding requests", value: data?.outstanding_requests ?? "—" },
          { label: "Node ID", value: data?.id ? `${data.id.slice(0, 10)}…` : "—" },
        ].map((card) => (
          <div key={card.label} className="rounded-lg border bg-card p-4">
            <p className="text-xs text-muted-foreground">{card.label}</p>
            <p className="mt-1 truncate font-mono text-lg font-semibold tabular-nums">
              {String(card.value)}
            </p>
          </div>
        ))}
      </div>
    </section>
  )
}
