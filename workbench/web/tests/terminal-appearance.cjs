// Real disposable PTY. Assert glyph/grid agreement, title events and live refit.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path')
const {toggleTerminal,waitProject,openContent}=require('./ui-navigation.cjs')
;(async()=>{
 const base=process.env.TEST_BASE_URL;if(!base)throw Error('Use tests/run.cjs terminal-appearance')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'terminal-appearance-'))
 fs.writeFileSync(path.join(root,'draft.txt'),'terminal fixture\n')
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}});page.setDefaultTimeout(15000)
  await page.goto(base,{waitUntil:'networkidle'});await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await page.getByLabel('文件夹绝对路径').fill(root);await page.getByRole('dialog').getByRole('button',{name:'打开项目',exact:true}).click();await waitProject(page,path.basename(root));await toggleTerminal(page)
  const pane=page.getByRole('region',{name:'交互终端',exact:true}),input=pane.locator('.xterm-helper-textarea')
  const id=await pane.locator('.terminal-content').getAttribute('data-terminal-id'),tab=page.locator(`[id="shell-tab-terminal:${id}"]`)
  const command=async text=>{await input.focus();await page.keyboard.type(text);await page.keyboard.press('Enter')}
  await command("printf '\\033[2J\\033[H\\033]2;fixture@local: ~/workspace\\007\\033[37;100m fixture@local \\033[97;44m ~/workspace \\033[30;43m main \\033[0m\\nEnglish 0123456789 | 中文终端 | ┌─┬─┐\\n\\033[32m✓ ready\\033[0m\\n'")
  await tab.getByText('fixture@local: ~/workspace',{exact:true}).waitFor()
  await page.waitForFunction(()=>document.querySelector('.xterm-rows')?.textContent.includes('中文终端'))
  async function metrics(){return page.evaluate(()=>{const rows=document.querySelector('.xterm-rows'),style=getComputedStyle(rows),ctx=document.createElement('canvas').getContext('2d');ctx.font=`${style.fontSize} ${style.fontFamily}`;const line=[...rows.children].find(row=>row.textContent.includes('English 0123456789')),range=document.createRange();range.selectNodeContents(line);return{font:style.fontFamily,size:parseFloat(style.fontSize),w:ctx.measureText('W').width,i:ctx.measureText('i').width,line:range.getBoundingClientRect().width,letterSpacing:parseFloat(style.letterSpacing)||0,viewport:document.querySelector('.xterm-screen').getBoundingClientRect().width,background:getComputedStyle(document.querySelector('.terminal-content')).backgroundColor}})}
  const check=async()=>{const m=await metrics();assert.ok(Math.abs(m.w-m.i)<.05,`default terminal must use equal-width glyphs: ${JSON.stringify(m)}`);assert.equal(m.size,14);assert.ok(Math.abs(m.letterSpacing)<.6,`terminal must not pad proportional glyphs: ${JSON.stringify(m)}`);assert.ok(m.viewport>100);return m}
  const desktop=await check(),tabBox=await tab.locator('..').boundingBox(),plusBox=await pane.getByRole('button',{name:'新建终端',exact:true}).boundingBox();assert.ok(plusBox.x-tabBox.x-tabBox.width>=0&&plusBox.x-tabBox.x-tabBox.width<=14,'new terminal belongs next to the tabs')
  await openContent(page,'文件');await page.locator('.explorer-entry').filter({hasText:'draft.txt'}).click();const editor=page.getByRole('textbox',{name:'编辑文件 draft.txt'});await editor.waitFor();await editor.evaluate(node=>{window.__terminalEditor=node})
  const originalHeight=(await pane.boundingBox()).height;await pane.getByRole('button',{name:'最大化终端面板',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.shell-pane--bottom').getBoundingClientRect().height>400);assert.equal(await pane.locator('.terminal-content').getAttribute('data-terminal-id'),id);assert.equal(await page.getByLabel('描述你想完成的任务').isVisible(),false);assert.equal(await editor.isVisible(),false);await pane.getByRole('button',{name:'恢复终端面板',exact:true}).click();assert.equal((await pane.boundingBox()).height,originalHeight);await tab.getByText('fixture@local: ~/workspace',{exact:true}).waitFor();await editor.waitFor();assert.equal(await editor.evaluate(node=>node===window.__terminalEditor),true,'maximizing must preserve the parked editor object');await page.getByRole('button',{name:'隐藏内容面板',exact:true}).click()
  await pane.getByRole('button',{name:'隐藏终端',exact:true}).click();await toggleTerminal(page);await tab.getByText('fixture@local: ~/workspace',{exact:true}).waitFor();assert.equal(await pane.locator('.terminal-content').getAttribute('data-terminal-id'),id)
  const resize=page.waitForResponse(response=>response.url().includes(`/terminals/${id}/resize`)&&response.request().method()==='POST')
  await page.evaluate(()=>{document.documentElement.style.setProperty('--code-font','Monaco');document.documentElement.dataset.theme='light'})
  await resize;await page.waitForFunction(()=>getComputedStyle(document.querySelector('.xterm-rows')).fontFamily.startsWith('Monaco'));const light=await check();assert.equal(light.background,'rgb(255, 255, 255)')
  await page.evaluate(()=>{document.documentElement.style.setProperty('--code-font','ui-monospace');document.documentElement.dataset.theme='dark'})
  await page.setViewportSize({width:430,height:900});await page.waitForFunction(()=>document.querySelector('.xterm-screen').getBoundingClientRect().width<430);const mobile=await check();assert.ok(mobile.viewport<desktop.viewport,'narrow layout refits the same PTY');const box=await pane.boundingBox();assert.ok(box.x>=0&&box.x+box.width<=431)
  if(process.env.TERMINAL_SCREENSHOT_DIR){fs.mkdirSync(process.env.TERMINAL_SCREENSHOT_DIR,{recursive:true});await pane.screenshot({path:path.join(process.env.TERMINAL_SCREENSHOT_DIR,'terminal-mobile.png')});await page.setViewportSize({width:1440,height:1000});await page.waitForFunction(()=>document.querySelector('.xterm-screen').getBoundingClientRect().width>430);await check();await pane.screenshot({path:path.join(process.env.TERMINAL_SCREENSHOT_DIR,'terminal-desktop.png')});fs.writeFileSync(path.join(process.env.TERMINAL_SCREENSHOT_DIR,'metrics.json'),JSON.stringify({desktop,light,mobile},null,2)+'\n')}
  await pane.getByRole('button',{name:'结束终端 fixture@local: ~/workspace',exact:true}).click()
  console.log('PASS: real PTY ANSI/CJK, equal-width glyphs without padded tracking, OSC title retention, adjacent plus, live font/theme resize and narrow layout')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(error=>{console.error(error);process.exitCode=1})
