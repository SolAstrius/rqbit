/*
 * rqbit HTTP API client. Talks to rqbit directly — there is no server-side
 * companion, no /api/v2 shim, and no delta protocol: the list endpoint returns
 * every torrent with its stats in one read, which is cheap enough to poll.
 */

import type {
  AddTorrentOptions,
  DhtStats,
  ResolvedFile,
  ResolvedMagnet,
  ListTorrentsResponse,
  LimitsConfig,
  PeekRange,
  PeekResult,
  PeerStatsSnapshot,
  PieceMap,
  SessionStats,
  TorrentDetails,
  TorrentStats,
} from "@/lib/types"

/** Vite proxies /api -> the rqbit root in dev; in production the app is served by rqbit itself. */
export const API_BASE = import.meta.env.DEV ? "/api" : "."

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status?: number,
    readonly path?: string
  ) {
    super(message)
    this.name = "ApiError"
  }
}

async function raise(resp: Response, path: string): Promise<never> {
  let detail = ""
  try {
    const text = await resp.text()
    try {
      const parsed = JSON.parse(text)
      detail = parsed.human_readable ?? parsed.error ?? text
    } catch {
      detail = text
    }
  } catch {
    /* body already consumed or unreadable */
  }
  throw new ApiError(detail || resp.statusText, resp.status, path)
}

async function req<T>(path: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(`${API_BASE}${path}`, init)
  if (!resp.ok) await raise(resp, path)
  if (resp.status === 204) return undefined as T
  const text = await resp.text()
  return (text ? JSON.parse(text) : undefined) as T
}

