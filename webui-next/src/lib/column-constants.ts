/*
 * Types, operation lists and unit vocabulary are verbatim from autobrr/qui's
 * lib/column-constants.ts (GPL-2.0-or-later) — ColumnFilterPopover is a verbatim
 * copy and depends on them.
 *
 * The COLUMN LISTS are not qui's. Theirs are `as const satisfies readonly
 * (keyof Torrent)[]` over qBittorrent's struct; these are keyed to TorrentRow,
 * which only carries what rqbit answers. That is the whole boundary of this
 * port: the design comes across, the data model does not.
 */

import type { TorrentRow } from "@/lib/derive"

export const NUMERIC_COLUMNS = [
  "ratio",
  "peersLive",
  "peersSeen",
  "peersQueued",
  "peekPieces",
  "totalPieces",
] as const satisfies readonly (keyof TorrentRow)[]

export const SIZE_COLUMNS = [
  "size",
  "selectedSize",
  "downloaded",
  "uploaded",
] as const satisfies readonly (keyof TorrentRow)[]

export const SPEED_COLUMNS = [
  "downloadSpeed",
  "uploadSpeed",
] as const satisfies readonly (keyof TorrentRow)[]

export const DURATION_COLUMNS = [
  "etaSeconds",
] as const satisfies readonly (keyof TorrentRow)[]

export const PERCENTAGE_COLUMNS = [
  "progress",
] as const satisfies readonly (keyof TorrentRow)[]

export const DATE_COLUMNS = [
  "finishedAt",
] as const satisfies readonly (keyof TorrentRow)[]

export const BOOLEAN_COLUMNS = [
  "nothingSelected",
] as const satisfies readonly (keyof TorrentRow)[]

export const ENUM_COLUMNS = [
  "state",
] as const satisfies readonly (keyof TorrentRow)[]


export type ColumnType =
  "number"
  | "size"
  | "speed"
  | "duration"
  | "percentage"
  | "date"
  | "boolean"
  | "enum"
  | "string"

export type FilterOperation =
  | "eq" // equals
  | "ne" // not equals
  | "gt" // greater than
  | "ge" // greater than or equal
  | "lt" // less than
  | "le" // less than or equal
  | "between"
  | "contains"
  | "notContains"
  | "startsWith"
  | "endsWith"

export type SizeUnit =
  "B"
  | "KiB"
  | "MiB"
  | "GiB"
  | "TiB"

export type SpeedUnit =
  "B/s"
  | "KiB/s"
  | "MiB/s"
  | "GiB/s"
  | "TiB/s"

export type DurationUnit =
  "seconds"
  | "minutes"
  | "hours"
  | "days"

export const NUMERIC_OPERATIONS: { value: FilterOperation; label: string }[] = [
  { value: "eq", label: "Equal to" },
  { value: "ne", label: "Not equal to" },
  { value: "gt", label: "Greater than" },
  { value: "ge", label: "Greater than or equal" },
  { value: "lt", label: "Less than" },
  { value: "le", label: "Less than or equal" },
  { value: "between", label: "Between" },
]

export const STRING_OPERATIONS: { value: FilterOperation; label: string }[] = [
  { value: "eq", label: "Equals" },
  { value: "ne", label: "Not equals" },
  { value: "contains", label: "Contains" },
  { value: "notContains", label: "Does not contain" },
  { value: "startsWith", label: "Starts with" },
  { value: "endsWith", label: "Ends with" },
]

export const DATE_OPERATIONS: { value: FilterOperation; label: string }[] = [
  { value: "eq", label: "On" },
  { value: "gt", label: "After" },
  { value: "lt", label: "Before" },
  { value: "between", label: "Between" },
]

export const BOOLEAN_OPERATIONS: { value: FilterOperation; label: string }[] = [
  { value: "eq", label: "Is" },
  { value: "ne", label: "Is not" },
]
