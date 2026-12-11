// Real local host + local fake HTTP providers; no paid model or user profile touched.
const http = require('node:http')
const assert = require('node:assert/strict')
const { chromium } = require('playwright')
const { openSettingsSection } = require('./ui-navigation.cjs')

function startSecondProvider() {
  const seen = { modelsAuth: [], chatCalls: [] }
  const server = http.createServer((req, res) => {
    const chunks = []
    req.on('data', (c) => chunks.push(c))
    req.on('end', () => {
      const auth = req.headers.authorization || ''
      if (req.method === 'GET' && req.url === '/v1/models') {
        seen.modelsAuth.push(auth)
        res.writeHead(200, { 'content-type': 'application/json' })
        res.end(
          JSON.stringify({
            data: [
              { id: 'deepseek-chat', owned_by: 'deepseek' },
              { id: 'deepseek-reasoner', owned_by: 'deepseek' },
            ],
          }),
        )
        return
      }
      if (req.method === 'POST' && req.url === '/v1/chat/completions') {
        const payload = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
        seen.chatCalls.push({ auth, model: payload.model })
        const reply = `SECOND_PROVIDER_REPLY:${payload.model}`
        if (payload.stream) {
          res.writeHead(200, { 'content-type': 'text/event-stream' })
          res.write(
            `data: ${JSON.stringify({
              id: 'chatcmpl-second',
              choices: [{ index: 0, delta: { role: 'assistant', content: reply }, finish_reason: null }],
            })}\n\n`,
          )
          res.write(
            `data: ${JSON.stringify({
              id: 'chatcmpl-second',
              choices: [{ index: 0, delta: {}, finish_reason: 'stop' }],
              usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
            })}\n\n`,
          )
          res.end('data: [DONE]\n\n')
          return
        }
        res.writeHead(200, { 'content-type': 'application/json' })
        res.end(
          JSON.stringify({
            id: 'chatcmpl-second',
            choices: [
              {
                index: 0,
                message: {
                  role: 'assistant',
                  content: reply,
                },
                finish_reason: 'stop',
              },
            ],
            usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
          }),
        )
        return
      }
      res.writeHead(404, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ error: { message: 'not found' } }))
    })
  })
  return new Promise((resolve) =>
    server.listen(0, '127.0.0.1', () =>
      resolve({
        server,
        seen,
        baseUrl: `http://127.0.0.1:${server.address().port}/v1`,
      }),
    ),
  )
}

;(async () => {
  const base = process.env.TEST_BASE_URL
  if (!base) throw Error('Use tests/run.cjs multi-provider-models')
  const api = async (url, body, method = body ? 'PUT' : 'GET') => {
    const response = await fetch(base + url, {
      method,
      headers: { 'content-type': 'application/json' },
      ...(body ? { body: JSON.stringify(body) } : {}),
    })
    const value = await response.json()
    assert.equal(response.status, 200, JSON.stringify(value))
    return value
  }

  const original = await api('/api/model-settings')
  const second = await startSecondProvider()
  const browser = await chromium.launch({
    headless: true,
    ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {}),
  })

  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } })
    const errors = []
    page.on('pageerror', (e) => errors.push(String(e)))
    page.setDefaultTimeout(20000)

    await page.goto(base, { waitUntil: 'networkidle' })
    await page.getByLabel('描述你想完成的任务').waitFor()

    // Open Settings -> 模型 directly (embedded manager, no modal required)
    await openSettingsSection(page, '模型')
    const section = page.locator('section[aria-label="模型"]')
    await section.getByRole('button', { name: '添加供应商', exact: true }).waitFor()
    assert.equal(await page.getByRole('dialog', { name: '模型提供商' }).count(), 0)

    // Add a second provider via preset
    await section.getByRole('button', { name: '添加供应商', exact: true }).click()
    await section.getByRole('button', { name: /^DeepSeek/ }).click()

    // Point to local fake second provider and fill API key
    await section.getByLabel('API 地址').fill(second.baseUrl)
    await section.getByLabel('API Key').fill('second-provider-secret')

    // Discover remote models explicitly
    await section.getByRole('button', { name: '获取模型列表', exact: true }).click()
    const discoverRegion = section.getByRole('region', { name: '可用模型列表', exact: true })
    await discoverRegion.getByText('deepseek-reasoner', { exact: true }).waitFor()
    assert.equal(second.seen.modelsAuth.at(-1), 'Bearer second-provider-secret')

    // Pre-save connection test
    await section.getByRole('button', { name: '测试连接', exact: true }).click()
    await section.getByText(/连接成功/).waitFor()
    assert.equal(second.seen.chatCalls.length >= 1, true)
    assert.equal(second.seen.chatCalls.at(-1).auth, 'Bearer second-provider-secret')

    // Save multi-provider config
    await section.getByRole('button', { name: '保存并使用', exact: true }).click()
    await section.getByText('模型配置已保存，新任务立即生效。', { exact: true }).waitFor()

    const saved = await api('/api/model-settings')
    assert.equal(saved.providers.length, 2)
    assert.equal(JSON.stringify(saved).includes('second-provider-secret'), false)

    // Return to chat and switch across providers in ComposerModelPicker
    await page.getByRole('button', { name: '返回聊天', exact: true }).click()
    await page.getByRole('button', { name: /^选择模型：/ }).click()
    await page.getByRole('menuitemradio', { name: 'DeepSeek · deepseek-chat', exact: true }).click()

    // Send a real task and confirm it hits the second provider with its own credentials
    const beforeSecondCalls = second.seen.chatCalls.length
    const input = page.getByRole('textbox', { name: '描述你想完成的任务' })
    await input.fill('验证跨供应商切换')
    await page.getByRole('button', { name: '发送任务', exact: true }).click()
    await page.getByRole('button', { name: '停止任务', exact: true }).waitFor({ state: 'hidden' })
    await page.locator('.assistant-message .result-text').getByText('SECOND_PROVIDER_REPLY:deepseek-chat').waitFor()
    assert.ok(second.seen.chatCalls.length > beforeSecondCalls)
    assert.equal(second.seen.chatCalls.at(-1).model, 'deepseek-chat')
    assert.equal(second.seen.chatCalls.at(-1).auth, 'Bearer second-provider-secret')

    assert.deepEqual(errors, [])
    console.log(
      'PASS: embedded multi-provider model manager, preset add, explicit discover/test, secret masking, and cross-provider run routing',
    )
  } finally {
    await api('/api/model-settings', original).catch(() => {})
    await browser.close()
    second.server.closeAllConnections?.()
    second.server.close()
  }
})().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