async function post(path: string, body?: unknown): Promise<void> {
  await req<unknown>(path, {
    method: "POST",
    headers: body === undefined ? undefined : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
}


export const api = {
  /**
   * `file_progress=false` drops the per-file progress array from every torrent
   * — ~40% of the response body on a large session, and nothing in the list
   * view reads it. Older rqbit builds ignore the unknown query parameter and
   * send the fat payload, which still renders correctly.
   */
  listTorrents: (): Promise<ListTorrentsResponse> =>
    req("/torrents?with_stats=true&file_progress=false"),

  torrentDetails: (id: number | string): Promise<TorrentDetails> =>
    req(`/torrents/${id}`),

  peerStats: (id: number | string, state: "live" | "all" = "live"): Promise<PeerStatsSnapshot> =>
    req(`/torrents/${id}/peer_stats?state=${state}`),

  sessionStats: (): Promise<SessionStats> => req("/stats"),

  /**
   * Per-torrent stats. Unlike the list, this always carries `file_progress` —
   * dropping it is a list-only optimisation, and the details pane wants it.
   */
  torrentStats: (id: number | string): Promise<TorrentStats> => req(`/torrents/${id}/stats/v1`),

  limits: (): Promise<LimitsConfig> => req("/torrents/limits"),
  setLimits: (limits: LimitsConfig) => post("/torrents/limits", limits),

  pause: (id: number | string) => post(`/torrents/${id}/pause`),
  start: (id: number | string) => post(`/torrents/${id}/start`),
  /** Remove from the session, leave the files on disk. */
  forget: (id: number | string) => post(`/torrents/${id}/forget`),
  /** Remove from the session AND delete the files. */
  remove: (id: number | string) => post(`/torrents/${id}/delete`),
  updateOnlyFiles: (id: number | string, only_files: number[]) =>
    post(`/torrents/${id}/update_only_files`, { only_files }),
  updateTags: (id: number | string, tags: string[]) =>
    post(`/torrents/${id}/update_tags`, { tags }),
  /** rqbit takes newline-separated "ip:port" as text/plain here, not JSON. */
  addPeers: async (id: number | string, peers: string[]) => {
    await req<unknown>(`/torrents/${id}/add_peers`, {
      method: "POST",
      headers: { "Content-Type": "text/plain" },
      body: peers.join("\n"),
    })
  },

  /**
   * Four bitfield planes over the piece index, packed back-to-back as
   * application/octet-stream: have, selected, partial. "partial" is the plane
   * qBittorrent has no value for — chunks on disk that were never hash-checked,
   * which is exactly what a peek leaves behind.
   */
  async pieceMap(id: number | string, extras = true): Promise<PieceMap> {
    const qs = extras ? "?fill=true&availability=true" : ""
    const resp = await fetch(`${API_BASE}/torrents/${id}/piece_map${qs}`, {
      headers: { Accept: "application/octet-stream" },
    })
    if (!resp.ok) await raise(resp, `/torrents/${id}/piece_map`)
    const len = Number(resp.headers.get("x-bitfield-len") ?? "0")
    const buf = new Uint8Array(await resp.arrayBuffer())

    // Bitfield planes first, then one byte per piece for each plane named in
    // x-byte-planes. A plane the server chose not to send is absent from both,
    // so its absence is meaningful rather than a row of zeros.
    const bitfieldBytes = Math.ceil(len / 8)
    const have = buf.subarray(0, bitfieldBytes)
    const selected = buf.subarray(bitfieldBytes, bitfieldBytes * 2)
    const partial = buf.subarray(bitfieldBytes * 2, bitfieldBytes * 3)

    const bytePlanes = (resp.headers.get("x-byte-planes") ?? "")
      .split(",")
      .filter(Boolean)
    let off = bitfieldBytes * 3
    const out: PieceMap = { len, have, selected, partial }
    for (const name of bytePlanes) {
      const plane = buf.subarray(off, off + len)
      off += len
      if (name === "fill") out.fill = plane
      else if (name === "availability") out.availability = plane
    }
    return out
  },

  /**
   * Sparse read: fetch only the 16 KiB chunks covering `ranges` of one file.
   * Nothing is downloaded beyond those chunks and the bytes may be UNVERIFIED —
   * the response headers say which ranges were not hash-checked.
   */
  async peek(
    id: number | string,
    fileId: number,
    ranges: PeekRange[],
    timeoutMs = 60_000
  ): Promise<PeekResult> {
    const resp = await fetch(`${API_BASE}/torrents/${id}/peek`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        file_id: fileId,
        ranges: ranges.map((r) => [r.offset, r.len]),
        timeout_ms: timeoutMs,
      }),
    })
    if (!resp.ok) await raise(resp, `/torrents/${id}/peek`)
    let unverifiedRanges: number[] = []
    try {
      unverifiedRanges = JSON.parse(resp.headers.get("x-rqbit-unverified-ranges") ?? "[]")
    } catch {
      /* header absent on older servers */
    }
    return {
      bytes: new Uint8Array(await resp.arrayBuffer()),
      verified: resp.headers.get("x-rqbit-verified") === "true",
      unverifiedRanges,
      waitedMs: Number(resp.headers.get("x-rqbit-waited-ms") ?? "0"),
    }
  },

  async addTorrent(
    source: string | File,
    opts: AddTorrentOptions = {}
  ): Promise<{ id: number | null; details: TorrentDetails; output_folder: string }> {
    const params = new URLSearchParams()
    if (opts.overwrite !== undefined) params.set("overwrite", String(opts.overwrite))
    if (opts.output_folder) params.set("output_folder", opts.output_folder)
    if (opts.sub_folder) params.set("sub_folder", opts.sub_folder)
    if (opts.only_files_regex) params.set("only_files_regex", opts.only_files_regex)
    if (opts.only_files) params.set("only_files", opts.only_files.join(","))
    if (opts.list_only) params.set("list_only", "true")
    if (opts.initial_peers?.length) params.set("initial_peers", opts.initial_peers.join(","))
    if (typeof source === "string") params.set("is_url", "true")

    const qs = params.toString()
    return req(`/torrents${qs ? `?${qs}` : ""}`, {
      method: "POST",
      body: source,
    })
  },

  /**
   * Resolve a magnet/URL to its metadata WITHOUT adopting the torrent.
   * rqbit adds it `list_only`, so nothing is written and nothing is kept.
   * The JSON form is the raw bencode tree, hence the defensive unpacking.
   */
  async resolveMagnet(url: string): Promise<ResolvedMagnet> {
    const resp = await fetch(`${API_BASE}/torrents/resolve_magnet`, {
      method: "POST",
      headers: { Accept: "application/json" },
      body: url,
    })
    if (!resp.ok) await raise(resp, "/torrents/resolve_magnet")
    const raw = (await resp.json()) as Record<string, unknown>
    const info = (raw.info ?? {}) as Record<string, unknown>
    const name = typeof info.name === "string" ? info.name : "(unnamed)"

    const rawFiles = Array.isArray(info.files) ? (info.files as Record<string, unknown>[]) : null
    const files: ResolvedFile[] = rawFiles
      ? rawFiles.map((f) => ({
          path: Array.isArray(f.path) ? (f.path as string[]).join("/") : String(f.path ?? ""),
          length: Number(f.length ?? 0),
        }))
      : [{ path: name, length: Number(info.length ?? 0) }]

    return { name, files, totalLength: files.reduce((a, f) => a + f.length, 0) }
  },

  dhtStats: (): Promise<DhtStats> => req("/dht/stats"),

  streamLogsUrl: () => `${API_BASE}/stream_logs`,

  streamUrl: (id: number | string, fileId: number, filename?: string | null) =>
    `${API_BASE}/torrents/${id}/stream/${fileId}${filename ? `/${encodeURIComponent(filename)}` : ""}`,

  playlistUrl: (id?: number | string) =>
    id === undefined ? `${API_BASE}/torrents/playlist` : `${API_BASE}/torrents/${id}/playlist`,

  metadataUrl: (id: number | string) => `${API_BASE}/torrents/${id}/metadata`,
}

export function bitGet(plane: Uint8Array, index: number): boolean {
  // rqbit stores piece bitfields as bitvec BitBox<u8, Msb0> (crates/librqbit/src/bitv.rs),
  // so bit 0 of a byte is its HIGH bit — same convention as the BitTorrent wire bitfield.
  return (plane[index >> 3] & (0x80 >> (index & 7))) !== 0
}
