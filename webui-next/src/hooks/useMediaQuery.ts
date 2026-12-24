/*
 * Copyright (c) 2025-2026, s0up and the autobrr contributors.
 * SPDX-License-Identifier: GPL-2.0-or-later
 */

import { useSyncExternalStore } from "react"

/**
 * Subscribe to a media query and return whether it matches.
 */
export function useMediaQuery(query: string): boolean {
  const subscribe = (callback: () => void) => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return () => {}
    }

    const mediaQuery = window.matchMedia(query)

    if (typeof mediaQuery.addEventListener === "function") {
      mediaQuery.addEventListener("change", callback)
      return () => mediaQuery.removeEventListener("change", callback)
    }

    // Legacy fallback
    const legacyQuery = mediaQuery as MediaQueryList & {
      addListener?: (listener: () => void) => void
      removeListener?: (listener: () => void) => void
    }
    legacyQuery.addListener?.(callback)
    return () => legacyQuery.removeListener?.(callback)
  }

  const getSnapshot = () => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return false
    }
    return window.matchMedia(query).matches
  }

  const getServerSnapshot = () => false

  return useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot)
}

/**
 * Returns true when viewport is mobile-sized (< 768px / md breakpoint).
 */
export function useIsMobile(): boolean {
  return useMediaQuery("(max-width: 767px)")
}

/**
 * True below the `xl` breakpoint, where a permanent filter rail alongside the
 * table stops fitting. An unfolded Pixel Fold (~950 CSS px, near 1:1) lands
 * here: wide enough for the sidebar and the table, not for three columns.
 */
export function useIsNarrow(): boolean {
  return useMediaQuery("(max-width: 1279px)")
}
