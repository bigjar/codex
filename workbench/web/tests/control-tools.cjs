const {useNativeTools}=require('./ui-navigation.cjs')
// Real host + builtin controls. Refresh must keep the same pending UI request.
const {chromium}=require('playwright'),assert=require('node:assert/strict')
;(async()=>{
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[]
  page.setDefaultTimeout(20000);page.on('pageerror',error=>errors.push(String(error)))
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
  await useNativeTools(page)
  await page.getByLabel('描述你想完成的任务').fill('CONTROL_TOOLS')
  await page.getByRole('button',{name:'发送任务',exact:true}).click()
  await page.locator('.question-card').getByText('请选择实施方案',{exact:true}).waitFor()
  assert.equal(await page.locator('.question-card').getByRole('button',{name:'提交回答',exact:true}).isEnabled(),false)
  const thread=await page.evaluate(()=>localStorage.getItem('agent-thread'))
  const run=await fetch(`${process.env.TEST_BASE_URL}/api/threads/${thread}`).then(r=>r.json())
  const rid=run.active_run?.id
  assert.ok(rid,JSON.stringify(run))
  const before=await fetch(`${process.env.TEST_BASE_URL}/api/runs/${rid}`).then(r=>r.json())
  const id=before.interactions[0].id
  await page.reload({waitUntil:'domcontentloaded'})
  await page.locator('.question-card').getByText('请选择实施方案',{exact:true}).waitFor()
  const after=await fetch(`${process.env.TEST_BASE_URL}/api/runs/${rid}`).then(r=>r.json())
  assert.equal(after.interactions[0].id,id)
  await page.locator('.question-card input').fill('自定义方案')
  await page.locator('.question-card').getByRole('button',{name:'提交回答',exact:true}).click()
  await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
  await page.locator('.assistant-message--history').getByText('CONTROL_TOOLS 已完成',{exact:true}).waitFor()
  await page.reload({waitUntil:'domcontentloaded'})
  assert.equal(await page.locator('.question-card').count(),0)
  const finished=await fetch(`${process.env.TEST_BASE_URL}/api/runs/${rid}`).then(r=>r.json())
  assert.equal(finished.status,'completed')
  const detail=await fetch(`${process.env.TEST_BASE_URL}/api/threads/${thread}`).then(r=>r.json())
  const trace=detail.messages.find(m=>m.role==='assistant'&&m.run_id===rid).run_trace.events
  assert.ok(trace.some(e=>e.kind==='plan_update'&&e.items[0].status==='completed'))
  assert.ok(trace.some(e=>e.kind==='tool_output_delta'&&e.tool==='request_user_input'&&JSON.parse(e.text).result.answers.choice.answers[0]==='自定义方案'))
  assert.deepEqual(errors,[])
  await require('./user-question-card.cjs')(browser)
  console.log('PASS: builtin Todo/question UI, custom answer, refresh/reconnect and persisted evidence')
 }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
