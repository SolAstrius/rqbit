/** What the browser will plausibly play from a byte stream, by extension. */
const VIDEO = new Set(["mp4", "m4v", "webm", "mkv", "mov", "ogv"])
const AUDIO = new Set(["mp3", "m4a", "aac", "flac", "ogg", "oga", "opus", "wav"])

export type MediaKind = "video" | "audio" | null

export function mediaKind(name: string): MediaKind {
  const ext = name.split(".").pop()?.toLowerCase() ?? ""
  if (VIDEO.has(ext)) return "video"
  if (AUDIO.has(ext)) return "audio"
  return null
}

/**
 * Chrome plays Matroska only when the codecs inside happen to be ones it knows
 * (h264/vp9 + aac/opus); plenty of releases are HEVC and will fail silently.
 * The player says so up front rather than showing a black rectangle.
 */
export function isRiskyContainer(name: string): boolean {
  const ext = name.split(".").pop()?.toLowerCase() ?? ""
  return ext === "mkv" || ext === "mov"
}
