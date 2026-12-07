const {openUtility,closeUtility}=require('./ui-navigation.cjs')
// Real temporary Rust host and local stdio fixture; no external model/service.
const {chromium}=require('playwright')
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path')
const {waitProject}=require('./ui-navigation.cjs')
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use the isolated browser fixture')
 const root=fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'capability-lifecycle-')))
 const fixture=path.join(root,'mcp.cjs');fs.copyFileSync(path.resolve(__dirname,'../../../codex-rs/workbench/tests/fixtures/mcp_stdio.cjs'),fixture)
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 const api=async(route,init)=>{const r=await fetch(`${process.env.TEST_BASE_URL}/api/${route}`,init),v=await r.json();assert.equal(r.ok,true,JSON.stringify(v));return v}
 try{
  const p=await browser.newPage({viewport:{width:1280,height:900}}),errors=[],requests=[]
  p.on('pageerror',e=>errors.push(String(e)));p.on('request',r=>{if(r.method()==='POST'&&new URL(r.url()).pathname==='/api/runs/stream')requests.push(r.postDataJSON())})
  await p.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await p.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(p,root);await p.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(p,path.basename(root))
  await p.getByLabel('描述你想完成的任务').fill('生命周期原始记录');await p.getByRole('button',{name:'发送任务',exact:true}).click();await p.locator('.result-text').waitFor()
  const id=await p.evaluate(()=>localStorage.getItem('agent-thread')),initial=await api(`threads/${id}`),project=initial.thread.workspace_id
  const terminals=await api(`runtime/projects/${project}/dev/terminals?thread_id=${id}`)
  for(const t of terminals.terminals)await api(`runtime/projects/${project}/dev/terminals/${t.id}?thread_id=${id}`,{method:'DELETE',headers:{'content-type':'application/json'},body:JSON.stringify({root:terminals.root})})
  const open=async()=>{await openUtility(p,'会话操作');await p.getByLabel('新会话标题').waitFor()}
  await open();await p.getByLabel('新会话标题').fill('官方生命周期验收');await p.getByRole('button',{name:'保存会话标题',exact:true}).click();await p.getByRole('dialog',{name:'聊天工具',exact:true}).waitFor({state:'hidden'})
  assert.equal((await api(`threads/${id}`)).thread.title,'官方生命周期验收')
  await open();assert.equal(await p.getByRole('button',{name:'压缩会话上下文',exact:true}).isEnabled(),false);await p.getByLabel('确认压缩会话上下文').check();await p.getByRole('button',{name:'压缩会话上下文',exact:true}).click();await p.getByText('已完成官方上下文压缩，原始运行与工具证据保留。',{exact:true}).waitFor()
  const after=await api(`threads/${id}`);assert.deepEqual(after.messages.slice(0,initial.messages.length),initial.messages);assert.equal(after.run_options.operation,undefined)
  await closeUtility(p);await p.getByLabel('描述你想完成的任务').fill('压缩后的普通任务');await p.getByRole('button',{name:'发送任务',exact:true}).click();await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===3)
  assert.equal(requests.at(-2).operation,'compact');assert.equal(requests.at(-1).operation,undefined)
  await p.getByRole('navigation',{name:'扩展管理'}).getByRole('button',{name:'插件',exact:true}).click();await p.getByRole('button',{name:'添加 MCP 插件',exact:true}).click()
  const d=p.getByRole('dialog');await d.getByLabel('插件名称').fill('本地生命周期服务');await d.getByLabel('MCP 传输方式').selectOption('stdio');await d.getByLabel('MCP 程序路径').fill(process.execPath);await d.getByLabel('MCP 启动参数').fill(JSON.stringify([fixture,'ok',path.join(root,'missing')]));await d.getByLabel('MCP 授权项目').selectOption(project);await d.getByLabel('MCP 环境变量').fill('{"MCP_FIXTURE_SECRET":"stdio-fixture-secret"}')
  assert.equal(await d.getByLabel('确认本地 MCP 启动权限').isChecked(),false);assert.equal(fs.existsSync(path.join(root,'stdio-starts')),false)
  await d.getByLabel('确认本地 MCP 启动权限').check();await d.getByLabel('MCP 启动参数').fill(JSON.stringify([fixture,'ok',path.join(root,'missing-2')]));assert.equal(await d.getByLabel('确认本地 MCP 启动权限').isChecked(),false)
  await d.getByLabel('确认本地 MCP 启动权限').check();await d.getByRole('button',{name:'添加并连接',exact:true}).click()
  const card=p.locator('.integration-card').filter({has:p.getByRole('heading',{name:'本地生命周期服务',exact:true})});await card.getByText('已启用',{exact:true}).waitFor().catch(async error=>{console.error(await p.locator('body').innerText());throw error});assert.equal(fs.readFileSync(path.join(root,'stdio-starts'),'utf8').trim().split('\n').length,1)
  await card.getByRole('button',{name:'插件设置'}).click();await d.getByLabel('MCP 启动记录').waitFor();assert.equal(await d.getByLabel('MCP 环境变量').inputValue(),'');assert.equal((await d.innerText()).includes('stdio-fixture-secret'),false);await d.getByRole('button',{name:'完成',exact:true}).click()
  await p.getByText('插件操作记录',{exact:true}).click();await p.getByText(/install · completed/).first().waitFor();await p.getByRole('button',{name:'同步官方插件状态',exact:true}).click();await p.getByText('已有插件已接入官方生命周期，原开关和记录保留。',{exact:true}).waitFor()
  assert.deepEqual(errors,[]);console.log('PASS: native rename, explicit budgeted compaction, ordinary tasks, real stdio consent/project/secrets and official plugin receipts/reconciliation UI')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
