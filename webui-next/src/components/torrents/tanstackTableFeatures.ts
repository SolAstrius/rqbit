/*
 * qui declares these against TanStack Table v9's feature-generic
 * `Table<Features, Data>`. This app is on v8, where the generics are
 * `<TData, TValue>` — the only reason DraggableTableHeader is not a
 * byte-for-byte copy is this one type import.
 */

import type { TorrentRow as TorrentRowData } from "@/lib/derive"
import type { ColumnDef, Header, Row, Table } from "@tanstack/react-table"

export type TorrentTable = Table<TorrentRowData>
export type TorrentRow = Row<TorrentRowData>
export type TorrentTableColumnDef = ColumnDef<TorrentRowData, unknown>
export type TorrentTableHeader = Header<TorrentRowData, unknown>
