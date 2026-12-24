/*
 * Foldable geometry.
 *
 * The unfolded Pixel Fold's inner display is roughly 1:1 (~950 × 980 CSS px).
 * That shape is the whole problem: it is not a phone and it is not a desktop
 * window. A side-by-side split gives the table ~500px — too narrow for a torrent
 * name — while leaving 980px of height mostly empty. So the app splits it
 * top/bottom instead: both panes get the full width, and the height, which is
 * the abundant dimension, is what gets divided.
 *
 * Two web platform features make this more than a breakpoint guess:
 *
 *   - `(vertical-viewport-segments: 2)` reports that the viewport is physically
 *     split across a hinge — true in tabletop/half-open posture. When it is, the
 *     split is snapped TO the hinge rather than left wherever the user dragged
 *     it, so a pane never straddles the crease.
 *   - `env(viewport-segment-*)` gives the geometry of each segment, which is how
 *     the hinge band is located. env() is not readable from JS directly, so it
 *     is measured off a probe element.
 *
 * Everything degrades: a browser that supports none of this still gets the
 * squarish layout from the aspect-ratio query alone.
 */

import { useEffect, useState } from "react"
import { useMediaQuery } from "@/hooks/useMediaQuery"

export interface FoldGeometry {
  /** Viewport is split across a hinge into two stacked segments. */
  hasHinge: boolean
  /** Top of the hinge band, in CSS px from the top of the viewport. */
  hingeTop: number
  /** Height of the hinge band. 0 on a seamless fold (a crease, not a gap). */
  hingeHeight: number
}

const NO_HINGE: FoldGeometry = { hasHinge: false, hingeTop: 0, hingeHeight: 0 }

/**
 * Near-square, tablet-wide, and not a large desktop display.
 *
 * The aspect bounds are generous (4:5 to 5:4) so a squarish desktop window gets
 * the same treatment, which is the right answer at that shape. The 1400px cap
 * keeps a genuinely large monitor on the full sidebar and three-pane layout,
 * where there is room for both and the icon rail would just be a downgrade.
 */
export function useIsSquarish(): boolean {
  return useMediaQuery(
    "(min-width: 768px) and (max-width: 1400px) and (min-aspect-ratio: 4/5) and (max-aspect-ratio: 5/4)"
  )
}

function readSegments(): FoldGeometry {
  if (typeof window === "undefined" || typeof document === "undefined") return NO_HINGE

  const probe = document.createElement("div")
  probe.style.cssText = [
    "position:absolute",
    "visibility:hidden",
    "pointer-events:none",
    "top:0;left:0",
    // Borrow four properties that accept a length to smuggle the env values out.
    "margin-top:env(viewport-segment-bottom 0 0, 0px)",
    "margin-bottom:env(viewport-segment-top 0 1, 0px)",
    "padding-top:env(viewport-segment-height 0 0, 0px)",
  ].join(";")
  document.body.appendChild(probe)
  const cs = getComputedStyle(probe)
  const firstBottom = parseFloat(cs.marginTop) || 0
  const secondTop = parseFloat(cs.marginBottom) || 0
  const firstHeight = parseFloat(cs.paddingTop) || 0
  document.body.removeChild(probe)

  if (firstHeight <= 0) return NO_HINGE

  return {
    hasHinge: true,
    hingeTop: firstBottom || firstHeight,
    hingeHeight: Math.max(0, secondTop - firstBottom),
  }
}

export function useFoldGeometry(): FoldGeometry {
  const twoSegments = useMediaQuery("(vertical-viewport-segments: 2)")
  const [geometry, setGeometry] = useState<FoldGeometry>(NO_HINGE)

  useEffect(() => {
    if (!twoSegments) {
      setGeometry(NO_HINGE)
      return
    }
    const measure = () => setGeometry(readSegments())
    measure()
    window.addEventListener("resize", measure)
    return () => window.removeEventListener("resize", measure)
  }, [twoSegments])

  return geometry
}
