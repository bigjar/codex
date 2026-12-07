'use strict'

const { test } = require('node:test')
const assert = require('node:assert/strict')
const { DesktopEventsStream } = require('../src/events-stream.cjs')

function makeStream(chunks) {
  let index = 0
  return new ReadableStream({
    pull(controller) {
      if (index < chunks.length) {
        controller.enqueue(new TextEncoder().encode(chunks[index++]))
      } else {
        controller.close()
      }
    },
  })
}

test('DesktopEventsStream parses chunked NDJSON, skips heartbeats, and reconnects cleanly', async () => {
  const received = []
  const connectedStates = []
  let calls = 0

  const stream = new DesktopEventsStream({
    retryMs: 10,
    maxRetryMs: 20,
    onEvent(ev) {
      received.push(ev)
    },
    onConnected(state) {
      connectedStates.push(state)
    },
    async fetchStream(path, { signal }) {
      assert.equal(path, '/api/events/stream')
      calls += 1
      if (calls === 1) {
        return {
          ok: true,
          status: 200,
          body: makeStream([
            '{"kind":"stream_heartbeat"}\n{"kind":"atten',
            'tion_changed","thread_id":"t1"}\n',
          ]),
        }
      }
      return {
        ok: true,
        status: 200,
        body: new ReadableStream({
          start(controller) {
            controller.enqueue(
              new TextEncoder().encode('{"kind":"runs_changed","run_id":"r1"}\n'),
            )
            signal.addEventListener('abort', () => {
              try {
                controller.close()
              } catch {}
            })
          },
        }),
      }
    },
  })

  stream.start()
  const deadline = Date.now() + 2000
  while (received.length < 2 && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 15))
  }
  stream.stop()

  assert.deepEqual(received, [
    { kind: 'attention_changed', thread_id: 't1' },
    { kind: 'runs_changed', run_id: 'r1' },
  ])
  assert.equal(stream.connected, false)
  assert.ok(connectedStates.includes(true))
  assert.ok(calls >= 2)
})
