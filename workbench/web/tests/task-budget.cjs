const {openUtility,closeUtility}=require('./ui-navigation.cjs')
const draftFixture=require('./draft-fixture.cjs')()
// Isolated API fixtures: never starts a business run or calls a model.
const {chromium} = require('playwright')
const assert = require('node:assert/strict')
;(async () => {
 const browser = await chromium.launch({headless:true, ...(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {})})
 try {
  const page = await browser.newPage()
  await page.addInitScript(() => localStorage.setItem('agent-thread','budget-fixture'))
  let resumed
  await page.route('**/api/**', async route => {
 if(await draftFixture(route))return

   const path = new URL(route.request().url()).pathname
   let data = {}
   if(path === '/api/threads') data = {threads:[{id:'budget-fixture',title:'Budget fixture',workspace_id:'default'}]}
   else if(path === '/api/threads/budget-fixture') data = {thread:{id:'budget-fixture',title:'Budget fixture'},messages:[],memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[],budget_tokens:120000}}
   else if(path === '/api/health') data = {model:{model:'fixture',configured:true}}
   else if(path === '/api/runtime/projects') data = {projects:[{id:'default',name:'fixture',path:'/tmp/fixture'}]}
   else if(path === '/api/runtime/options') data = {workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}}
   else if(path === '/api/runtime/memories') data = {memories:[]}
   else if(path === '/api/scheduled-tasks') data = {tasks:[]}
   else if(path === '/api/runs') data = {runs:[{id:'old',status:'paused',usage:'{}'}]}
   else if(path === '/api/runs/old/resume') {resumed=route.request().postDataJSON(); return route.fulfill({status:409,json:{detail:'fixture stops here'}})}
   await route.fulfill({json:data})
  })
  await page.goto(process.env.TEST_BASE_URL || 'http://127.0.0.1:5174/',{waitUntil:'networkidle'})
  await openUtility(page,'任务设置')
  assert.equal(await page.getByLabel('主任务模型',{exact:true}).count(),1)
  assert.equal(await page.getByLabel('审查模型',{exact:true}).count(),1)
  assert.equal(await page.getByLabel('研究模型',{exact:true}).count(),0)
  assert.equal(await page.getByLabel('代码模型',{exact:true}).count(),0)
  assert.equal(await page.getByLabel('测试模型',{exact:true}).count(),0)
  assert.equal(await page.getByLabel('累计 token 上限',{exact:true}).inputValue(),'120000')
  await page.getByLabel('累计 token 上限',{exact:true}).fill('3000000')
  assert.equal(await page.getByLabel('累计 token 上限',{exact:true}).inputValue(),'3000000')
  await page.getByLabel('任务累计 token 预算',{exact:true}).selectOption('unlimited')
  assert.equal(await page.getByLabel('累计 token 上限',{exact:true}).count(),0)
  await openUtility(page,'运行记录')
  await page.getByRole('button',{name:'继续任务',exact:true}).click()
  await page.getByText('fixture stops here',{exact:false}).first().waitFor()
  assert.deepEqual(resumed,{budget_tokens:null})
  await page.reload({waitUntil:'networkidle'})
  await openUtility(page,'任务设置')
  assert.equal(await page.getByLabel('累计 token 上限',{exact:true}).inputValue(),'120000')
  await closeUtility(page);await page.getByRole('button',{name:'新聊天',exact:true}).click()
  if(!(await page.getByLabel('任务累计 token 预算',{exact:true}).isVisible())) await openUtility(page,'任务设置')
  assert.equal(await page.getByLabel('任务累计 token 预算',{exact:true}).inputValue(),'unlimited')
  console.log('PASS: historical limit, custom limit, unlimited resume payload, reload and new-task default')
 } finally {await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
