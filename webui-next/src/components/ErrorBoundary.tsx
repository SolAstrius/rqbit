/*
 * Without this a render error blanks the whole page and the only clue is the
 * console — which on a phone means no clue at all.
 */

import { Button } from "@/components/ui/button"
import { AlertTriangle } from "lucide-react"
import { Component, type ErrorInfo, type ReactNode } from "react"

interface State {
  error: Error | null
}

export class ErrorBoundary extends Component<{ children: ReactNode }, State> {
  state: State = { error: null }

  static getDerivedStateFromError(error: Error): State {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("Unhandled render error", error, info.componentStack)
  }

  render() {
    if (!this.state.error) return this.props.children

    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
        <AlertTriangle className="h-6 w-6 text-destructive" />
        <h2 className="text-sm font-semibold">Something broke while rendering</h2>
        <pre className="max-h-40 max-w-xl overflow-auto rounded-md border bg-muted/30 p-3 text-left font-mono text-[11px]">
          {this.state.error.message}
        </pre>
        <div className="flex gap-2">
          <Button size="sm" variant="outline" onClick={() => this.setState({ error: null })}>
            Try again
          </Button>
          <Button size="sm" onClick={() => window.location.reload()}>
            Reload
          </Button>
        </div>
      </div>
    )
  }
}
