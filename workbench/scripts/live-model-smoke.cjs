#!/usr/bin/env node
/**
 * Opt-in real-model end-to-end benchmark harness for NEXUS Workbench.
 *
 * Never invoked by default CI/verify gates and never touches user data.
 * Spawns an isolated codex-workbench instance in a temporary data/workspace
 * directory and measures real-provider TTFT, streaming reliability, multi-turn
 * tool execution, SSE reconnect, and PTY creation latency.
 *
 * Usage:
 *   WORKBENCH_LIVE_BASE_URL=https://api.example.com/v1 \
 *   WORKBENCH_LIVE_MODEL=gpt-4.1-mini \
 *   WORKBENCH_LIVE_API_KEY=... \
 *   WORKBENCH_LIVE_PROTOCOL=responses \
 *   node workbench/scripts/live-model-smoke.cjs --confirm-live-model
 */
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { spawn, execFileSync } = require('node:child_process')

const SCENARIOS = [
  'basic_streaming',
  'code_edit_and_verify',
  'git_diff_and_inspect',
  'stream_reconnect_resilience',
  'terminal_cold_create',
]

function parseArgs(argv) {
  const opts = {
    confirm: false,
    binary: process.env.WORKBENCH_BIN || path.resolve(__dirname, '../bin/release/codex-workbench'),
    scenarios: SCENARIOS,
    timeoutMs: Number(process.env.WORKBENCH_LIVE_TIMEOUT_MS || 120000),
    reportOut: '',
  }
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    if (arg === '--help' || arg === '-h') {
      opts.help = true
    } else if (arg === '--confirm-live-model') {
      opts.confirm = true
    } else if (arg === '--bin' && argv[i + 1]) {
      opts.binary = path.resolve(argv[++i])
    } else if (arg === '--scenarios' && argv[i + 1]) {
      opts.scenarios = argv[++i].split(',').map((s) => s.trim()).filter(Boolean)
    } else if (arg === '--report' && argv[i + 1]) {
      opts.reportOut = path.resolve(argv[++i])
    }
  }
  return opts
}

function printUsage(opts) {
  console.log(`NEXUS Workbench 真实模型实战基准脚本（显式触发，不接入默认测试）

必须传入 --confirm-live-model 才会真正调用模型并消耗额度。
环境变量：
  WORKBENCH_LIVE_BASE_URL   模型 API 地址（必填）
  WORKBENCH_LIVE_MODEL      模型名称（必填）
  WORKBENCH_LIVE_API_KEY    API Key（无认证本地服务可留空）
  WORKBENCH_LIVE_PROTOCOL   responses | chat（默认 responses）
  WORKBENCH_LIVE_PROVIDER   自定义供应商标签（默认 live-smoke）
  WORKBENCH_BIN             被测 codex-workbench 路径（默认 ${opts.binary}）

可选场景（--scenarios a,b）：
  ${SCENARIOS.join(', ')}

示例：
  WORKBENCH_LIVE_BASE_URL=https://api.openai.com/v1 \\
  WORKBENCH_LIVE_MODEL=gpt-4.1-mini \\
  WORKBENCH_LIVE_API_KEY=sk-... \\
  node workbench/scripts/live-model-smoke.cjs --confirm-live-model --report /tmp/nexus-live-report.json
`)
}

async function api(baseUrl, route, init = {}) {
  const res = await fetch(baseUrl + route, init)
  const text = await res.text()
  let body
  try {
    body = JSON.parse(text)
  } catch {
    body = text
  }
  if (!res.ok) {
    throw new Error(`${init.method || 'GET'} ${route} -> ${res.status}: ${typeof body === 'string' ? body : body.detail || JSON.stringify(body)}`)
  }
  return body
}

