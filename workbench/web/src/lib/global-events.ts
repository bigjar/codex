import type { GlobalEventKind as GeneratedGlobalEventKind } from '../generated/contracts'

export type GlobalEventKind = GeneratedGlobalEventKind | (string & {})

export interface GlobalEvent {
  seq?: number
  kind: GlobalEventKind
  entity_id?: string | null
  at?: string
  skipped?: number
}

export interface GlobalEventHandlers {
  onEvent: (event: GlobalEvent) => void
  onConnectionChange?: (connected: boolean) => void
}

export interface SubscribeGlobalEventsOptions {
  signal?: AbortSignal
  url?: string
  fetchImpl?: typeof fetch
  initialConnectDelayMs?: number
  initialRetryMs?: number
  maxRetryMs?: number
  heartbeatTimeoutMs?: number
}

function waitDelay(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException('Aborted', 'AbortError'))
      return
    }
    const onAbort = () => {
      clearTimeout(timer)
      reject(new DOMException('Aborted', 'AbortError'))
    }
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    signal.addEventListener('abort', onAbort, { once: true })
  })
}

async function consumeStream(
  response: Response,
  onEvent: (event: GlobalEvent) => void,
  signal: AbortSignal,
  heartbeatTimeoutMs: number,
): Promise<void> {
  if (!response.body) {
    throw new Error('全局事件流不可用')
  }
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  const onAbort = () => {
    void reader.cancel().catch(() => {})
  }
  signal.addEventListener('abort', onAbort, { once: true })
  try {
    while (!signal.aborted) {
      let timer: ReturnType<typeof setTimeout> | undefined
      const { value, done } = await Promise.race([
        reader.read(),
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => reject(new Error('全局事件流心跳超时')), heartbeatTimeoutMs)
        }),
      ]).finally(() => {
        if (timer !== undefined) clearTimeout(timer)
      })
      if (signal.aborted) break
      buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
      const lines = buffer.split('\n')
      buffer = lines.pop() ?? ''
      for (const line of lines) {
        if (!line.trim()) continue
        const parsed = JSON.parse(line) as GlobalEvent
        if (parsed.kind !== 'stream_heartbeat') {
          onEvent(parsed)
        }
      }
      if (done) break
    }
    if (!signal.aborted && buffer.trim()) {
      const parsed = JSON.parse(buffer) as GlobalEvent
      if (parsed.kind !== 'stream_heartbeat') {
        onEvent(parsed)
      }
    }
  } finally {
    signal.removeEventListener('abort', onAbort)
    void reader.cancel().catch(() => {})
  }
}

/**
 * Subscribe to the backend's push-based `/api/events/stream` NDJSON endpoint.
 * Automatically reconnects with bounded exponential backoff and emits a
 * `resync_required` event after recovering from any drop.
 */
export function subscribeGlobalEvents(
  handlers: GlobalEventHandlers,
  options: SubscribeGlobalEventsOptions = {},
): () => void {
  const controller = new AbortController()
  const externalSignal = options.signal
  const onExternalAbort = () => controller.abort()
  if (externalSignal) {
    if (externalSignal.aborted) {
      controller.abort()
    } else {
      externalSignal.addEventListener('abort', onExternalAbort, { once: true })
    }
  }

  const url = options.url ?? '/api/events/stream'
  const fetchImpl = options.fetchImpl ?? fetch
  const initialConnectDelayMs = options.initialConnectDelayMs ?? 0
  const initialRetryMs = options.initialRetryMs ?? 500
  const maxRetryMs = options.maxRetryMs ?? 10_000
  const heartbeatTimeoutMs = options.heartbeatTimeoutMs ?? 35_000

  void (async () => {
    if (initialConnectDelayMs > 0) {
      try {
        await waitDelay(initialConnectDelayMs, controller.signal)
      } catch {
        return
      }
    }
    let attempt = 0
    let connectedBefore = false
    while (!controller.signal.aborted) {
      try {
        const response = await fetchImpl(url, {
          cache: 'no-store',
          signal: controller.signal,
        })
        if (!response.ok) {
          throw new Error(`HTTP ${response.status}`)
        }
        attempt = 0
        handlers.onConnectionChange?.(true)
        if (connectedBefore) {
          handlers.onEvent({ kind: 'resync_required' })
        }
        connectedBefore = true
        await consumeStream(response, handlers.onEvent, controller.signal, heartbeatTimeoutMs)
      } catch {
        if (controller.signal.aborted) break
      }
      handlers.onConnectionChange?.(false)
      if (controller.signal.aborted) break
      const delay = Math.min(maxRetryMs, initialRetryMs * 2 ** Math.min(attempt++, 5))
      try {
        await waitDelay(delay, controller.signal)
      } catch {
        break
      }
    }
  })()

  return () => {
    externalSignal?.removeEventListener('abort', onExternalAbort)
    controller.abort()
  }
}

/**
 * Shared singleton multiplexer over a single `/api/events/stream` connection.
 * Defers initial connection slightly (`900ms`) so initial page navigation settles
 * cleanly (preserving `networkidle` semantics) while keeping one shared stream
 * across all mounted components.
 */
export class GlobalEventHub {
  private readonly listeners = new Set<GlobalEventHandlers>()
  private stopStream: (() => void) | null = null
  private connected = false
  private readonly options: SubscribeGlobalEventsOptions

  constructor(options: SubscribeGlobalEventsOptions = { initialConnectDelayMs: 900 }) {
    this.options = options
  }

  isConnected(): boolean {
    return this.connected
  }

  subscribe(handlers: GlobalEventHandlers): () => void {
    this.listeners.add(handlers)
    if (this.connected) {
      handlers.onConnectionChange?.(true)
    }
    if (!this.stopStream) {
      this.stopStream = subscribeGlobalEvents(
        {
          onEvent: (event) => {
            for (const listener of [...this.listeners]) {
              listener.onEvent(event)
            }
          },
          onConnectionChange: (connected) => {
            this.connected = connected
            for (const listener of [...this.listeners]) {
              listener.onConnectionChange?.(connected)
            }
          },
        },
        this.options,
      )
    }
    return () => {
      this.listeners.delete(handlers)
      if (this.listeners.size === 0 && this.stopStream) {
        this.stopStream()
        this.stopStream = null
        this.connected = false
      }
    }
  }
}

const sharedHub = new GlobalEventHub()

export function subscribeSharedGlobalEvents(handlers: GlobalEventHandlers): () => void {
  return sharedHub.subscribe(handlers)
}

export function isGlobalEventsConnected(): boolean {
  return sharedHub.isConnected()
}
