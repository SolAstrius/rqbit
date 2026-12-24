/*
 * Edit tags.
 *
 * `POST /update_tags` replaces a torrent's whole tag set, so the naive
 * implementation — show the tags the selection has in common, write that set to
 * everything — DESTROYS every tag not shared by all targets. On this session
 * that means wiping `aa:<md5>` and `aa-used:<ts>` off Anna's Archive collection
 * torrents, which is how annas-dl finds them again and how anything reaps them.
 *
 * So the editor works as a diff. It tracks what you added and what you removed
 * relative to what it opened with, then re-reads each torrent's own tags at save
 * time and applies just that difference. A tag the dialog never showed is left
 * untouched, and a tool that retagged something while the dialog was open does
 * not get clobbered either.
 *
 * See lib/tags.ts for the shape these tags actually have.
 */

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { api } from "@/lib/api"
import type { TorrentRow } from "@/lib/derive"
import { applyTagDiff, isMachineTag, parseTag } from "@/lib/tags"
import { cn } from "@/lib/utils"
import { useQueryClient } from "@tanstack/react-query"
import { Loader2, Lock, Plus, X } from "lucide-react"
import { useEffect, useMemo, useState } from "react"
import { toast } from "sonner"

export function TagEditor({
  targets,
  allTags,
  onClose,
}: {
  targets: TorrentRow[] | null
  allTags: string[]
  onClose: () => void
}) {
  const queryClient = useQueryClient()
  const open = targets !== null && targets.length > 0
  const [added, setAdded] = useState<string[]>([])
  const [removed, setRemoved] = useState<string[]>([])
  const [draft, setDraft] = useState("")
  const [busy, setBusy] = useState(false)

  // Tags on every target. On a single torrent this is simply its tag set.
  const common = useMemo(() => {
    if (!targets || targets.length === 0) return []
    return targets[0].tags.filter((t) => targets.every((x) => x.tags.includes(t)))
  }, [targets])

  // Tags on some but not all. Shown, but not touched unless explicitly removed.
  const partial = useMemo(() => {
    if (!targets || targets.length < 2) return []
    const set = new Set<string>()
    for (const t of targets) for (const tag of t.tags) if (!common.includes(tag)) set.add(tag)
    return [...set].sort()
  }, [targets, common])

  useEffect(() => {
    if (open) {
      setAdded([])
      setRemoved([])
      setDraft("")
    }
  }, [open])

  if (!targets) return null

  const shown = [...common.filter((t) => !removed.includes(t)), ...added]

  const add = (tag: string) => {
    const clean = tag.trim()
    if (!clean) return
    setRemoved(removed.filter((t) => t !== clean))
    if (!shown.includes(clean)) setAdded([...added.filter((t) => t !== clean), clean])
    setDraft("")
  }

  const remove = (tag: string) => {
    if (added.includes(tag)) setAdded(added.filter((t) => t !== tag))
    else setRemoved([...removed, tag])
  }

  const apply = async () => {
    if (added.length === 0 && removed.length === 0) {
      onClose()
      return
    }
    setBusy(true)
    // Re-read each torrent's own tags now, rather than trusting the snapshot the
    // dialog opened with — a tool may have retagged it in the meantime.
    const results = await Promise.allSettled(
      targets.map(async (t) => {
        const fresh = await api.torrentDetails(t.infoHash)
        const next = applyTagDiff(fresh.tags ?? t.tags, added, removed)
        return api.updateTags(t.infoHash, next)
      })
    )
    setBusy(false)
    const failed = results.filter((r) => r.status === "rejected").length
    if (failed > 0) toast.error(`Tagging failed for ${failed} of ${targets.length}`)
    else toast.success(`Updated tags on ${targets.length} torrent${targets.length === 1 ? "" : "s"}`)
    void queryClient.invalidateQueries({ queryKey: ["torrents"] })
    onClose()
  }

  const suggestions = allTags.filter((t) => !shown.includes(t) && !isMachineTag(t))
  const dirty = added.length > 0 || removed.length > 0

  const Chip = ({ tag, pending }: { tag: string; pending?: boolean }) => {
    const parsed = parseTag(tag)
    const machine = isMachineTag(tag)
    const chip = (
      <Badge
        variant={machine ? "outline" : "secondary"}
        className={cn("gap-1 pr-1 text-xs", pending && "border-dashed", machine && "font-mono")}
      >
        {machine && <Lock className="h-3 w-3 opacity-60" />}
        {machine ? `${parsed.namespace}: ${parsed.display}` : parsed.display}
        <button
          onClick={() => remove(tag)}
          className="rounded-sm hover:bg-muted-foreground/20"
          aria-label={`Remove ${tag}`}
        >
          <X className="h-3 w-3" />
        </button>
      </Badge>
    )
    if (!machine) return chip
    return (
      <Tooltip>
        <TooltipTrigger asChild>{chip}</TooltipTrigger>
        <TooltipContent className="max-w-xs text-xs">
          <span className="font-mono">{tag}</span>
          {parsed.looksLikeTimestamp && <> — shown as {parsed.display}</>}. Namespaced, so a tool
          keys on it; removing it by hand will break whatever wrote it.
        </TooltipContent>
      </Tooltip>
    )
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Tags</DialogTitle>
          <DialogDescription className="truncate">
            {targets.length === 1 ? targets[0].name : `${targets.length} torrents`}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-3">
          <div className="flex min-h-9 flex-wrap gap-1.5 rounded-md border p-2">
            {shown.length === 0 && (
              <span className="px-1 text-xs text-muted-foreground">No tags</span>
            )}
            {shown.map((tag) => (
              <Chip key={tag} tag={tag} pending={added.includes(tag)} />
            ))}
          </div>

          {removed.length > 0 && (
            <p className="text-[11px] text-destructive">
              Removing: {removed.join(", ")}
            </p>
          )}

          {partial.length > 0 && (
            <div className="rounded-md border bg-muted/20 p-2">
              <p className="mb-1.5 text-[11px] text-muted-foreground">
                On some of the selection only — left untouched:
              </p>
              <div className="flex flex-wrap gap-1.5">
                {partial.map((tag) => {
                  const parsed = parseTag(tag)
                  return (
                    <Badge key={tag} variant="outline" className="text-[11px] opacity-60">
                      {parsed.namespace ? `${parsed.namespace}: ${parsed.display}` : parsed.display}
                    </Badge>
                  )
                })}
              </div>
            </div>
          )}

          <div className="space-y-1.5">
            <Label className="text-xs">Add a label</Label>
            <div className="flex gap-2">
              <Input
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault()
                    add(draft)
                  }
                }}
                placeholder="name, then Enter"
                className="h-9 text-sm"
              />
              <Button variant="outline" className="h-9" onClick={() => add(draft)} disabled={!draft.trim()}>
                <Plus className="h-4 w-4" />
              </Button>
            </div>
            {draft.includes(":") && (
              <p className="text-[11px] text-yellow-500">
                A colon makes this a namespaced tag, which tools read. Use a plain label unless you
                mean to write one.
              </p>
            )}
          </div>

          {suggestions.length > 0 && (
            <div className="space-y-1.5">
              <Label className="text-xs">Labels in use elsewhere</Label>
              <div className="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto">
                {suggestions.map((tag) => (
                  <button
                    key={tag}
                    onClick={() => add(tag)}
                    className="rounded-md border px-2 py-0.5 text-xs text-muted-foreground hover:bg-muted hover:text-foreground"
                  >
                    {tag}
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>

        <DialogFooter>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button onClick={apply} disabled={busy || !dirty}>
            {busy && <Loader2 className="mr-2 h-4 w-4 animate-spin" />}
            {dirty ? `Apply ${added.length + removed.length} change${added.length + removed.length === 1 ? "" : "s"}` : "No changes"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