async function streamRun(baseUrl, payload, { disconnectAfterEvents = 0, timeoutMs = 120000 } = {}) {
  const startedAt = Date.now()
  let ttftMs = null
  let runId = null
  let lastSeq = -1
  let terminal = null
  let eventCount = 0
  let reconnected = false

  async function consume(url, init, stopAfter = 0) {
    const controller = new AbortController()
    const timer = setTimeout(() => controller.abort(new Error('live run timed out')), timeoutMs)
    try {
      const res = await fetch(url, { ...init, signal: controller.signal })
      if (!res.ok || !res.body) {
        throw new Error(`stream failed: ${res.status} ${await res.text()}`)
      }
      const reader = res.body.getReader()
      const decoder = new TextDecoder()
      let buffer = ''
      let localCount = 0
      while (true) {
        const { value, done } = await reader.read()
        if (done) break
        buffer += decoder.decode(value, { stream: true })
        const lines = buffer.split('\n')
        buffer = lines.pop() || ''
        for (const raw of lines) {
          const line = raw.trim()
          if (!line.startsWith('data:')) continue
          const jsonText = line.slice(5).trim()
          if (!jsonText) continue
          const evt = JSON.parse(jsonText)
          eventCount++
          localCount++
          if (evt.run_id && !runId) runId = evt.run_id
          if (typeof evt.seq === 'number' && evt.seq > lastSeq) lastSeq = evt.seq
          if (ttftMs === null && (evt.kind === 'delta' || evt.kind === 'assistant_delta' || evt.kind === 'text_delta' || evt.kind === 'final')) {
            ttftMs = Date.now() - startedAt
          }
          if (['completed', 'failed', 'cancelled', 'needs_attention', 'interrupted'].includes(evt.status) || evt.kind === 'run_finished' || evt.kind === 'final') {
            if (evt.status || evt.kind === 'run_finished') terminal = evt
          }
          if (stopAfter > 0 && runId && localCount >= stopAfter) {
            controller.abort(new Error('intentional_disconnect'))
            return
          }
        }
      }
    } catch (err) {
      if (String(err).includes('intentional_disconnect')) return
      throw err
    } finally {
      clearTimeout(timer)
    }
  }

  await consume(
    `${baseUrl}/api/runs/stream`,
    {
      method: 'POST',
      headers: { 'content-type': 'application/json', accept: 'text/event-stream' },
      body: JSON.stringify(payload),
    },
    disconnectAfterEvents,
  )

  if (disconnectAfterEvents > 0 && runId && !terminal) {
    reconnected = true
    await consume(
      `${baseUrl}/api/runs/${encodeURIComponent(runId)}/events?after=${lastSeq}`,
      { headers: { accept: 'text/event-stream' } },
      0,
    )
  }

  const runRecord = runId ? await api(baseUrl, `/api/runs/${encodeURIComponent(runId)}`) : null
  return {
    runId,
    status: runRecord?.status || terminal?.status || 'unknown',
    ttftMs,
    totalMs: Date.now() - startedAt,
    eventCount,
    reconnected,
    usage: runRecord?.usage || null,
    result: runRecord?.result || null,
  }
}

