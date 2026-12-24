/*
 * The display model.
 *
 * This is where the port stops being a port. qui's frontend is built on
 * qBittorrent's `Torrent` struct — 47 fields, most of them required, many of
 * which rqbit has no answer for. Rather than fabricate `availability`,
 * `popularity`, `priority` or `seen_complete` to satisfy a column, the display
 * row carries only what rqbit actually knows, and the table only offers columns
 * for those.
 *
 * The one piece of real interpretation lives in `deriveState`: rqbit's state
 * enum is four values about the SESSION (initializing/live/paused/error) and
 * says nothing about whether the torrent is downloading or seeding. That is a
 * function of `finished` and `nothing_selected`, and getting it wrong is how
 * the Flood adapter once reported a 1.5 GB torrent as "Done, 0 bytes".
 */

import type { TorrentListItem, TorrentStats } from "@/lib/types"

export type DisplayState =
  | "downloading"
  | "seeding"
  | "idle"
  | "checking"
  | "paused"
  | "inactive"
  | "error"

export interface TorrentRow {
  id: number
  infoHash: string
  name: string
  outputFolder: string
  totalPieces: number
  tags: string[]

  state: DisplayState
  error: string | null
  /** Bytes of the whole torrent, NOT of the selection. */
  size: number
  /** Bytes of the selected files — the denominator of `progress`. */
  selectedSize: number
  downloaded: number
  uploaded: number
  /** 0..1 against the selection; 0 for a torrent that selected nothing. */
  progress: number
  ratio: number
  etaSeconds: number | null
  finishedAt: number | null
  downloadSpeed: number
  uploadSpeed: number
  peersLive: number
  peersSeen: number
  peersQueued: number
  /** Outstanding sparse reads. Non-zero explains peers on a "finished" torrent. */
  peekPieces: number
  nothingSelected: boolean
  hasStats: boolean
}

const MIB = 1024 * 1024

function speedBytes(mbps: number | undefined): number {
  return mbps === undefined ? 0 : mbps * MIB
}

export function deriveState(stats: TorrentStats | undefined): DisplayState {
  if (!stats) return "idle"
  if (stats.state === "error") return "error"
  // Nothing selected: rqbit calls this finished because nothing was asked for.
  // It is inactive, not complete — reporting it as seeding would claim a torrent
  // that downloaded nothing is sharing something.
  if (stats.nothing_selected) return "inactive"
  if (stats.state === "paused") return "paused"
  if (stats.state === "initializing") return "checking"
  if (stats.finished) {
    return speedBytes(stats.live?.upload_speed.mbps) > 0 ? "seeding" : "idle"
  }
  return "downloading"
}

export const STATE_LABEL: Record<DisplayState, string> = {
  downloading: "Downloading",
  seeding: "Seeding",
  idle: "Idle",
  checking: "Checking",
  paused: "Paused",
  inactive: "Nothing selected",
  error: "Error",
}

export function toRow(item: TorrentListItem): TorrentRow {
  const s = item.stats
  const selectedSize = s?.total_bytes ?? 0
  // torrent_bytes is the real size; total_bytes is only what is selected. Using
  // the latter as "size" makes a partially-selected torrent look tiny.
  const size = s?.torrent_bytes || selectedSize
  const downloaded = s?.progress_bytes ?? 0
  const nothingSelected = Boolean(s?.nothing_selected)

  return {
    id: item.id,
    infoHash: item.info_hash,
    name: item.name ?? item.info_hash,
    outputFolder: item.output_folder,
    totalPieces: item.total_pieces,
    tags: item.tags ?? [],

    state: deriveState(s),
    error: s?.error ?? null,
    size,
    selectedSize,
    downloaded,
    uploaded: s?.uploaded_bytes ?? 0,
    progress: nothingSelected || !selectedSize ? 0 : Math.min(downloaded / selectedSize, 1),
    ratio: s?.ratio ?? 0,
    etaSeconds: s?.eta_seconds ?? null,
    finishedAt: s?.finished_at ?? null,
    downloadSpeed: speedBytes(s?.live?.download_speed.mbps),
    uploadSpeed: speedBytes(s?.live?.upload_speed.mbps),
    peersLive: s?.live?.snapshot.peer_stats.live ?? 0,
    peersSeen: s?.live?.snapshot.peer_stats.seen ?? 0,
    peersQueued: s?.live?.snapshot.peer_stats.queued ?? 0,
    peekPieces: s?.peek_pieces ?? 0,
    nothingSelected,
    hasStats: Boolean(s),
  }
}

/** Sidebar buckets. Kept in the same order the sidebar renders them. */
export const STATE_ORDER: DisplayState[] = [
  "downloading",
  "seeding",
  "idle",
  "checking",
  "paused",
  "inactive",
  "error",
]
