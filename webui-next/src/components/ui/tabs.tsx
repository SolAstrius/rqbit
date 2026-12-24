/*
 * Copyright (c) 2025-2026, s0up and the autobrr contributors.
 * SPDX-License-Identifier: GPL-2.0-or-later
 *
 * MODIFIED from qui's original in TabsList only. The active-tab indicator
 * measured once on mount and set `isReady` regardless of the result. Mounted
 * inside a Sheet — which this app does on phones and foldables — the triggers
 * have not been laid out at that moment, so it captured a ~0px width at x=0,
 * became visible, and stayed a thin sliver at the left edge because the
 * ResizeObserver watched only the list (whose size never changed afterwards).
 *
 * The fix has three parts:
 *   - the list element is reached through the indicator's own parentElement
 *     rather than a ref on TabsPrimitive.List, which does not arrive here (the
 *     measurement therefore never ran at all and the indicator kept its initial
 *     0px width — the 2px sliver being its two 1px borders);
 *   - a zero width counts as "not laid out yet" and retries next frame;
 *   - the ResizeObserver watches the triggers, not only their container, since
 *     a full-width list keeps its own box while the flex children settle.
 *
 * The highlight is also a plain element with a CSS transition rather than a
 * `motion.div`. The slide is the design; the animation library is not, and
 * motion kept writing `width: 0px` here regardless of what it was animated to.
 */

import * as TabsPrimitive from "@radix-ui/react-tabs"
import * as React from "react"

import { cn } from "@/lib/utils"

function Tabs({
  className,
  ...props
}: React.ComponentProps<typeof TabsPrimitive.Root>) {
  return (
    <TabsPrimitive.Root
      data-slot="tabs"
      className={cn("flex flex-col", className)}
      {...props}
    />
  )
}

function TabsList({
  className,
  children,
  ...props
}: React.ComponentProps<typeof TabsPrimitive.List>) {
  const indicatorRef = React.useRef<HTMLDivElement>(null)
  const [indicatorStyle, setIndicatorStyle] = React.useState({ x: 0, width: 0 })
  const [isReady, setIsReady] = React.useState(false)

  const rafRef = React.useRef(0)

  const updateIndicator = React.useCallback(() => {
    const list = indicatorRef.current?.parentElement
    if (!list) return

    const activeTab = list.querySelector<HTMLElement>("[data-state=\"active\"]")
    if (!activeTab) return

    // A width of 0 means layout has not happened yet (the usual cause is being
    // mounted inside a sheet or dialog that is still animating in). Showing the
    // indicator now would paint the sliver; retry instead.
    if (activeTab.offsetWidth === 0) {
      cancelAnimationFrame(rafRef.current)
      rafRef.current = requestAnimationFrame(updateIndicator)
      return
    }

    setIndicatorStyle({
      x: activeTab.offsetLeft,
      width: activeTab.offsetWidth,
    })
    setIsReady(true)
  }, [])

  React.useEffect(() => {
    updateIndicator()

    const list = indicatorRef.current?.parentElement
    if (!list) return

    const observer = new MutationObserver(updateIndicator)
    observer.observe(list, { attributes: true, subtree: true, attributeFilter: ["data-state"] })

    // Observe the triggers, not only their container: when the list is full
    // width its own box never changes while the flex children settle, so a
    // list-only observer never fires the correction.
    const resizeObserver = new ResizeObserver(updateIndicator)
    resizeObserver.observe(list)
    list.querySelectorAll<HTMLElement>("[data-slot=\"tabs-trigger\"]").forEach((el) => {
      resizeObserver.observe(el)
    })

    return () => {
      cancelAnimationFrame(rafRef.current)
      observer.disconnect()
      resizeObserver.disconnect()
    }
  }, [updateIndicator])

  return (
    <TabsPrimitive.List
      data-slot="tabs-list"
      className={cn(
        "bg-muted text-muted-foreground relative inline-flex h-9 w-fit items-center justify-center rounded-lg p-0.75 overflow-hidden",
        className
      )}
      {...props}
    >
      <div
        ref={indicatorRef}
        aria-hidden="true"
        className="bg-background dark:bg-input/30 border border-muted-foreground/30 absolute left-0 top-0.75 bottom-0.75 rounded-md shadow-sm motion-safe:transition-[transform,width] motion-safe:duration-200 motion-safe:ease-out"
        style={{
          transform: `translateX(${indicatorStyle.x}px)`,
          width: indicatorStyle.width,
          opacity: isReady ? 1 : 0,
        }}
      />
      {children}
    </TabsPrimitive.List>
  )
}

function TabsTrigger({
  className,
  ...props
}: React.ComponentProps<typeof TabsPrimitive.Trigger>) {
  return (
    <TabsPrimitive.Trigger
      data-slot="tabs-trigger"
      className={cn(
        "data-[state=active]:text-accent-foreground focus-visible:border-ring focus-visible:ring-ring/50 focus-visible:outline-ring text-muted-foreground hover:text-accent-foreground inline-flex h-[calc(100%-1px)] flex-1 items-center justify-center gap-1.5 rounded-md border border-transparent px-2 py-1 text-sm font-medium whitespace-nowrap transition-colors focus-visible:ring-[3px] focus-visible:outline-1 disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 relative z-1",
        className
      )}
      {...props}
    />
  )
}

function TabsContent({
  className,
  ...props
}: React.ComponentProps<typeof TabsPrimitive.Content>) {
  return (
    <TabsPrimitive.Content
      data-slot="tabs-content"
      className={cn("flex-1 outline-none", className)}
      {...props}
    />
  )
}

export { Tabs, TabsContent, TabsList, TabsTrigger }
