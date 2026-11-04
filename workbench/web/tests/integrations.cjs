// Disposable API fixtures: no business configuration, account or model is used.
const {chromium} = require('playwright')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')

;(async () => {
  const directory = process.env.SCREENSHOT_DIR || '/tmp/codex-workbench-global-scope-20261009'
  fs.mkdirSync(directory, {recursive: true})
  if (process.env.SCREENSHOT_PATH) fs.mkdirSync(path.dirname(process.env.SCREENSHOT_PATH), {recursive: true})
  const browser = await chromium.launch({headless: true, ...(process.env.CHROME_PATH ? {executablePath: process.env.CHROME_PATH} : {})})
  try {
    const page = await browser.newPage({viewport: {width: 1360, height: 940}})
    const errors = []; page.on('pageerror', e => {errors.push(String(e)); console.error(e.stack)})
    const catalog = [{id: 'code-review', name: '代码审查', version: '1.0.0', description: '审查代码变更。', kind: 'skill', connector: false, skills: [{name: 'review', description: '有证据的代码审查'}]}]
    const installed = [], states = {}, globalStates = {}, skillFlags = {}, globalSkillFlags = {}, connectors = [{id: 'conn-legacy', name: '旧服务配置', url: 'https://legacy.example/mcp', has_token: true, connected: false, error: '', tools: []}]
    let counter = 0
    const local = {id: 'local:audit', name: 'audit', description: '本地审查流程', source: 'local', enabled: true, parent_enabled: true, removable: false, path: 'skills/audit/SKILL.md'}
    const connection = (p, ws) => connectors.find(c => c.id === (ws && states[ws]?.[p.id]?.connector_id || p.connector_id))
    const allowed = (p, ws) => (globalStates[p.id]?.enabled ?? true) && (ws ? states[ws]?.[p.id]?.enabled ?? true : true)
    const projectPlugins = ws => installed.map(p => ({...p, enabled: allowed(p, ws), global_enabled: globalStates[p.id]?.enabled ?? true, overridden: !!(ws && states[ws]?.[p.id]), override_count: Object.values(states).filter(v => v[p.id]).length, connection: connection(p, ws) || null, ready: !p.connector || !!connection(p, ws)?.connected}))
    const projectSkills = (ws, context = 'default') => [
      {...local, workspace_id: ws || context, scope: 'project', enabled: skillFlags[ws || context]?.[local.id] ?? true},
      ...installed.flatMap(p => (p.skills || []).map(s => ({id: p.id + '.' + s.name, name: p.source === 'skill-import' ? p.name : s.name, description: s.description, path: 'plugin:' + p.id + '.' + s.name, source: p.source === 'skill-import' ? 'imported' : 'plugin', plugin_id: p.id, plugin_name: p.name,
        enabled: allowed(p, ws) && (globalSkillFlags[p.id + '.' + s.name] ?? true) && (ws ? skillFlags[ws]?.[p.id + '.' + s.name] ?? true : true), parent_enabled: allowed(p, ws), removable: p.source === 'skill-import', scope: 'global',
        global_enabled: (globalStates[p.id]?.enabled ?? true) && (globalSkillFlags[p.id + '.' + s.name] ?? true), overridden: !!(ws && (states[ws]?.[p.id] || skillFlags[ws]?.[p.id + '.' + s.name] !== undefined)), skill_overridden: !!ws && skillFlags[ws]?.[p.id + '.' + s.name] !== undefined}))),
    ]
    await page.route('**/api/**', async route => {
      const req = route.request(), url = new URL(req.url()), method = req.method(), pathname = url.pathname
      const data = req.postDataJSON() || {}, ws = url.searchParams.get('workspace_id'), context = url.searchParams.get('context_workspace_id') || 'default'
      let result = {}, status = 200
      if (pathname === '/api/health') result = {model: {provider: '模拟服务', model: 'fixture', configured: true}}
      else if (pathname === '/api/runtime/projects') result = {projects: [{id: 'default', name: '项目 A', path: '/tmp/A'}, {id: 'other', name: '项目 B', path: '/tmp/B'}]}
      else if (pathname === '/api/runtime/options') result = {workspaces: [{id: 'default', path: '/tmp/A'}, {id: 'other', path: '/tmp/B'}], profiles: {}, models: {roles: {}}}
      else if (pathname === '/api/runtime/memories') result = {memories: []}
      else if (pathname === '/api/threads') result = {threads: []}
      else if (pathname === '/api/scheduled-tasks') result = {tasks: []}
      else if (pathname === '/api/runs') result = {runs: []}
      else if (pathname === '/api/integrations/connectors') result = {connectors}
      else if (pathname.includes('/connectors/') && pathname.endsWith('/tools')) {
        connectors.find(c => c.id === pathname.split('/')[4]).tools.find(t => t.name === data.name).policy = data.policy
      } else if (pathname === '/api/integrations/plugins/mcp') {
        const id = 'mcp-' + (++counter)
        const c = data.connector_id ? connectors.find(c => c.id === data.connector_id) : {id: 'conn-' + counter, name: data.name, url: data.url, has_token: !!data.token, connected: true, error: '', tools: [{name: 'lookup', description: '查询条目', policy: 'approval'}]}
        if (!data.connector_id) connectors.push(c)
        c.connected = data.name !== '失败服务'; c.error = c.connected ? '' : '服务测试失败，请在插件设置中重试'
        installed.push({id, name: data.name, description: '通过 MCP 调用服务工具。', version: '1.0.0', kind: 'tools', connector: true, connector_id: c.id, source: 'mcp', skills: []})
        globalStates[id] = {enabled: true}
        result = {id, connection: c}
      } else if (pathname === '/api/integrations/plugins') {
        if (method === 'POST') {
          const p = data.catalog_id ? {...catalog.find(p => p.id === data.catalog_id), source: 'catalog'} : {...data.manifest, kind: 'skill', source: 'manifest-import'}
          installed.push(p); globalStates[p.id] = {enabled: true}; result = {id: p.id}
        } else result = {installed: projectPlugins(ws), catalog, errors: []}
      } else if (pathname.startsWith('/api/integrations/plugins/')) {
        const parts = pathname.split('/'), id = decodeURIComponent(parts[4]), p = installed.find(p => p.id === id)
        if(parts[5]==='connections') { assert.equal(parts[6],connection(p,ws).id);parts.splice(6,1);parts[5]='connection' }
        if (parts[5] === 'connection') {
          const c = connection(p, ws)
          if (parts[6] === 'test') {c.connected = true; c.error = ''; c.tools = [{name: 'lookup', description: '查询条目', policy: 'approval'}]}
          else if (parts[6] === 'disconnect') c.connected = false
          else if (method === 'PUT') {c.url = data.url; if (data.token !== undefined) c.has_token = !!data.token}
          result = c
        } else if (method === 'PATCH') {if (ws) {states[ws] ||= {}; if (data.enabled === null) delete states[ws][id]; else states[ws][id] = {...states[ws][id], ...data}} else globalStates[id] = {...globalStates[id], ...data}}
        else if (method === 'DELETE') installed.splice(installed.indexOf(p), 1)
      } else if (pathname === '/api/integrations/skills') {
        if (method === 'POST') {
          const p = {id: 'skill-weekly', name: 'weekly-report', description: '生成周报', version: '1.0.0', connector: false, kind: 'skill', source: 'skill-import', skills: [{name: 'instructions', description: '生成周报', content: data.content}]}
          installed.push(p); globalStates[p.id] = {enabled: true}; result = {id: p.id + '.instructions'}
        } else result = {skills: projectSkills(ws, context), errors: [{path: 'skills/invalid/SKILL.md', error: 'missing field description'}]}
      } else if (pathname.startsWith('/api/integrations/skills/')) {
        const id = decodeURIComponent(pathname.split('/')[4]), skill = projectSkills(ws, context).find(s => s.id === id)
        if (method === 'GET') result = {content: skill.source === 'local' ? '# Audit\n读取事实后审查。' : '# 技能流程\n按照来源和证据完成任务。'}
        else if (method === 'PATCH') {if (ws) {skillFlags[ws] ||= {}; if (data.enabled === null) delete skillFlags[ws][id]; else skillFlags[ws][id] = data.enabled} else {globalSkillFlags[id] = data.enabled; if (skill.source === 'imported') globalStates[skill.plugin_id] = {enabled: data.enabled}}}
        else if (method === 'DELETE') installed.splice(installed.findIndex(p => p.id === skill.plugin_id), 1)
      } else if (pathname.startsWith('/api/integrations/')) {status = 404; result = {detail: 'Unexpected integration request: ' + pathname}}
      await route.fulfill({status, json: result})
    })
    const open = async name => {
      await page.locator('.navigation-rail').waitFor()
      await page.getByRole('navigation', {name: '扩展管理'}).getByRole('button', {name:'插件', exact: true}).click()
      if(await page.getByRole('button',{name:'显示侧边栏',exact:true}).count())await page.getByRole('button',{name:'显示侧边栏',exact:true}).click()
      await page.locator('.sidebar').getByRole('navigation',{name:'自定义',exact:true}).getByRole('button',{name,exact:true}).click()
      await page.locator('.integrations-page h1').waitFor()
      if(name==='技能') await page.getByRole('tab',{name:/已安装/}).click()
    }
    const card = name => page.locator('.integration-card').filter({has: page.getByRole('heading', {name, exact: true})})
    const dialog = page.getByRole('dialog')
    await page.goto(process.env.TEST_BASE_URL || 'http://127.0.0.1:8773/', {waitUntil: 'networkidle'})
    await page.getByLabel('描述你想完成的任务').fill('保留这段草稿')
    await open('插件')
    assert.equal(await page.getByRole('navigation', {name: '扩展管理'}).getByRole('button', {name: '连接器', exact: true}).count(), 0)
    await page.getByRole('button', {name: '添加 MCP 插件', exact: true}).click()
    await dialog.getByLabel('插件名称').fill('团队知识库')
    await dialog.getByLabel('服务地址').fill('https://example.com/mcp')
    await dialog.getByLabel('Bearer Token').fill('browser-fixture-secret')
    await dialog.getByRole('button', {name: '添加并连接'}).click()
    await card('团队知识库').getByText('已启用', {exact: true}).waitFor()
    assert.equal(await page.locator('body').innerText().then(s => s.includes('browser-fixture-secret')), false)
    assert.equal(await page.getByRole('heading', {name: 'MCP 服务工具', exact: true}).count(), 0)
    await card('团队知识库').getByRole('button', {name: '插件设置'}).click()
    assert.equal(await dialog.getByLabel('Bearer Token').inputValue(), '')
    await dialog.getByLabel('团队知识库 lookup 权限').selectOption('read')
    await dialog.getByRole('button', {name: '断开服务'}).click()
    await dialog.getByRole('button', {name: '断开服务'}).waitFor({state: 'detached'})
    await dialog.getByRole('button', {name: '测试连接'}).click()
    await dialog.getByRole('status').getByText('连接测试成功。').waitFor()
    await dialog.getByRole('button', {name: '完成', exact: true}).click()
    await page.getByRole('button', {name: '返回对话'}).click()
    assert.equal(await page.getByLabel('描述你想完成的任务').inputValue(), '保留这段草稿')
    await open('插件')
    await page.getByRole('tab', {name: '插件目录'}).click()
    await card('代码审查').getByRole('button', {name: '安装', exact: true}).click()
    await card('代码审查').getByRole('button', {name: '已安装', exact: true}).waitFor()
    await page.getByRole('tab', {name: /已安装/}).click()
        await card('代码审查').getByText('已启用', {exact: true}).waitFor()
    await page.getByRole('button', {name: '导入插件', exact: true}).click()
    await dialog.getByLabel('插件内容').fill('{broken')
    await dialog.getByRole('button', {name: '导入', exact: true}).click()
    await dialog.getByRole('alert').waitFor()
    await page.keyboard.press('Escape')
    await open('技能')
    await page.getByText('skills/invalid/SKILL.md：missing field description', {exact: true}).waitFor()
    await card('audit').getByRole('button', {name: '查看技能'}).click()
    await dialog.locator('pre').getByText('读取事实后审查。', {exact: false}).waitFor()
    await page.keyboard.press('Escape')
    await card('audit').getByRole('button', {name: '停用', exact: true}).click()
    await card('audit').getByText('已停用', {exact: true}).waitFor()
    await card('review').getByRole('button', {name: '停用', exact: true}).click()
    await card('review').getByText('已停用', {exact: true}).waitFor()
    await page.getByRole('button', {name: '导入技能', exact: true}).first().click()
    await dialog.getByLabel('技能内容').fill('---\nname: weekly-report\ndescription: 生成周报\n---\n# 周报流程')
    await dialog.getByRole('button', {name: '导入', exact: true}).click()
    await card('weekly-report').getByText('已启用', {exact: true}).waitFor()
    await page.getByLabel('技能来源').selectOption('imported')
    assert.equal(await page.locator('.integration-card').count(), 1)
    await page.getByLabel('技能来源').selectOption('all')
    await page.reload({waitUntil: 'networkidle'}); await open('技能')
    await card('audit').getByText('已停用', {exact: true}).waitFor()
    await card('weekly-report').getByText('已启用', {exact: true}).waitFor()
    assert.equal(await page.getByLabel('扩展应用项目').count(), 0)
    assert.equal(await page.getByLabel('扩展管理范围').isVisible(), false)
    await page.locator('.integration-project-overrides > summary').click()
    await page.getByLabel('扩展管理范围').selectOption('other')
    await card('audit').getByText('已启用', {exact: true}).waitFor()
    await card('weekly-report').getByText('已启用', {exact: true}).waitFor()
    await card('weekly-report').getByRole('button', {name: '停用此项目', exact: true}).click()
    await card('weekly-report').getByText('已停用', {exact: true}).waitFor()
    await card('weekly-report').getByRole('button', {name: '恢复继承', exact: true}).click()
    await card('weekly-report').getByText('已启用', {exact: true}).waitFor()
    await page.getByLabel('扩展管理范围').selectOption('default')
    await card('audit').getByText('已停用', {exact: true}).waitFor()
    await card('review').getByText('已停用', {exact: true}).waitFor()
    await page.getByLabel('扩展管理范围').selectOption('')
    await open('插件')
    await card('代码审查').getByText('已启用', {exact: true}).waitFor()
    assert.equal(await card('audit').count(), 0)
    assert.equal(await card('weekly-report').count(), 0)
    await page.locator('.integration-project-overrides > summary').click()
    await page.getByLabel('扩展管理范围').selectOption('other')
    await card('团队知识库').getByText('已启用', {exact: true}).waitFor()
    await card('团队知识库').getByRole('button', {name: '停用此项目', exact: true}).click()
    await card('团队知识库').getByText('已停用', {exact: true}).waitFor()
    await page.getByLabel('扩展管理范围').selectOption('')
    await card('团队知识库').getByRole('button', {name: '停用', exact: true}).click()
    await card('团队知识库').getByText('已停用', {exact: true}).waitFor()
    await page.getByLabel('扩展管理范围').selectOption('other')
    await card('团队知识库').getByRole('button', {name: '恢复继承', exact: true}).click()
    await card('团队知识库').getByText('已停用', {exact: true}).waitFor()
    await page.getByLabel('扩展管理范围').selectOption('')
    await card('团队知识库').getByRole('button', {name: '启用', exact: true}).click()
    await card('团队知识库').getByText('已启用', {exact: true}).waitFor()
    await page.getByRole('button', {name: '添加 MCP 插件', exact: true}).click()
    await dialog.getByLabel('插件名称').fill('迁移服务')
    await dialog.getByLabel('服务配置').selectOption('conn-legacy')
    await dialog.getByRole('button', {name: '添加并连接'}).click()
    await card('迁移服务').waitFor()
    await page.getByRole('button', {name: '添加 MCP 插件', exact: true}).click()
    await dialog.getByLabel('插件名称').fill('失败服务')
    await dialog.getByLabel('服务地址').fill('https://failed.example/mcp')
    await dialog.getByRole('button', {name: '添加并连接'}).click()
    await card('失败服务').getByText('待连接', {exact: true}).waitFor()
    assert.equal(await card('失败服务').count(), 1)
    await card('失败服务').getByRole('button', {name: '插件设置'}).click()
    await dialog.getByRole('button', {name: '测试连接'}).click()
    await dialog.getByRole('status').getByText('连接测试成功。').waitFor()
    await dialog.getByRole('button', {name: '完成', exact: true}).click()
    await card('失败服务').getByText('已启用', {exact: true}).waitFor()
    assert.equal(await page.getByRole('alert').count(), 0)
    if (await page.locator('.integration-project-overrides[open]').count()) await page.locator('.integration-project-overrides > summary').click()
    await page.screenshot({path: process.env.SCREENSHOT_PATH || directory + '/plugins-desktop.png', fullPage: true})
    await open('技能')
    page.once('dialog', d => d.accept())
    await card('weekly-report').getByRole('button', {name: '移除', exact: true}).click()
    await card('weekly-report').waitFor({state: 'detached'})
    await page.setViewportSize({width: 390, height: 844})
    await page.getByRole('navigation', {name: '任务管理'}).getByRole('button', {name: '任务',exact:true}).waitFor()
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 2), false)
    await page.screenshot({path: directory + '/skills-mobile.png', fullPage: true})
    await page.getByRole('button', {name: '返回对话'}).click()
    assert.equal(await page.locator('.composer').count(), 1)
    assert.deepEqual(errors, [])
    console.log('PASS: plugins/skills navigation, direct MCP install/settings/permissions, legacy profiles, failed connection retry, standalone/bundled/local Skills, global inheritance, project restrictions/reset, master disable, local scope, refresh, draft preservation and mobile layout')
  } finally {await browser.close()}
})().catch(error => {console.error(error); process.exitCode = 1})
