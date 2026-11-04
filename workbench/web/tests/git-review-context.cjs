const {toggleTerminal}=require('./ui-navigation.cjs')
const {openContent,waitProject}=require('./ui-navigation.cjs')
// Real product Git/PTY endpoints; GitHub HTTP reads are independently covered in Rust.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{execFileSync}=require('node:child_process')
;(async()=>{
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'git-review-context-')),git=(...args)=>execFileSync('git',args,{cwd:root,encoding:'utf8'})
 git('init');git('config','user.name','Fixture');git('config','user.email','fixture@example.invalid')
 const before=Array.from({length:30},(_,i)=>`line ${i}\n`).join('');fs.writeFileSync(path.join(root,'code.txt'),before);git('add','.');git('commit','-m','base');git('branch','baseline')
 const committed=before.replace('line 1\n','committed first\n');fs.writeFileSync(path.join(root,'code.txt'),committed);git('commit','-am','changed');const commit=git('rev-parse','HEAD').trim()
 const work=committed.replace('line 3\n','working first\n').replace('line 25\n','working last\n');fs.writeFileSync(path.join(root,'code.txt'),work)
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
 const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(15000)
 await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await page.getByLabel('文件夹绝对路径').fill(root);await page.getByRole('dialog').getByRole('button',{name:'打开项目',exact:true}).click();await waitProject(page,path.basename(root))
 // Create a chat first so terminal and review source belong to the Agent's exact chat scope.
 await page.getByLabel('描述你想完成的任务').fill('Create context test chat');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByText('固定模型：任务已处理。',{exact:true}).waitFor();
 await openContent(page,'Git / 评审');await page.locator('.git-file').filter({hasText:'code.txt'}).click();await page.getByRole('button',{name:'暂存此块',exact:true}).first().waitFor();assert.equal(await page.getByRole('button',{name:'暂存此块',exact:true}).count(),2)
 await Promise.all([page.waitForResponse(r=>r.url().includes('/git/hunk')&&r.request().method()==='POST'&&r.ok()),page.getByRole('button',{name:'暂存此块',exact:true}).first().click()]);assert.match(git('show',':code.txt'),/working first/);assert.doesNotMatch(git('show',':code.txt'),/working last/);assert.equal(fs.readFileSync(path.join(root,'code.txt'),'utf8'),work)
 await page.locator('.git-files').getByRole('heading',{name:'已暂存',exact:true}).locator('..').getByRole('button').filter({hasText:'code.txt'}).click();await Promise.all([page.waitForResponse(r=>r.url().includes('/git/hunk')&&r.request().method()==='POST'&&r.ok()),page.getByRole('button',{name:'取消暂存此块',exact:true}).click()]);assert.equal(git('diff','--cached'),'')
 await page.getByLabel('比较基准分支').fill('baseline');await page.getByLabel('比较目标分支').fill('HEAD');await page.getByRole('button',{name:'查看差异',exact:true}).click();await page.locator('.git-files').getByRole('heading',{name:'baseline → HEAD',exact:true}).waitFor();await page.locator('.git-file').filter({hasText:'code.txt'}).click();await page.locator('.diff-line--add').getByText('+committed first',{exact:true}).waitFor();assert.equal(await page.getByRole('button',{name:'暂存文件',exact:true}).count(),0)
 await page.getByRole('button',{name:'评审新行 2',exact:true}).click();await page.getByLabel('行级评审意见').fill('比较来源意见');await page.getByRole('button',{name:'保存评审意见',exact:true}).click();await page.locator('.review-comments').getByText('比较来源意见',{exact:true}).waitFor()
 await page.waitForFunction(sha=>document.querySelector('.git-files')?.textContent.includes(sha),git('rev-parse','baseline').trim().slice(0,12));
 if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'branch-review.png')})
 await page.getByRole('button',{name:'交给 Codex 审查',exact:true}).click();await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('read_git_review'))
 await openContent(page,'Git / 评审');await page.getByLabel('新增评审类型').selectOption('commit');await page.getByLabel('评审提交').fill(commit);await page.getByRole('button',{name:'查看差异',exact:true}).click();await page.locator('.git-files').getByRole('heading',{name:`提交 ${commit}`,exact:true}).waitFor();await page.locator('.git-file').filter({hasText:'code.txt'}).click();await page.locator('.diff-line--add').getByText('+committed first',{exact:true}).waitFor();assert.equal(await page.locator('.review-comments').count(),0)
 await page.getByLabel('新增评审类型').selectOption('pr');await page.getByLabel('PR 地址').fill('https://evil.test/example/repo/pull/1');await page.getByRole('button',{name:'关联 PR',exact:true}).click();await page.getByRole('alert').getByText(/请输入 https/).waitFor()
 await toggleTerminal(page);await page.getByRole('button',{name:'新建终端',exact:true}).click();await page.waitForFunction(()=>document.querySelector('[role=tab][aria-selected=true]')?.textContent==='Shell 2'||Array.from(document.querySelectorAll('[role=tab][aria-selected=true]')).some(node=>node.textContent==='Shell 2'));await page.locator('.xterm-helper-textarea').focus();await page.keyboard.type("printf '%s%s\\n' 'AGENT_' 'PTY_REAL'");await page.keyboard.press('Enter');await page.waitForFunction(()=>document.querySelector('.xterm-screen')?.textContent.includes('AGENT_PTY_REAL'))
 await page.getByRole('tab',{name:'Shell 2',exact:true}).click({button:'right'});await page.getByRole('menuitem',{name:'引用终端输出',exact:true}).click();await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('read_user_terminal'))
 await page.getByRole('button',{name:'结束终端 Shell 2',exact:true}).click();
 await openContent(page,'Git / 评审');await page.reload({waitUntil:'domcontentloaded'});await openContent(page,'Git / 评审');await page.waitForFunction(()=>document.querySelector('select[aria-label="评审来源"]')?.options.length>=3)
 await page.getByLabel('评审来源',{exact:true}).selectOption({label:'baseline → HEAD'});await page.locator('.git-file').filter({hasText:'code.txt'}).click();await page.locator('.review-comments').getByText('比较来源意见',{exact:true}).waitFor()
 await page.setViewportSize({width:1000,height:650});await page.waitForFunction(()=>{const panel=document.querySelector('.git-workspace');return panel&&panel.getBoundingClientRect().bottom<=innerHeight});assert.deepEqual(errors,[])
 console.log('PASS: actual hunk stage/unstage, branch/commit source identities, scoped comments/reload, PR URL boundary, real terminal Agent reference')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
