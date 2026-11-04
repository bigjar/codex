// Opt-in native acceptance test. Only the fixed synthetic fixture receives input.
// Run from the installed NEXUS terminal after launching the rebuilt fixture.
// The test-only probe explicitly moves the real pointer inside that fixture;
// production helper actions must leave that independent pointer untouched.
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const assert = require('node:assert/strict')
const {spawn, execFileSync} = require('node:child_process')
const {createInterface} = require('node:readline')
const {createHash} = require('node:crypto')
const {once} = require('node:events')

assert.equal(process.env.WORKBENCH_LIVE_VIRTUAL_INPUT, '1',
  'Explicit test opt-in WORKBENCH_LIVE_VIRTUAL_INPUT=1 is required')
const app_id = 'com.nexus.workbench.input-fixture'
const helper = process.env.WORKBENCH_LIVE_HELPER || path.resolve(__dirname, '../bin/nexus-computer-use')
const probePath = path.join(__dirname, 'fixture/bin/virtual-pointer-probe')
const statePath = path.join(os.tmpdir(), 'nexus-input-fixture-state.json')
const reportPath = process.env.WORKBENCH_LIVE_REPORT ||
  path.resolve(__dirname, '../../analysis/computer-input-20261014/live-virtual-input-results.json')
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
const digest = filename => createHash('sha256').update(fs.readFileSync(filename)).digest('hex')
const center = rect => [rect.x + rect.width / 2, rect.y + rect.height / 2]
const read = () => {
  const state = JSON.parse(fs.readFileSync(statePath, 'utf8'))
  assert.equal(state.bundle_id, app_id)
  return state
}
const observe = () => JSON.parse(execFileSync(probePath, ['read'], {encoding: 'utf8'}))
const moveRealPointer = point => JSON.parse(execFileSync(probePath,
  ['move-fixture', String(point[0]), String(point[1])], {encoding: 'utf8'}))
const cursorWindows = () => JSON.parse(execFileSync(probePath, ['cursor', String(child.pid)], {encoding: 'utf8'}))
const nearPoint = (actual, expected, label) => {
  assert.ok(Math.abs(actual.x - expected.x) <= 1 && Math.abs(actual.y - expected.y) <= 1,
    `${label}: ${JSON.stringify(actual)} differs from ${JSON.stringify(expected)}`)
}
const newEvents = (before, after) => before.reset_generation === after.reset_generation
  ? after.events.filter(event => event.sequence > before.event_sequence) : after.events
const results = []
let child
const pending = []
const metadata = {helper, helper_sha256: digest(helper), pointer_probe_sha256: digest(probePath),
  fixture: app_id, fixture_state_path: statePath, no_paid_model: true, no_user_app_input: true,
  synthetic_real_pointer_movements_inside_fixture: true,
  observation_limit: 'System pointer samples and fixture event reception; no physical human hardware movement and no global event tap.'}
