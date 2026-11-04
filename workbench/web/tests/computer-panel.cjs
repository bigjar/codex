const {workspaceAction}=require('./ui-navigation.cjs')
// Real React panel with isolated API fixtures; never controls the user's desktop.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path')
;(async()=>{
 const b=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await b.newPage({viewport:{width:1440,height:900}}),errors=[];page.on('pageerror',e=>errors.push(String(e)))
  let allowed=[],always=[],snapshot,busy=false,uncertain=false,canAcknowledge=false,permissions={accessibility:false,screen_capture:false,pid:101};const posts=[],jpeg=fs.readFileSync(path.resolve(__dirname,'../../../codex-rs/workbench/tests/fixtures/computer.jpg')).toString('base64')
  const until=async check=>{for(let i=0;i<250;i++){if(check())return;await new Promise(r=>setTimeout(r,20))}throw Error('Permission transition timed out')}
  const automatic=()=>posts.filter(p=>p.operation==='permissions'&&p.body.automatic===true)
  await page.route('**/api/computer/**',async route=>{
   const req=route.request(),url=new URL(req.url());let payload
   if(req.method()==='GET')payload={ok:true,result:{available:true,permissions,apps:[{app_id:'fixture.app',name:'测试应用'}],allowed_apps:[...new Set([...allowed,...always.map(a=>a.app_id)])],session_apps:allowed,always_apps:always,busy,uncertain,can_acknowledge:canAcknowledge,snapshot}}
   else{const body=req.postDataJSON();posts.push({operation:url.pathname.split('/').at(-1),body});assert.equal(typeof body.workspace_id,'string');const operation=posts.at(-1).operation
    if(operation==='allow'){if(body.scope==='always'){always=body.enabled?[{app_id:body.app_id,name:body.name||'测试应用'}]:[];allowed=[]}else{allowed=body.enabled?['fixture.app']:[]}snapshot=undefined}
    if(operation==='snapshot'){snapshot={app_id:'fixture.app',window_id:1,revision:'fixture-revision',point_width:32,point_height:32,ax_text:'原生窗口中文证据',windows:[{window_id:1,title:'测试窗口'}],screenshot:{data:jpeg,mime_type:'image/jpeg',width:32,height:32}}}
    if(operation==='acknowledge')uncertain=false
    payload={ok:true,result:snapshot||{}}
    if(operation==='reference'){assert.equal(body.revision,'fixture-revision');const thread=url.pathname.split('/')[3],uploaded=await fetch(`${process.env.TEST_BASE_URL}/api/runtime/projects/${encodeURIComponent(body.workspace_id)}/dev/attachments`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({thread_id:thread,files:[{name:'desktop-snapshot.jpg',data:jpeg}]})});assert.equal(uploaded.status,200,await uploaded.clone().text());payload={attachment:(await uploaded.json()).attachments[0]}}
   }
   await route.fulfill({contentType:'application/json',body:JSON.stringify(payload)})
  })
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await page.getByLabel('描述你想完成的任务').fill('桌面面板测试');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByText('固定模型：任务已处理。',{exact:true}).waitFor()
  assert.equal(posts.length,0,'app startup must not request system permissions')
  await workspaceAction(page,'桌面');const panel=page.getByRole('complementary',{name:'原生桌面面板'});await panel.getByText(/屏幕录制：未授权/).waitFor();await until(()=>automatic().length===1)
  await page.waitForTimeout(1700);assert.equal(automatic().length,1,'polling must not reopen permission pages')
  permissions.accessibility=true;await until(()=>automatic().length===2)
  permissions.screen_capture=true;await panel.getByText(/屏幕录制：已授权/).waitFor();assert.equal(automatic().length,2,'both permissions granted must stop automatic guidance')
  await panel.getByLabel('桌面应用').selectOption('fixture.app');assert.equal(await panel.getByRole('button',{name:'刷新应用现场',exact:true}).isDisabled(),true)
  await panel.getByRole('button',{name:'允许当前聊天',exact:true}).click();await panel.getByRole('button',{name:'撤销当前聊天授权',exact:true}).waitFor();await panel.getByRole('button',{name:'刷新应用现场',exact:true}).click();await panel.getByAltText('获授权原生应用窗口截图').waitFor();await panel.getByText('窗口文本',{exact:true}).click();await panel.getByText('原生窗口中文证据',{exact:true}).waitFor()
  await panel.getByRole('button',{name:'引用到聊天',exact:true}).click();await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('fixture-revision'));await page.locator('.composer .attachment-chip').filter({hasText:'desktop-snapshot.jpg'}).waitFor()
  await panel.getByRole('button',{name:'始终允许',exact:true}).click();await panel.getByRole('button',{name:'已始终允许',exact:true}).waitFor();assert.equal(posts.at(-1).body.scope,'always');await page.reload({waitUntil:'domcontentloaded'});await workspaceAction(page,'桌面');await panel.getByRole('button',{name:'撤销始终允许 测试应用',exact:true}).waitFor();await panel.getByLabel('桌面应用').selectOption('fixture.app');assert.equal(await panel.getByRole('button',{name:'刷新应用现场',exact:true}).isDisabled(),false);await panel.getByRole('button',{name:'撤销始终允许 测试应用',exact:true}).click();await panel.getByRole('button',{name:'始终允许',exact:true}).waitFor();assert.equal(await panel.getByRole('button',{name:'刷新应用现场',exact:true}).isDisabled(),true);await panel.getByRole('button',{name:'允许当前聊天',exact:true}).click();await panel.getByRole('button',{name:'刷新应用现场',exact:true}).click();await panel.getByAltText('获授权原生应用窗口截图').waitFor();
  busy=true;await panel.getByText(/模型正在使用桌面/).waitFor();assert.equal(await panel.getByRole('button',{name:'刷新应用现场',exact:true}).isDisabled(),true);assert.equal(await panel.getByRole('button',{name:'撤销当前聊天授权',exact:true}).isDisabled(),true)
  busy=false;uncertain=true;canAcknowledge=false;await panel.getByText(/上次操作结果未知/).waitFor();assert.equal(await panel.getByRole('button',{name:'已核对现场，解除暂停',exact:true}).isDisabled(),true)
  canAcknowledge=true;await page.waitForFunction(()=>!Array.from(document.querySelectorAll('.computer-panel button')).find(b=>b.textContent==='已核对现场，解除暂停')?.disabled);await panel.getByRole('button',{name:'已核对现场，解除暂停',exact:true}).click();await panel.getByText(/上次操作结果未知/).waitFor({state:'hidden'})
  await panel.getByRole('button',{name:'申请 macOS 权限',exact:true}).click();assert.equal(posts.filter(p=>p.operation==='permissions'&&p.body.automatic!==true).length,1)
  await page.setViewportSize({width:390,height:844});assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'computer-panel.png')})
  await workspaceAction(page,'浏览器');await panel.waitFor({state:'hidden'});assert.deepEqual(errors,[])
  console.log('PASS: automatic two-permission guidance/order/dedup/granted stop and manual retry, session/persistent grants/reload/revoke, screenshot/text/reference, lease and global uncertainty UI, mobile and panel switching')
 }finally{await b.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
