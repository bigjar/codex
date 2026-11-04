// Actual React component with synthetic requests; no model, account or user data.
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path')
module.exports=async function questionCard(browser){
 const {createServer}=await import('vite'),react=(await import('@vitejs/plugin-react')).default
 const web=path.resolve(__dirname,'..'),temp=fs.mkdtempSync(path.join(os.tmpdir(),'nexus-question-ui-'))
 let server,page;const errors=[]
 try{
  fs.writeFileSync(path.join(temp,'index.html'),'<html><meta charset="utf-8"><div id="root"></div><script type="module" src="/main.tsx"></script></html>')
  fs.writeFileSync(path.join(temp,'fixture.css'),':root{--bg:#181818;--text:#dfdfdf;--theme-ink:#fff;--composer-surface:#363636;--line:#ffffff16;--muted:#ffffff80;--secondary:#ffffffb5;--sidebar-hover:#ffffff12;--accent:#339cff} :root[data-theme=light]{--bg:#fff;--text:#1a1c1f;--theme-ink:#1a1c1f;--composer-surface:#fff;--line:#1a1c1f14;--muted:#1a1c1f80;--secondary:#1a1c1fb2;--sidebar-hover:#1a1c1f0f}')
  fs.writeFileSync(path.join(temp,'main.tsx'),`import React,{useState}from'react';import{createRoot}from'react-dom/client';import{UserQuestionCard}from${JSON.stringify(path.join(web,'src/components/RunInteraction.tsx'))};import${JSON.stringify(path.join(web,'src/styles.css'))};import${JSON.stringify(path.join(web,'src/workspace-theme.css'))};import'./fixture.css';function Fixture(){const[request,setRequest]=useState({id:'initial',callId:'fixture',questions:[{id:'data',header:'数据类型',question:'你想爬哪一类最新数据？',options:[{label:'机构舆情/新闻 (Recommended)',description:'抓某家或某类机构（银行/基金/券商等）的最新全网舆情、正负面报道。'},{label:'A股公告与研报',description:'拉某只股票或某公司的最新公告、券商研报、巨潮资讯披露。'},{label:'实时行情与指标',description:'取指数/个股/基金的最新行情、K线及 MACD 等技术指标。'}]}]}),[busy,setBusy]=useState(false);window.__setRequest=setRequest;window.__setBusy=setBusy;window.__request=request;return <div className="composer-wrap" style={{width:'min(800px,calc(100% - 32px))',margin:'40px auto'}}><UserQuestionCard request={request} busy={busy} onSubmit={answers=>{window.__submissions.push(answers)}}/></div>};window.__submissions=[];createRoot(document.getElementById('root')).render(<Fixture/>);`)
  server=await createServer({configFile:false,root:temp,cacheDir:path.join(temp,'vite-cache'),plugins:[react()],resolve:{alias:{react:path.join(web,'node_modules/react'),'react-dom':path.join(web,'node_modules/react-dom')}},server:{host:'127.0.0.1',port:0,fs:{allow:[temp,web]}}});await server.listen()
  page=await browser.newPage({viewport:{width:1100,height:800}});page.setDefaultTimeout(10000);page.on('pageerror',error=>errors.push(String(error)))
  await page.goto(server.resolvedUrls.local[0],{waitUntil:'networkidle'})
  const card=page.locator('.user-question-card'),submit=()=>card.getByRole('button',{name:'提交回答',exact:true}),custom=()=>card.getByRole('textbox'),radio=name=>card.getByRole('radio',{name,exact:true})
  const shot=async name=>{if(process.env.SCREENSHOT_DIR){fs.mkdirSync(process.env.SCREENSHOT_DIR,{recursive:true});await card.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'question-'+name+'.png')})}}
  assert.equal(await submit().isEnabled(),false);assert.equal(await card.getByRole('radiogroup').count(),1);assert.equal(await card.getByText('推荐',{exact:true}).count(),1)
  assert.equal(await submit().evaluate(n=>getComputedStyle(n).backgroundColor),'rgb(223, 223, 223)')
  await shot('dark')
  await card.locator('.user-question-body').focus();await page.keyboard.press('2');assert.equal(await radio('A股公告与研报').getAttribute('aria-checked'),'true');assert.equal(await custom().inputValue(),'');assert.deepEqual(await page.evaluate(()=>window.__submissions),[])
  await page.keyboard.press('ArrowDown');assert.equal(await radio('实时行情与指标').getAttribute('aria-checked'),'true');await shot('selected')
  await custom().fill('  自定义方案  ');assert.equal(await card.locator('[aria-checked=true]').count(),0)
  await custom().press('Enter');assert.deepEqual(await page.evaluate(()=>window.__submissions),[{data:'  自定义方案  '}] )
  await page.evaluate(()=>window.__setBusy(true));await page.waitForFunction(()=>document.querySelector('.user-question-card').getAttribute('aria-busy')==='true');assert.equal(await custom().isEnabled(),false);assert.equal(await card.getByRole('button',{name:'提交中…'}).isEnabled(),false);assert.equal(await radio('A股公告与研报').isEnabled(),false)
  await page.evaluate(()=>{window.__setBusy(false);window.__setRequest({...window.__request,id:'second',questions:[window.__request.questions[0],{id:'extra',header:'补充',question:'有什么补充要求？',options:[]}]})})
  await card.getByText('1 / 2',{exact:true}).waitFor();assert.equal(await custom().inputValue(),'');assert.equal(await card.getByRole('button',{name:'继续',exact:true}).isEnabled(),false)
  await radio('A股公告与研报').click();await card.getByRole('button',{name:'继续',exact:true}).click();await card.getByText('2 / 2',{exact:true}).waitFor();assert.equal(await submit().isEnabled(),false);await custom().fill('第二题答案')
  await card.getByRole('button',{name:'上一题',exact:true}).click();assert.equal(await radio('A股公告与研报').getAttribute('aria-checked'),'true');await card.getByRole('button',{name:'继续',exact:true}).click();assert.equal(await custom().inputValue(),'第二题答案');await submit().click();assert.deepEqual((await page.evaluate(()=>window.__submissions)).at(-1),{data:'A股公告与研报',extra:'第二题答案'})
  await page.evaluate(()=>{document.documentElement.dataset.theme='light';document.documentElement.style.setProperty('--bg','#fff');document.documentElement.style.setProperty('--text','#1a1c1f')});await shot('light')
  await page.evaluate(()=>window.__setRequest({...window.__request,id:'long',questions:[{id:'long',header:'较长的选项',question:'请选择需要采集的数据来源与范围',options:Array.from({length:12},(_,i)=>({label:'数据来源 '+i,description:'长描述与不可断行内容 https://example.test/'+('abcdef'.repeat(30))}))}]}))
  await card.getByText('较长的选项',{exact:true}).waitFor()
  for(const width of [1100,430,320]){
   await page.setViewportSize({width,height:700});const metrics=await card.evaluate(n=>{const r=n.getBoundingClientRect(),f=n.querySelector('footer').getBoundingClientRect(),b=n.querySelector('.user-question-body');return{pageOverflow:document.documentElement.scrollWidth>innerWidth,cardOverflow:n.scrollWidth>n.clientWidth,footerWithin:f.bottom<=r.bottom&&f.left>=r.left&&f.right<=r.right,scrollable:b.scrollHeight>b.clientHeight,height:r.height}})
   assert.deepEqual({...metrics,height:0},{pageOverflow:false,cardOverflow:false,footerWithin:true,scrollable:true,height:0},JSON.stringify({width,metrics}));assert.ok(metrics.height<=386);await shot('long-'+width)
  }
  // A custom answer equal to an option's label must remain a custom answer.
  await custom().fill('数据来源 1');assert.equal(await card.locator('[aria-checked=true]').count(),0)
  assert.deepEqual(errors,[])
  console.log('PASS: question card selection/keyboard/custom input, explicit submit, busy/reset, multi-question answers, theme and 320/430px long-content footer containment')
 }finally{await page?.close();await server?.close();fs.rmSync(temp,{recursive:true,force:true})}
}
if(require.main===module){const {chromium}=require('playwright');(async()=>{const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})});try{await module.exports(browser)}finally{await browser.close()}})().catch(e=>{console.error(e);process.exitCode=1})}
