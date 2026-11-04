const {workspaceAction}=require('./ui-navigation.cjs')
// Synthetic index transport; frozen attachments and UI use the actual Rust host.
const {chromium}=require('playwright'),assert=require('node:assert/strict')
;(async()=>{
 const base=process.env.TEST_BASE_URL;if(!base)throw Error('Use tests/run.cjs image-search')
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(15000)
  const settings=await page.request.get(base+'/api/model-settings'),original=await settings.json();await page.request.put(base+'/api/model-settings',{data:{...original,supports_images:true}})
  await page.goto(base,{waitUntil:'networkidle'});await page.getByLabel('描述你想完成的任务').fill('Create image search fixture chat');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByText('固定模型：任务已处理。',{exact:true}).last().waitFor()
  const scope=await page.evaluate(()=>({project:localStorage.getItem('agent-project'),thread:localStorage.getItem('agent-thread')}));assert.ok(scope.thread)
  const png=await page.evaluate(()=>{const c=document.createElement('canvas');c.width=160;c.height=90;const ctx=c.getContext('2d');ctx.fillStyle='blue';ctx.fillRect(0,0,160,90);return c.toDataURL('image/png').split(',')[1]})
  const prefix=`${base}/api/runtime/projects/${encodeURIComponent(scope.project)}/dev/attachments`,response=await page.request.post(prefix,{data:{thread_id:scope.thread,files:[{name:'commons-fixture.png',data:png}]}});assert.equal(response.status(),200);const attachment=(await response.json()).attachments[0],frozen=await page.request.get(prefix+'/'+attachment.id+'?thread_id='+encodeURIComponent(scope.thread));assert.equal(frozen.status(),200);const preview=await frozen.json()
  const source={source_id:'fixture-source',title:'Fixture image',source_url:'https://commons.wikimedia.org/wiki/File:Fixture.png',url:'https://upload.wikimedia.org/fixture.png',artist:'Fixture author',license:'CC BY 4.0'};let searched=0,previews=0
  await page.route('**/api/browser/*/images',async route=>{const body=route.request().postDataJSON();assert.equal(body.workspace_id,scope.project);assert.ok(!JSON.stringify(body).includes('api_key'));if(body.action==='search'){searched++;assert.equal(body.query,'local synthetic image');await route.fulfill({json:{provider:'Synthetic transport fixture',results:[source]}})}else{previews++;assert.equal(body.source_id,source.source_id);await route.fulfill({json:{...preview,source,notice:'Synthetic index; actual immutable attachment'}})}})
  await workspaceAction(page,'浏览器');const panel=page.getByRole('complementary',{name:'工作台浏览器'});await panel.getByText('公开图片检索',{exact:true}).click();assert.equal(searched,0);assert.equal(previews,0)
  await panel.getByLabel('图片关键词').fill('local synthetic image');await panel.getByRole('button',{name:'搜索公开图片',exact:true}).click();await panel.getByText('Fixture image',{exact:true}).waitFor();assert.equal(searched,1);assert.equal(previews,0)
  await panel.getByRole('button',{name:'读取并冻结缩略图',exact:true}).click();const region=panel.getByRole('region',{name:'检索图片预览'});await region.getByRole('img').waitFor();await region.getByRole('button',{name:'将这张图片加入提问',exact:true}).click();await page.locator('.composer .attachment-chip').filter({hasText:'commons-fixture.png'}).waitFor();assert.match(await page.getByLabel('描述你想完成的任务').inputValue(),/Fixture author/);assert.equal(previews,1)
  await page.request.put(base+'/api/model-settings',{data:original});assert.deepEqual(errors,[]);console.log('PASS: explicit search/preview, attributed source, actual scoped immutable attachment and Composer; synthetic Commons transport, no public-index availability claim')
 }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
