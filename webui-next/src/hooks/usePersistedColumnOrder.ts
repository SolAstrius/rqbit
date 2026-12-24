/*
 * Same signature as qui's hook of this name, so useColumnDnd is a verbatim copy.
 * qui persists column order through its Go backend's client-settings store;
 * there is no backend here, so it goes to localStorage. The merge-with-defaults
 * behaviour (drop stale ids, append new ones) is kept.
 */

import { usePersisted } from "@/hooks/usePersisted"
import type { ColumnOrderState } from "@tanstack/react-table"
import { useCallback, useMemo, type Dispatch, type SetStateAction } from "react"

const STORAGE_KEY = "rqbit-ui-column-order"

function mergeWithDefaults(order: unknown, defaultOrder: ColumnOrderState): ColumnOrderState {
  if (!Array.isArray(order) || order.some((item) => typeof item !== "string")) {
    return [...defaultOrder]
  }
  const missing = defaultOrder.filter((col) => !order.includes(col))
  return missing.length === 0 ? [...order] : [...order, ...missing]
}

export function usePersistedColumnOrder(
  defaultOrder: ColumnOrderState
): [ColumnOrderState, Dispatch<SetStateAction<ColumnOrderState>>] {
  const [raw, setRaw] = usePersisted<ColumnOrderState>(STORAGE_KEY, defaultOrder)

  const order = useMemo(() => mergeWithDefaults(raw, defaultOrder), [raw, defaultOrder])

  const setOrder = useCallback<Dispatch<SetStateAction<ColumnOrderState>>>(
    (update) => setRaw(typeof update === "function" ? update(order) : update),
    [order, setRaw]
  )

  return [order, setOrder]
}