function save(extra = {}) {
  fs.mkdirSync(path.dirname(reportPath), {recursive: true})
  fs.writeFileSync(reportPath, JSON.stringify({...metadata, updated_at: new Date().toISOString(),
    checks: results, ...extra}, null, 2))
}
function record(name, details = {}) {
  results.push({name, passed: true, ...details})
  console.log(`PASS ${name}`)
  save()
}
function start() {
  child = spawn(helper, [], {stdio: ['pipe', 'pipe', 'inherit']})
  createInterface({input: child.stdout}).on('line', line => {
    const next = pending.shift()
    if (next) { clearTimeout(next.timer); next.resolve(JSON.parse(line)) }
  })
  child.on('exit', (code, signal) => {
    for (const next of pending.splice(0)) {
      clearTimeout(next.timer)
      next.reject(Error(`helper exited ${code}/${signal}`))
    }
  })
}
function request(args) {
  return new Promise((resolve, reject) => {
    const next = {resolve, reject, timer: setTimeout(() => {
      child?.kill('SIGTERM')
      reject(Error('Live fixture helper request timed out after 20 seconds'))
    }, 20000)}
    pending.push(next)
    child.stdin.write(JSON.stringify(args) + '\n')
  })
}
async function success(args) {
  const response = await request(args)
  assert.equal(response.ok, true, JSON.stringify(response))
  return response.result
}
async function snapshot() {
  let response = await request({action: 'snapshot', app_id})
  if (!response.ok && /changed during snapshot/.test(response.error)) {
    await delay(100)
    response = await request({action: 'snapshot', app_id})
  }
  assert.equal(response.ok, true, JSON.stringify(response))
  assert.equal(response.result.window_id, read().window_id)
  assert.ok(response.result.screenshot.data.length > 100)
  return response.result
}
function unchangedGlobalState(before, after) {
  nearPoint(after.pointer, before.pointer, 'System pointer must remain untouched')
  nearPoint(after.appkit_pointer, before.appkit_pointer, 'AppKit system pointer must remain untouched')
  assert.deepEqual(after.combined_buttons, before.combined_buttons)
  assert.deepEqual(after.hid_buttons, before.hid_buttons)
  assert.equal(after.combined_flags, before.combined_flags)
  assert.equal(after.hid_flags, before.hid_flags)
}
async function action(name, args = {}, check = () => {}) {
  const view = await snapshot()
  const beforeState = read(), beforePointer = observe()
  const sent = await success({action: name, app_id, window_id: view.window_id,
    revision: view.revision, ...args})
  assert.equal(sent.sent, true)
  await delay(120)
  const afterPointer = observe(), afterState = read()
  unchangedGlobalState(beforePointer, afterPointer)
  const events = newEvents(beforeState, afterState)
  for (const event of events) {
    if (event.system_pointer) nearPoint(event.system_pointer, beforePointer.pointer,
      `System pointer when fixture received ${event.type}`)
  }
  check(afterState, events)
  await snapshot()
  return {state: afterState, before_pointer: beforePointer, after_pointer: afterPointer,
    received_events: events}
}

