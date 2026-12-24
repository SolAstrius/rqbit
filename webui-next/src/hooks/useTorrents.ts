import { api } from "@/lib/api"
import { toRow, type TorrentRow } from "@/lib/derive"
import { useQuery } from "@tanstack/react-query"
import { useMemo, useRef } from "react"

/**
 * rqbit has no delta protocol: `GET /torrents?with_stats=true` returns every
 * torrent with full stats in one read.
 *
 * At ~925 torrents that payload is ~1.2 MB, and re-deriving it naively cost a
 * ~140 ms main-thread block on every poll — one freeze every two seconds, which
 * is exactly what "laggy" feels like. Two things fix it, and both depend on
 * REFERENTIAL STABILITY rather than on doing less work per row:
 *
 *   1. A row whose display fields are unchanged returns the PREVIOUS object.
 *      Most torrents in a real session are idle or paused (915 of 925 here), so
 *      almost every row keeps its identity and the memoized row component skips
 *      re-rendering it.
 *   2. If no row changed at all, the ARRAY identity is kept too, so TanStack
 *      Table does not rebuild its row model and does not re-sort 925 rows.
 */
export const TORRENTS_POLL_MS = 2000

/**
 * Compare the fields the table actually renders. Deliberately not a deep equal:
 * `stats.file_progress` alone is 82k numbers across the session and no list
 * column reads it.
 */
function sameRow(a: TorrentRow, b: TorrentRow): boolean {
  return (
    a.state === b.state &&
    a.progress === b.progress &&
    a.downloaded === b.downloaded &&
    a.uploaded === b.uploaded &&
    a.size === b.size &&
    a.selectedSize === b.selectedSize &&
    a.ratio === b.ratio &&
    a.downloadSpeed === b.downloadSpeed &&
    a.uploadSpeed === b.uploadSpeed &&
    a.etaSeconds === b.etaSeconds &&
    a.peersLive === b.peersLive &&
    a.peersSeen === b.peersSeen &&
    a.peersQueued === b.peersQueued &&
    a.peekPieces === b.peekPieces &&
    a.finishedAt === b.finishedAt &&
    a.name === b.name &&
    a.error === b.error &&
    a.outputFolder === b.outputFolder &&
    a.tags.length === b.tags.length &&
    a.tags.every((t, i) => t === b.tags[i])
  )
}

export function useTorrents() {
  const query = useQuery({
    queryKey: ["torrents"],
    queryFn: () => api.listTorrents(),
    refetchInterval: TORRENTS_POLL_MS,
    refetchOnWindowFocus: true,
    // A poll that lands while the tab is hidden buys nothing and still costs a
    // full re-render when the tab comes back.
    refetchIntervalInBackground: false,
  })

  const cache = useRef(new Map<string, TorrentRow>())
  const previous = useRef<TorrentRow[]>([])

  const rows = useMemo(() => {
    const items = query.data?.torrents
    if (!items) return previous.current

    const next = new Map<string, TorrentRow>()
    let changed = items.length !== previous.current.length

    const result = items.map((item) => {
      const fresh = toRow(item)
      const old = cache.current.get(fresh.infoHash)
      const row = old && sameRow(old, fresh) ? old : fresh
      if (row !== old) changed = true
      next.set(fresh.infoHash, row)
      return row
    })

    cache.current = next
    if (!changed) return previous.current
    previous.current = result
    return result
  }, [query.data])

  return { ...query, rows }
}

export function useSessionStats() {
  return useQuery({
    queryKey: ["session-stats"],
    queryFn: () => api.sessionStats(),
    refetchInterval: TORRENTS_POLL_MS,
    refetchIntervalInBackground: false,
  })
}
