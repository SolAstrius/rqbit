/*
 * cn() and the byte/duration/ratio formatters are taken from autobrr/qui
 * (GPL-2.0-or-later) so this app renders numbers exactly the way its design
 * expects. Everything qui-specific has been dropped.
 */

import { type ClassValue, clsx } from "clsx"
import { twMerge } from "tailwind-merge"

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B"
  const k = 1024
  const sizes = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"]
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(k)), sizes.length - 1)
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(2))} ${sizes[i]}`
}

export function formatSpeed(bytesPerSecond: number): string {
  if (!Number.isFinite(bytesPerSecond) || bytesPerSecond <= 0) return "—"
  return `${formatBytes(bytesPerSecond)}/s`
}

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "0s"
  const days = Math.floor(seconds / 86400)
  const hours = Math.floor((seconds % 86400) / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)
  const secs = Math.floor(seconds % 60)

  const parts: string[] = []
  if (days > 0) parts.push(`${days}d`)
  if (hours > 0) parts.push(`${hours}h`)
  if (minutes > 0) parts.push(`${minutes}m`)
  if (secs > 0 && days === 0) parts.push(`${secs}s`)

  return parts.slice(0, 2).join(" ") || "0s"
}

/** qui's ratio ramp, mapped onto the same --chart-* tokens. */
export function getRatioColor(ratio: number): string {
  if (ratio < 0) return ""
  if (ratio < 0.5) return "var(--chart-5)"
  if (ratio < 1.0) return "var(--chart-4)"
  if (ratio < 2.0) return "var(--chart-3)"
  if (ratio < 5.0) return "var(--chart-2)"
  return "var(--chart-1)"
}

export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
  } catch {
    const ta = document.createElement("textarea")
    ta.value = text
    ta.style.position = "fixed"
    ta.style.opacity = "0"
    document.body.appendChild(ta)
    ta.select()
    document.execCommand("copy")
    document.body.removeChild(ta)
  }
}

/** Alias kept so qui's verbatim path-cell / StatRow copies resolve unchanged. */
export const copyTextToClipboard = copyText
