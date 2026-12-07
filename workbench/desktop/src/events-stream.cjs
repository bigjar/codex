'use strict'

/**
 * Push-based NDJSON client for Electron's main process over `GET /api/events/stream`.
 * Triggers immediate desktop notification/companion updates on backend domain
 * events instead of relying solely on high-frequency interval polling.
 */
class DesktopEventsStream {
  constructor({ fetchStream, onEvent, onConnected, retryMs = 1000, maxRetryMs = 15000 }) {
    this.fetchStream = fetchStream
    this.onEvent = onEvent
    this.onConnected = onConnected
    this.retryMs = retryMs
    this.maxRetryMs = maxRetryMs
    this.controller = null
    this.running = false
    this.connected = false
  }

  start() {
    this.stop()
    this.running = true
    this.controller = new AbortController()
    const { signal } = this.controller
    void this._loop(signal)
  }

  stop() {
    this.running = false
    this.connected = false
    if (this.controller) {
      this.controller.abort()
      this.controller = null
    }
  }

  async _loop(signal) {
    let attempt = 0
    while (this.running && !signal.aborted) {
      try {
        const response = await this.fetchStream('/api/events/stream', { signal })
        if (!response.ok || !response.body) {
          throw new Error(`HTTP ${response.status}`)
        }
        attempt = 0
        this.connected = true
        this.onConnected?.(true)
        await this._read(response.body, signal)
      } catch {
        if (!this.running || signal.aborted) break
      }
      this.connected = false
      this.onConnected?.(false)
      if (!this.running || signal.aborted) break
      const delay = Math.min(this.maxRetryMs, this.retryMs * 2 ** Math.min(attempt++, 5))
      await new Promise((resolve) => {
        const timer = setTimeout(resolve, delay)
        timer.unref?.()
        const onAbort = () => {
          clearTimeout(timer)
          resolve()
        }
        signal.addEventListener('abort', onAbort, { once: true })
      })
    }
  }

  async _read(body, signal) {
    const reader = body.getReader()
    const decoder = new TextDecoder()
    let buffer = ''
    const onAbort = () => {
      void reader.cancel().catch(() => {})
    }
    signal.addEventListener('abort', onAbort, { once: true })
    try {
      while (this.running && !signal.aborted) {
        const { value, done } = await reader.read()
        if (signal.aborted) break
        buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
        const lines = buffer.split('\n')
        buffer = lines.pop() ?? ''
        for (const line of lines) {
          if (!line.trim()) continue
          const parsed = JSON.parse(line)
          if (parsed.kind !== 'stream_heartbeat') {
            this.onEvent(parsed)
          }
        }
        if (done) break
      }
    } finally {
      signal.removeEventListener('abort', onAbort)
      void reader.cancel().catch(() => {})
    }
  }
}

module.exports = { DesktopEventsStream }