async function startIsolatedHost(binary, dataDir, workspaceDir, webDir) {
  const child = spawn(
    binary,
    ['--port', '0', '--data', dataDir, '--workspace', workspaceDir, '--web', webDir],
    { stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, SHELL: '/bin/sh' } },
  )
  let log = ''
  const address = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`host boot timeout:\n${log}`)), 20000)
    child.stderr.on('data', (d) => {
      log += d.toString()
    })
    child.stdout.on('data', (d) => {
      log += d.toString()
      const m = log.match(/http:\/\/127\.0\.0\.1:([0-9]+)(?:\s|$)/)
      if (m) {
        clearTimeout(timer)
        resolve(`http://127.0.0.1:${m[1]}`)
      }
    })
    child.once('exit', (code) => {
      clearTimeout(timer)
      reject(new Error(`host exited early (${code}):\n${log}`))
    })
  })
  return { child, address, stop: () => new Promise((r) => { child.kill('SIGTERM'); child.once('exit', () => r()) }) }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2))
  if (opts.help || !opts.confirm) {
    printUsage(opts)
    process.exit(0)
  }
  const baseUrlEnv = process.env.WORKBENCH_LIVE_BASE_URL || ''
  const modelEnv = process.env.WORKBENCH_LIVE_MODEL || ''
  const apiKeyEnv = process.env.WORKBENCH_LIVE_API_KEY || ''
  const protocolEnv = process.env.WORKBENCH_LIVE_PROTOCOL || 'responses'
  const providerEnv = process.env.WORKBENCH_LIVE_PROVIDER || 'live-smoke'
  if (!baseUrlEnv || !modelEnv) {
    throw new Error('缺少 WORKBENCH_LIVE_BASE_URL 或 WORKBENCH_LIVE_MODEL')
  }
  if (!fs.existsSync(opts.binary)) {
    throw new Error(`找不到二进制：${opts.binary}（请先构建或通过 --bin 指定）`)
  }

  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'nexus-live-smoke-'))
  const dataDir = path.join(temp, 'data')
  const workspaceDir = path.join(temp, 'workspace')
  const webDir = path.resolve(__dirname, '../web/dist')
  fs.mkdirSync(dataDir, { recursive: true })
  fs.mkdirSync(workspaceDir, { recursive: true })
  fs.writeFileSync(
    path.join(workspaceDir, 'calc.js'),
    'function add(a, b) { return a - b }\nmodule.exports = { add }\n',
  )
  fs.writeFileSync(
    path.join(workspaceDir, 'calc.test.js'),
    "const assert = require('node:assert/strict');\nconst { add } = require('./calc');\nassert.equal(add(2, 3), 5);\nconsole.log('CALC_TEST_OK');\n",
  )
  execFileSync('git', ['init', '-q'], { cwd: workspaceDir })
  execFileSync('git', ['config', 'user.name', 'Live Smoke'], { cwd: workspaceDir })
  execFileSync('git', ['config', 'user.email', 'smoke@example.invalid'], { cwd: workspaceDir })
  execFileSync('git', ['add', '.'], { cwd: workspaceDir })
  execFileSync('git', ['commit', '-q', '-m', 'init fixture'], { cwd: workspaceDir })

  const host = await startIsolatedHost(opts.binary, dataDir, workspaceDir, webDir)
  const report = {
    startedAt: new Date().toISOString(),
    binary: opts.binary,
    model: modelEnv,
    protocol: protocolEnv,
    results: [],
  }

  try {
    await api(host.address, '/api/model-settings', {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        provider: providerEnv,
        base_url: baseUrlEnv,
        model: modelEnv,
        api_key: apiKeyEnv,
        protocol: protocolEnv,
        stream: true,
      }),
    })

    for (const name of opts.scenarios) {
      const t0 = Date.now()
      try {
        let detail
        if (name === 'basic_streaming') {
          detail = await streamRun(
            host.address,
            {
              thread_id: 'live-basic',
              prompt: '请只回复单词 PONG，不要调用任何工具。',
              workspace_id: 'default',
              permission_mode: 'read-only',
              execution_mode: 'native',
            },
            { timeoutMs: opts.timeoutMs },
          )
          if (detail.status !== 'completed') throw new Error(`unexpected status: ${detail.status}`)
        } else if (name === 'code_edit_and_verify') {
          detail = await streamRun(
            host.address,
            {
              thread_id: 'live-edit',
              prompt: '修复 calc.js 中 add 的实现错误，然后运行 `node calc.test.js` 验证输出 CALC_TEST_OK。',
              workspace_id: 'default',
              permission_mode: 'workspace-write',
              execution_mode: 'native',
            },
            { timeoutMs: opts.timeoutMs },
          )
          const fixed = fs.readFileSync(path.join(workspaceDir, 'calc.js'), 'utf8')
          const testOut = execFileSync(process.execPath, ['calc.test.js'], { cwd: workspaceDir, encoding: 'utf8' })
          if (!testOut.includes('CALC_TEST_OK')) throw new Error(`calc.test.js failed: ${fixed}`)
          detail.verifiedOnDisk = true
        } else if (name === 'git_diff_and_inspect') {
          detail = await streamRun(
            host.address,
            {
              thread_id: 'live-git',
              prompt: '检查当前仓库的 git diff，并用一句话总结 calc.js 的改动。不要修改任何文件。',
              workspace_id: 'default',
              permission_mode: 'read-only',
              execution_mode: 'native',
            },
            { timeoutMs: opts.timeoutMs },
          )
          if (detail.status !== 'completed') throw new Error(`unexpected status: ${detail.status}`)
        } else if (name === 'stream_reconnect_resilience') {
          detail = await streamRun(
            host.address,
            {
              thread_id: 'live-reconnect',
              prompt: '请用 5 行中文简要列出代码评审的 5 个要点，不要调用工具。',
              workspace_id: 'default',
              permission_mode: 'read-only',
              execution_mode: 'native',
            },
            { disconnectAfterEvents: 3, timeoutMs: opts.timeoutMs },
          )
          if (!detail.reconnected || detail.status !== 'completed') {
            throw new Error(`reconnect check failed: ${JSON.stringify(detail)}`)
          }
        } else if (name === 'terminal_cold_create') {
          const list = await api(host.address, '/api/runtime/projects/default/dev/terminals')
          const createStart = Date.now()
          const term = await api(host.address, '/api/runtime/projects/default/dev/terminals', {
            method: 'POST',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ root: list.root, request_id: 'live-term-1', cols: 80, rows: 24 }),
          })
          const createMs = Date.now() - createStart
          await api(host.address, `/api/runtime/projects/default/dev/terminals/${encodeURIComponent(term.id)}`, {
            method: 'DELETE',
          })
          detail = { terminalId: term.id, createMs }
        } else {
          throw new Error(`unknown scenario: ${name}`)
        }
        report.results.push({ scenario: name, ok: true, elapsedMs: Date.now() - t0, detail })
      } catch (err) {
        report.results.push({ scenario: name, ok: false, elapsedMs: Date.now() - t0, error: String(err.message || err) })
      }
    }
  } finally {
    await host.stop()
    fs.rmSync(temp, { recursive: true, force: true })
  }

  report.passed = report.results.filter((r) => r.ok).length
  report.failed = report.results.length - report.passed
  if (opts.reportOut) fs.writeFileSync(opts.reportOut, JSON.stringify(report, null, 2))
  console.log(JSON.stringify(report, null, 2))
  process.exit(report.failed === 0 ? 0 : 1)
}

main().catch((err) => {
  console.error(err.message || err)
  process.exit(1)
})
