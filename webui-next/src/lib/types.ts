/*
 * rqbit's own API shapes. Deliberately NOT qBittorrent's `Torrent` struct:
 * nothing here is invented to fill a column that rqbit cannot answer.
 * Mirrors crates/librqbit/src/{api.rs,torrent_state/stats.rs}.
 */

export type TorrentState = "initializing" | "live" | "paused" | "error"

export interface Speed {
  mbps: number
  human_readable: string
}

export interface AggregatePeerStats {
  queued: number
  connecting: number
  live: number
  live_tcp?: number
  live_utp?: number
  live_socks?: number
  seen: number
  dead: number
  not_needed: number
  steals?: number
}

export interface LiveStats {
  snapshot: {
    downloaded_and_checked_bytes: number
    fetched_bytes: number
    uploaded_bytes: number
    downloaded_and_checked_pieces: number
    total_piece_download_ms: number
    peer_stats: AggregatePeerStats
  }
  average_piece_download_time: { secs: number; nanos: number } | null
  download_speed: Speed
  upload_speed: Speed
  time_remaining: { human_readable: string; duration?: { secs: number } } | null
}

export interface TorrentStats {
  state: TorrentState
  error: string | null
  file_progress: number[]
  progress_bytes: number
  uploaded_bytes: number
  /** Bytes of the SELECTED files — what `progress_bytes` is measured against. */
  total_bytes: number
  /** Size of the whole torrent regardless of selection. */
  torrent_bytes?: number
  /** Selection is empty: `finished` is vacuously true, the torrent is idle. */
  nothing_selected?: boolean
  finished: boolean
  ratio: number
  eta_seconds?: number | null
  finished_at?: number | null
  /** Pieces with an outstanding sparse read (peek). */
  peek_pieces?: number
  live: LiveStats | null
}

export interface TorrentFileAttributes {
  symlink: boolean
  hidden: boolean
  padding: boolean
  executable: boolean
}

export interface TorrentFile {
  name: string
  components: string[]
  on_disk_name?: string
  on_disk_components?: string[]
  truncated?: boolean
  length: number
  included: boolean
  attributes: TorrentFileAttributes
}

export interface TorrentListItem {
  id: number
  added_at?: number
  info_hash: string
  name: string | null
  output_folder: string
  total_pieces: number
  tags?: string[]
  stats?: TorrentStats
}

export interface TorrentDetails {
  id?: number
  added_at?: number
  info_hash: string
  name: string | null
  output_folder: string
  total_pieces: number
  tags?: string[]
  files: TorrentFile[]
}

export interface ListTorrentsResponse {
  torrents: TorrentListItem[]
}

export type ConnectionKind = "tcp" | "utp" | "socks"

export interface PeerCounters {
  incoming_connections: number
  fetched_bytes: number
  uploaded_bytes: number
  total_time_connecting_ms: number
  connection_attempts: number
  connections: number
  errors: number
  fetched_chunks: number
  downloaded_and_checked_pieces: number
  total_piece_download_ms: number
  times_stolen_from_me: number
  times_i_stole: number
}

export interface PeerStats {
  counters: PeerCounters
  state: string
  conn_kind: ConnectionKind | null
}

export interface PeerStatsSnapshot {
  peers: Record<string, PeerStats>
}

export interface ConnectionStatSingle {
  attempts: number
  successes: number
  errors: number
}
export interface ConnectionStatsPerFamily {
  v4: ConnectionStatSingle
  v6: ConnectionStatSingle
}
export interface ConnectionStats {
  tcp: ConnectionStatsPerFamily
  utp: ConnectionStatsPerFamily
  socks: ConnectionStatsPerFamily
}

export interface SessionStats {
  counters: {
    fetched_bytes: number
    uploaded_bytes: number
    blocked_incoming: number
    blocked_outgoing: number
  }
  peers: AggregatePeerStats
  connections: ConnectionStats
  download_speed: Speed
  upload_speed: Speed
  uptime_seconds: number
}

export interface LimitsConfig {
  upload_bps?: number | null
  download_bps?: number | null
}

/** Planes over the same piece index. See GET /torrents/{id}/piece_map. */
export interface PieceMap {
  len: number
  /** Bitfields. */
  have: Uint8Array
  selected: Uint8Array
  partial: Uint8Array
  /** One byte per piece: 255 verified, 0 untouched, chunk fraction between. */
  fill?: Uint8Array
  /** One byte per piece: connected peers advertising it, saturating at 255.
   *  Absent when the torrent is not live — which is not the same as zero. */
  availability?: Uint8Array
}

export interface PeekRange {
  offset: number
  len: number
}

export interface PeekResult {
  bytes: Uint8Array
  verified: boolean
  unverifiedRanges: number[]
  waitedMs: number
}

export interface AddTorrentOptions {
  paused?: boolean
  overwrite?: boolean
  output_folder?: string | null
  sub_folder?: string | null
  only_files?: number[] | null
  only_files_regex?: string | null
  list_only?: boolean
  initial_peers?: string[] | null
}

export interface DhtStats {
  id: string
  outstanding_requests: number
  routing_table_size: number
  routing_table_size_v6: number
}

export interface ResolvedFile {
  path: string
  length: number
}

/** Metadata for a magnet that has NOT been added to the session. */
export interface ResolvedMagnet {
  name: string
  files: ResolvedFile[]
  totalLength: number
}
