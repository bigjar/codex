const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const { pathToFileURL } = require('node:url')

async function loadModule() {
  return import(pathToFileURL(path.join(__dirname, '../src/lib/global-events.ts')).href)
}

function streamResponse(chunks) {
  const encoder = new TextEncoder()
  const body = new ReadableStream({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk))
      }
      controller.close()
    },
  })
  return new Response(body, {
    status: 200,
    headers: { 'content-type': 'application/x-ndjson' },
  })
}

test('global events client parses chunked NDJSON, skips heartbeats, and emits resync on reconnect', async () => {
  const { subscribeGlobalEvents } = await loadModule()
  let calls = 0
  const events = []
  const connectionStates = []
  let resolveDone
  const done = new Promise((resolve) => {
    resolveDone = resolve
  })

  const fetchImpl = async () => {
    calls += 1
    if (calls === 1) {
      return streamResponse([
        '{"kind":"connected","seq":0}\n{"kind":"stream_heart',
        'beat"}\n{"kind":"threads_changed","entity_id":"t-1","seq":1}\n',
      ])
    }
    return streamResponse([
      '{"kind":"connected","seq":0}\n{"kind":"schedules_changed","entity_id":"s-1","seq":2}\n',
    ])
  }

  const unsubscribe = subscribeGlobalEvents(
    {
      onEvent(event) {
        events.push(event)
        if (event.kind === 'schedules_changed') {
          unsubscribe()
          resolveDone()
        }
      },
      onConnectionChange(connected) {
        connectionStates.push(connected)
      },
    },
    {
      fetchImpl,
      initialConnectDelayMs: 0,
      initialRetryMs: 10,
      maxRetryMs: 20,
      heartbeatTimeoutMs: 500,
    },
  )

  await done
  assert.equal(calls, 2)
  assert.deepEqual(
    events.map((e) => e.kind),
    ['connected', 'threads_changed', 'resync_required', 'connected', 'schedules_changed'],
  )
  assert.equal(events[1].entity_id, 't-1')
  assert.equal(events[4].entity_id, 's-1')
  assert.equal(connectionStates[0], true)
  assert.equal(connectionStates.includes(false), true)
})

test('GlobalEventHub multiplexes one underlying stream across multiple subscribers and cleans up on last unsubscribe', async () => {
  const { GlobalEventHub } = await loadModule()
  let fetches = 0
  let aborted = false
  const receivedA = []
  const receivedB = []
  let resolveBoth
  const bothReceived = new Promise((resolve) => {
    resolveBoth = resolve
  })

  const fetchImpl = async (_url, init) => {
    fetches += 1
    init.signal.addEventListener('abort', () => {
      aborted = true
    })
    const encoder = new TextEncoder()
    const body = new ReadableStream({
      start(controller) {
        controller.enqueue(
          encoder.encode('{"kind":"connected","seq":0}\n{"kind":"runs_changed","entity_id":"r-9","seq":1}\n'),
        )
      },
    })
    return new Response(body, { status: 200 })
  }

  const hub = new GlobalEventHub({ fetchImpl, initialConnectDelayMs: 0, heartbeatTimeoutMs: 5000 })
  const unsubA = hub.subscribe({
    onEvent(event) {
      receivedA.push(event.kind)
      if (receivedA.includes('runs_changed') && receivedB.includes('runs_changed')) {
        resolveBoth()
      }
    },
  })
  const unsubB = hub.subscribe({
    onEvent(event) {
      receivedB.push(event.kind)
      if (receivedA.includes('runs_changed') && receivedB.includes('runs_changed')) {
        resolveBoth()
      }
    },
  })

  await bothReceived
  assert.equal(fetches, 1)
  assert.equal(hub.isConnected(), true)

  unsubA()
  assert.equal(aborted, false)
  unsubB()
  assert.equal(aborted, true)
  assert.equal(hub.isConnected(), false)
})
