/*
 * A ~30-line stand-in for react-i18next.
 *
 * The components copied from qui call `useTranslation("common"|"torrents")`
 * and `t("some.dotted.key", { count })`. Rather than rewrite every call site —
 * which would mean editing files that are otherwise verbatim copies — this
 * resolves the same keys against qui's own English locale JSON. The wording in
 * the UI is therefore qui's wording, not a paraphrase of it.
 *
 * Only the interpolation features qui actually uses are implemented:
 * {{named}} placeholders and a defaultValue fallback.
 */

import common from "@/locales/common.json"
import torrents from "@/locales/torrents.json"

type Bundle = Record<string, unknown>

const BUNDLES: Record<string, Bundle> = {
  common: common as Bundle,
  torrents: torrents as Bundle,
}

function lookup(bundle: Bundle | undefined, key: string): unknown {
  if (!bundle) return undefined
  return key.split(".").reduce<unknown>((acc, part) => {
    if (acc && typeof acc === "object" && part in (acc as Bundle)) {
      return (acc as Bundle)[part]
    }
    return undefined
  }, bundle)
}

export type TOptions = Record<string, unknown> & { defaultValue?: string }

export function translate(ns: string, key: string, opts?: TOptions): string {
  // qui writes both `t("key")` inside a namespace and `t("common:key")` across one.
  const [explicitNs, rest] = key.includes(":") ? key.split(/:(.+)/) : [ns, key]
  let value = lookup(BUNDLES[explicitNs], rest ?? key)
  if (value === undefined) value = lookup(BUNDLES.common, rest ?? key)
  if (typeof value !== "string") {
    return opts?.defaultValue ?? (rest ?? key).split(".").pop() ?? key
  }
  if (!opts) return value
  return value.replace(/\{\{(\w+)\}\}/g, (match, name: string) =>
    name in opts ? String(opts[name]) : match
  )
}

export function useTranslation(ns: string = "common") {
  return {
    t: (key: string, opts?: TOptions) => translate(ns, key, opts),
    i18n: { language: "en" },
  }
}
