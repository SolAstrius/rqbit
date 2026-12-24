/*
 * qui's ViewMode vocabulary, minus the mobile modes this app does not ship.
 * DraggableTableHeader imports the type; the dense/normal switch drives the
 * same header heights and cell padding it does in qui.
 */

import { usePersisted } from "@/hooks/usePersisted"

export type ViewMode = "normal" | "dense" | "compact"

export function usePersistedViewMode() {
  return usePersisted<ViewMode>("rqbit-ui-view-mode", "normal")
}
