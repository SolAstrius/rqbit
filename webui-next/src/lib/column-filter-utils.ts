/*
 * The ColumnFilter shape, the unit conversions and getColumnType /
 * getDefaultOperation / getOperations are verbatim from autobrr/qui's
 * lib/column-filter-utils.ts (GPL-2.0-or-later); ColumnFilterPopover is a
 * verbatim copy and is written against exactly this API.
 *
 * What is NOT carried over is qui's `columnFilterToExpr`, which compiles a
 * filter into a qBittorrent expr string ("Ratio > 2", "AddedOn > 1704067200")
 * for its Go backend to evaluate. There is no backend here and no qBittorrent
 * field vocabulary to compile into, so the filter is applied to the row in the
 * browser instead — `matchesColumnFilter` below.
 */

import {
  BOOLEAN_COLUMNS,
  BOOLEAN_OPERATIONS,
  DATE_COLUMNS,
  DATE_OPERATIONS,
  DURATION_COLUMNS,
  ENUM_COLUMNS,
  NUMERIC_COLUMNS,
  NUMERIC_OPERATIONS,
  PERCENTAGE_COLUMNS,
  SIZE_COLUMNS,
  SPEED_COLUMNS,
  STRING_OPERATIONS,
  type ColumnType,
  type DurationUnit,
  type FilterOperation,
  type SizeUnit,
  type SpeedUnit,
} from "@/lib/column-constants"
import type { TorrentRow } from "@/lib/derive"

export interface ColumnFilter {
  columnId: string
  operation: FilterOperation
  value: string
  value2?: string
  sizeUnit?: SizeUnit
  sizeUnit2?: SizeUnit
  speedUnit?: SpeedUnit
  speedUnit2?: SpeedUnit
  durationUnit?: DurationUnit
  durationUnit2?: DurationUnit
  caseSensitive?: boolean
}

const COLUMN_TYPE_MAP = new Map<string, ColumnType>([
  ...NUMERIC_COLUMNS.map((c) => [c, "number"] as const),
  ...SIZE_COLUMNS.map((c) => [c, "size"] as const),
  ...SPEED_COLUMNS.map((c) => [c, "speed"] as const),
  ...DURATION_COLUMNS.map((c) => [c, "duration"] as const),
  ...PERCENTAGE_COLUMNS.map((c) => [c, "percentage"] as const),
  ...DATE_COLUMNS.map((c) => [c, "date"] as const),
  ...BOOLEAN_COLUMNS.map((c) => [c, "boolean"] as const),
  ...ENUM_COLUMNS.map((c) => [c, "enum"] as const),
])

export function convertSizeToBytes(value: number, unit: SizeUnit | SpeedUnit): number {
  const k = 1024
  const unitMultipliers: Record<SizeUnit | SpeedUnit, number> = {
    B: 1,
    KiB: k,
    MiB: k ** 2,
    GiB: k ** 3,
    TiB: k ** 4,
    "B/s": 1,
    "KiB/s": k,
    "MiB/s": k ** 2,
    "GiB/s": k ** 3,
    "TiB/s": k ** 4,
  }
  return Math.floor(value * unitMultipliers[unit])
}

function convertDurationToSeconds(value: number, unit: DurationUnit): number {
  const unitMultipliers: Record<DurationUnit, number> = {
    seconds: 1,
    minutes: 60,
    hours: 3600,
    days: 86400,
  }
  return Math.floor(value * unitMultipliers[unit])
}

function convertDateToTimestamp(dateStr: string): number {
  return Math.floor(new Date(dateStr).getTime() / 1000)
}

export function getColumnType(columnId: string): ColumnType {
  return COLUMN_TYPE_MAP.get(columnId) || "string"
}

export function getDefaultOperation(columnType: ColumnType): FilterOperation {
  switch (columnType) {
    case "size":
    case "speed":
    case "duration":
    case "percentage":
    case "number":
    case "date":
      return "gt"
    case "enum":
    case "boolean":
      return "eq"
    default:
      return "contains"
  }
}

export function getOperations(columnType: ColumnType) {
  switch (columnType) {
    case "size":
    case "speed":
    case "duration":
    case "percentage":
    case "number":
      return NUMERIC_OPERATIONS
    case "date":
      return DATE_OPERATIONS
    case "enum":
    case "boolean":
      return BOOLEAN_OPERATIONS
    default:
      return STRING_OPERATIONS
  }
}

/** Filter operand in the row's own units, or null when the filter is incomplete. */
function operand(filter: ColumnFilter, which: 1 | 2): number | null {
  const raw = which === 1 ? filter.value : filter.value2
  if (raw === undefined || raw === "") return null
  const type = getColumnType(filter.columnId)

  if (type === "date") {
    const ts = convertDateToTimestamp(raw)
    return Number.isNaN(ts) ? null : ts
  }

  const n = Number(raw)
  if (Number.isNaN(n)) return null

  switch (type) {
    case "size":
      return convertSizeToBytes(n, (which === 1 ? filter.sizeUnit : filter.sizeUnit2) ?? "GiB")
    case "speed":
      return convertSizeToBytes(n, (which === 1 ? filter.speedUnit : filter.speedUnit2) ?? "MiB/s")
    case "duration":
      return convertDurationToSeconds(
        n,
        (which === 1 ? filter.durationUnit : filter.durationUnit2) ?? "minutes"
      )
    case "percentage":
      return n / 100
    default:
      return n
  }
}

function compare(actual: number, filter: ColumnFilter): boolean {
  const a = operand(filter, 1)
  if (a === null) return true
  switch (filter.operation) {
    case "eq": return actual === a
    case "ne": return actual !== a
    case "gt": return actual > a
    case "ge": return actual >= a
    case "lt": return actual < a
    case "le": return actual <= a
    case "between": {
      const b = operand(filter, 2)
      return b === null ? actual >= a : actual >= a && actual <= b
    }
    default: return true
  }
}

function compareString(actual: string, filter: ColumnFilter): boolean {
  const cs = filter.caseSensitive ?? false
  const hay = cs ? actual : actual.toLowerCase()
  const needle = cs ? filter.value : filter.value.toLowerCase()
  if (needle === "") return true
  switch (filter.operation) {
    case "eq": return hay === needle
    case "ne": return hay !== needle
    case "contains": return hay.includes(needle)
    case "notContains": return !hay.includes(needle)
    case "startsWith": return hay.startsWith(needle)
    case "endsWith": return hay.endsWith(needle)
    default: return true
  }
}

/** Evaluate one column filter against one row. Unknown columns never exclude. */
export function matchesColumnFilter(row: TorrentRow, filter: ColumnFilter): boolean {
  const value = (row as unknown as Record<string, unknown>)[filter.columnId]
  const type = getColumnType(filter.columnId)

  if (type === "boolean") {
    const want = filter.value === "true"
    return filter.operation === "ne" ? Boolean(value) !== want : Boolean(value) === want
  }
  if (type === "enum" || type === "string") {
    if (Array.isArray(value)) return compareString(value.join(", "), filter)
    return compareString(String(value ?? ""), filter)
  }
  if (value === null || value === undefined) return false
  return compare(Number(value), filter)
}

export function matchesColumnFilters(row: TorrentRow, filters: ColumnFilter[]): boolean {
  return filters.every((f) => matchesColumnFilter(row, f))
}