;(async () => {
  try {
    save({stage: 'waiting for explicit test launcher input to settle'})
    await delay(1500)
    start()
    const status = await success({action: 'status'})
    metadata.helper_status = status
    save({stage: 'checking actual helper OS permissions'})
    assert.equal(status.accessibility, true); assert.equal(status.screen_capture, true)
    await success({action: 'focus', app_id})
    await delay(120)
    const initial = read(), area = initial.controls_window_points.event_probe
    // Anchor is away from the drag handle and from all target action points.
    const anchor = [area.x + 600, area.y + 150]
    const anchorMovement = moveRealPointer(anchor)
    nearPoint(anchorMovement.after.pointer, anchorMovement.requested_pointer, 'Explicit fixture anchor movement')
    await delay(120)
    record('real system pointer independently observed at safe fixture anchor', anchorMovement)
    const reset = center(read().controls_window_points.reset)
    const generation = read().reset_generation
    record('PID reset click leaves system pointer untouched', await action('click', {x: reset[0], y: reset[1]}, state => {
      assert.equal(state.reset_generation, generation + 1)
      assert.equal(state.text, '')
    }))
    const editor = read().controls_window_points.text_editor
    record('PID editor click leaves system pointer untouched', await action('click',
      {x: editor.x + 60, y: editor.y + 40}, (_state, events) => {
        assert.ok(events.some(event => event.type === 'leftMouseDown'))
      }))
    const text = 'NEXUS 虚拟指针🙂\nsecond\tcolumn'
    record('PID Unicode multiline input leaves system pointer untouched', await action('type', {text}, state => {
      assert.equal(state.text, text)
    }))
    record('PID Command+A leaves global modifier state untouched', await action('key', {key: 'super+a'}, (state, events) => {
      assert.equal(state.selection_utf16.length, text.length)
      assert.ok(events.some(event => event.type === 'keyDown' && event.modifiers.command))
    }))
    record('PID replacement input leaves system pointer untouched', await action('type', {text: 'replacement'}, state => {
      assert.equal(state.text, 'replacement')
    }))
    const target = [area.x + 450, area.y + 90]
    for (const [name, fields, downType, upType, button, count] of [
      ['left', {}, 'leftMouseDown', 'leftMouseUp', 0, 1],
      ['double', {click_count: 2}, 'leftMouseDown', 'leftMouseUp', 0, 2],
      ['right', {mouse_button: 'right'}, 'rightMouseDown', 'rightMouseUp', 1, 1],
      ['middle', {mouse_button: 'middle'}, 'otherMouseDown', 'otherMouseUp', 2, 1],
      ['Shift', {key: 'Shift'}, 'leftMouseDown', 'leftMouseUp', 0, 1]
    ]) {
      record(`PID ${name} click receives requested point without system pointer movement`,
        await action('click', {x: target[0], y: target[1], ...fields}, (_state, events) => {
          const downs = events.filter(event => event.type === downType)
          const ups = events.filter(event => event.type === upType)
          assert.equal(downs.length, count); assert.equal(ups.length, count)
          assert.equal(downs.at(-1).click_count, count); assert.equal(downs[0].button, button)
          for (const event of [...downs, ...ups]) nearPoint(event.window_point,
            {x: target[0], y: target[1]}, 'Received virtual click target')
          if (fields.key) assert.equal(downs[0].modifiers.shift, true)
        }))
    }
    const scrollPoint = [area.x + 300, area.y + 120]
    record('PID scroll receives requested point without system pointer movement',
      await action('scroll', {x: scrollPoint[0], y: scrollPoint[1], delta_y: 80}, (_state, events) => {
        const scrolls = events.filter(event => event.type === 'scrollWheel')
        assert.ok(scrolls.length > 0)
        assert.ok(scrolls.some(event => event.delta_y !== 0))
        for (const event of scrolls) nearPoint(event.window_point,
          {x: scrollPoint[0], y: scrollPoint[1]}, 'Received virtual scroll target')
      }))
    let state = read(), from = center(state.controls_window_points.drag_handle)
    const endpoint = [area.x + 300, area.y + 100]
    record('PID drag receives its path without system pointer movement',
      await action('drag', {from, to: endpoint, duration_ms: 600}, (after, events) => {
        const down = events.findIndex(event => event.type === 'leftMouseDown')
        const move = events.findIndex(event => event.type === 'leftMouseDragged')
        const up = events.findIndex(event => event.type === 'leftMouseUp')
        assert.ok(down >= 0 && move > down && up > move)
        assert.equal(after.probe.drag_in_progress, false)
        assert.equal(after.probe.drag_completed, state.probe.drag_completed + 1)
        nearPoint(after.probe.handle_center, {x: 300, y: 100}, 'Received virtual drag final handle')
      }))
    const inventory = await success({action: 'apps'})
    assert.ok(inventory.apps.some(app => app.app_id === app_id && app.pid === read().pid),
      'Application inventory must retain the actual target after capture/input')

    // Deliberate, synthetic competing real-pointer movement. A global-posting
    // helper either rejects the held system button or steals/moves the cursor;
    // PID delivery must keep the target drag independent of this mouseMoved.
    const view = await snapshot()
    state = read(); from = center(state.controls_window_points.drag_handle)
    const beforePointer = observe()
    const independentPoint = [area.x + 570, area.y + 40]
    const dragEnd = [area.x + 170, area.y + 130]
    const inFlight = request({action: 'drag', app_id, window_id: view.window_id,
      revision: view.revision, from, to: dragEnd, duration_ms: 2000})
    // Keep rejection handled while waiting for independent native mouse-down.
    const flight = inFlight.then(value => ({value}), error => ({error}))
    for (let i = 0; i < 400 && !read().probe.drag_in_progress; i++) await delay(10)
    assert.equal(read().probe.drag_in_progress, true, 'Fixture must actually receive virtual down before interference')
    const duringPointer = observe()
    unchangedGlobalState(beforePointer, duringPointer)
    assert.equal(duringPointer.frontmost_pid, state.pid, 'Cursor panel must not activate the helper')
    const overlay = cursorWindows()
    assert.ok(overlay.windows.some(window => window.title === 'NEXUS Virtual Cursor'),
      'A separate visible virtual cursor window must actually exist during input')
    const intervention = moveRealPointer(independentPoint)
    nearPoint(intervention.after.pointer, intervention.requested_pointer, 'Competing real pointer moved as requested')
    const response = await flight
    if (response.error) throw response.error
    assert.equal(response.value.ok, true, JSON.stringify(response.value))
    assert.equal(response.value.result.sent, true)
    await delay(120)
    const afterPointer = observe(), afterState = read(), events = newEvents(state, afterState)
    nearPoint(afterPointer.pointer, intervention.requested_pointer, 'Virtual drag must not pull real pointer back')
    assert.deepEqual(afterPointer.combined_buttons, beforePointer.combined_buttons)
    assert.deepEqual(afterPointer.hid_buttons, beforePointer.hid_buttons)
    assert.equal(afterPointer.combined_flags, beforePointer.combined_flags)
    assert.equal(afterPointer.hid_flags, beforePointer.hid_flags)
    assert.equal(afterState.probe.drag_in_progress, false)
    assert.equal(afterState.probe.drag_completed, state.probe.drag_completed + 1)
    nearPoint(afterState.probe.handle_center, {x: 170, y: 130}, 'Drag endpoint independent of real pointer')
    const virtualDragEvents = events.filter(event => ['leftMouseDown', 'leftMouseDragged', 'leftMouseUp'].includes(event.type))
    assert.ok(virtualDragEvents.length >= 3)
    nearPoint(virtualDragEvents.at(-1).window_point, {x: dragEnd[0], y: dragEnd[1]}, 'Received virtual up endpoint')
    assert.ok(virtualDragEvents.some(event => event.type === 'leftMouseDragged' && event.system_pointer &&
      Math.abs(event.system_pointer.x - intervention.requested_pointer.x) <= 1 &&
      Math.abs(event.system_pointer.y - intervention.requested_pointer.y) <= 1),
    'Independent fixture evidence must observe a virtual drag while the real pointer is elsewhere')
    await snapshot()
    record('concurrent synthetic real mouse movement does not redirect PID drag', {
      before_pointer: beforePointer, during_pointer: duringPointer, intervention,
      after_pointer: afterPointer, received_events: events, probe: afterState.probe, overlay})
    assert.equal(cursorWindows().windows.length, 0, 'Virtual cursor must hide after completed action')
    for (const stop of ['SIGTERM', 'EOF']) {
      const v = await snapshot(), prior = read(), pointer = observe()
      const from = center(prior.controls_window_points.drag_handle)
      const future = [area.x + 480, area.y + 140]
      const flight = request({action: 'drag', app_id, window_id: v.window_id,
        revision: v.revision, from, to: future, key: 'Shift', duration_ms: 2000})
        .then(value => ({value}), error => ({error}))
      for (let i = 0; i < 400 && !read().probe.drag_in_progress; i++) await delay(10)
      assert.equal(read().probe.drag_in_progress, true)
      const exited = once(child, 'exit')
      if (stop === 'EOF') child.stdin.end()
      else child.kill('SIGTERM')
      const response = await flight
      await exited; await delay(120)
      if (stop === 'EOF') {
        assert.equal(response.value?.ok, false)
        assert.equal(response.value?.uncertain, true)
      }
      const state = read(), events = newEvents(prior, state)
      const up = events.findLast(event => event.type === 'leftMouseUp')
      const current = events.filter(event => ['leftMouseDown', 'leftMouseDragged'].includes(event.type)).at(-1)
      assert.ok(up && current)
      nearPoint(up.window_point, current.window_point, 'Cancellation releases actual last virtual position')
      assert.ok(Math.abs(up.window_point.x - future[0]) > 10, 'Cancellation must not complete the future drop')
      assert.equal(state.probe.drag_in_progress, false)
      unchangedGlobalState(pointer, observe())
      start(); await success({action: 'focus', app_id}); await delay(120)
      const click = await action('click', {x: target[0], y: target[1]}, (_s, events) => {
        assert.equal(events.findLast(event => event.type === 'leftMouseDown')?.modifiers.shift, false)
      })
      record(`${stop} releases only received inputs at current virtual point`, {received_events: events, subsequent_click: click})
    }
    save({passed: true, final_fixture: read()})
    console.log('LIVE VIRTUAL INPUT PASSED')
  } catch (error) {
    save({passed: false, error: String(error.stack || error)})
    console.error(error)
    process.exitCode = 1
  } finally {
    if (pending.length) child?.kill('SIGTERM')
    child?.stdin.end()
  }
})()
