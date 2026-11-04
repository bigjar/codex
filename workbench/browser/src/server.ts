import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import { timingSafeEqual, randomUUID } from 'node:crypto'
import { chromium, type Browser, type BrowserContext, type Page, type ElementHandle } from 'playwright'
import { PageView, viewport } from './view.js'
import {BrowserStorage,type SavedDownload} from './storage.js'
import {ExternalBrowser} from './external.js'
import {ExtensionBrowser} from './extension.js'

// This process only executes typed browser commands. Reasoning stays in Codex.
const token = process.env.WORKBENCH_BROWSER_TOKEN
if (!token || token.length < 32) throw new Error('WORKBENCH_BROWSER_TOKEN must contain at least 32 characters')
const timeout = Number(process.env.WORKBENCH_BROWSER_TIMEOUT_MS ?? 15000)
if (!Number.isInteger(timeout) || timeout < 100 || timeout > 60000) throw new Error('Invalid browser timeout')
const sessions = new Map<string, Session>()
const stoppedRuns = new Set<string>()
const storage=new BrowserStorage()
const external=new ExternalBrowser()
const extension=new ExtensionBrowser()
let browser: Promise<Browser> | undefined
let shuttingDown = false

interface Session {
  id:string
  manual?:boolean
  downloads:SavedDownload[]
  pendingDownloads:Set<Promise<void>>
  context?: BrowserContext
  page?: Page
  tabs: Map<string,Page>
  creatingTab?: boolean
  tail: Promise<unknown>
  run?: string
  activeRun?: string
  generation: number
  revision: string
  elements: Map<string, ElementHandle<Node>>
  results: Map<string, Promise<unknown>>
  lastUsed: number
  acceptingPopup?: boolean
  popup?: Page
  view?: PageView
  external?:{browser:Browser;endpoint:string;target:string}
}
interface Command { session: string; run: string; call: string; tool: string; args: Record<string, unknown> }
class CommandError extends Error {
  constructor(message: string, readonly unknownOutcome = false) { super(message) }
}
const readTools=new Set(['browser_snapshot','browser_screenshot','browser_tabs'])
const mutating = (tool: string) => !readTools.has(tool)
function id(value: unknown): string {
  if (typeof value !== 'string' || !/^[A-Za-z0-9_-]{1,160}$/.test(value)) throw new CommandError('Invalid identity')
  return value
}
function text(value: unknown, max = 10000): string {
  if (typeof value !== 'string' || value.length > max) throw new CommandError('Invalid string argument')
  return value
}
function webUrl(raw: unknown): string {
  const url = new URL(text(raw, 8192))
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) throw new CommandError('Only HTTP(S) URLs without credentials are supported')
  return url.href
}
async function getBrowser(): Promise<Browser> {
  const existing = browser
  if (existing) {
    const current = await existing
    if (current.isConnected()) return current
    if (browser === existing) browser = undefined
  }
  browser ??= chromium.launch({
    headless: process.env.WORKBENCH_BROWSER_HEADLESS !== '0',
    executablePath: process.env.WORKBENCH_BROWSER_EXECUTABLE_PATH || undefined,
  }).catch(error => { browser = undefined; throw error })
  return browser
}
async function closeSession(session: Session): Promise<void> {
  session.generation++
  const context = session.context
  const attached=session.external
  session.external=undefined
  session.context = undefined
  session.page = undefined
  session.tabs.clear()
  session.revision = ''
  session.elements.clear()
  session.acceptingPopup = false
  session.popup = undefined
  session.manual=false
  if(context&&!attached)await storage.save(session.id,context).catch(()=>{})
  let downloadTimer:ReturnType<typeof setTimeout>|undefined
  await Promise.race([Promise.all([...session.pendingDownloads]),new Promise(resolve=>{downloadTimer=setTimeout(resolve,3000)})]).finally(()=>clearTimeout(downloadTimer))
  await session.view?.dispose()
  session.view = undefined
  if(attached)await attached.browser.close().catch(()=>{})
  else await context?.close().catch(() => {})
  await Promise.all([...session.pendingDownloads])
}
async function pageFor(session: Session, generation: number, run: string): Promise<Page> {
  if (session.page && !session.page.isClosed()) return session.page
  if(session.external)throw new CommandError('Selected external tab closed; reconnect explicitly')
  const remaining=[...session.tabs.values()].find(p=>!p.isClosed())
  if(remaining){await selectPage(session,remaining);return remaining}
  await session.context?.close().catch(() => {})
  const context = await (await getBrowser()).newContext({ acceptDownloads: Boolean(storage.root), serviceWorkers: 'block', viewport,storageState:storage.state(session.id) })
  // Recheck after browser startup: cancellation must not leave a late-created page.
  if (generation !== session.generation || stoppedRuns.has(run)) {
    await context.close()
    throw new CommandError('Run cancelled')
  }
  session.context = context
  context.setDefaultTimeout(timeout)
  context.setDefaultNavigationTimeout(timeout)
  await context.route('**/*', route => {
    const protocol = new URL(route.request().url()).protocol
    return ['http:', 'https:'].includes(protocol) ? route.continue() : route.abort()
  })
  const page = await context.newPage()
  registerTab(session,page)
  session.page=page;session.view=new PageView(page)
  context.on('page', popup => {
    if(session.creatingTab){registerTab(session,popup);return}
    if(session.acceptingPopup && !session.popup && session.tabs.size<8){registerTab(session,popup);session.popup=popup}
    else void popup.close()
  })
  return page
}
function registerTab(session:Session,page:Page){
  if([...session.tabs.values()].includes(page))return
  session.tabs.set(randomUUID(),page)
  if(!session.external)page.on('dialog',dialog=>{void dialog.dismiss().catch(()=>{})})
  page.on('framenavigated',()=>{if(page===session.page)session.revision=''})
  page.on('close',()=>{for(const [key,tab] of session.tabs)if(tab===page)session.tabs.delete(key)})
  page.on('download',download=>{
    if(session.external)return
    const reserved=session.downloads.reduce((sum,item)=>sum+(item.status==='receiving'?10_000_000:item.status==='ready'?item.size??0:0),0)
    if(session.downloads.length>=100||reserved+10_000_000>64_000_000){void download.cancel();return}
    const item:SavedDownload={id:randomUUID(),name:download.suggestedFilename().replace(/[\\/\x00-\x1f]/g,'_').slice(0,255)||'download',url:download.url().slice(0,8192),status:'receiving',created_at:new Date().toISOString()}
    session.downloads.push(item);storage.saveDownloads(session.id,session.downloads)
    const operation=storage.receive(session.id,download,item).finally(()=>{session.pendingDownloads.delete(operation);storage.saveDownloads(session.id,session.downloads)})
    session.pendingDownloads.add(operation)
  })
}
function activeTab(session:Session){return [...session.tabs].find(([,page])=>page===session.page)?.[0]}
async function selectPage(session:Session,page:Page){
  await Promise.all([...session.elements.values()].map(e=>e.dispose().catch(()=>{})))
  session.elements.clear();session.revision=''
  await session.view?.dispose();session.page=page;session.view=new PageView(page)
}
async function tabList(session:Session){
  return Promise.all([...session.tabs].filter(([,p])=>!p.isClosed()).map(async([tab_id,p])=>({tab_id,url:p.url().slice(0,8192),title:(await p.title().catch(()=>'' )).slice(0,300),active:p===session.page})))
}
async function closeTab(session:Session,tabId:string){
  const page=session.tabs.get(tabId)
  if(!page)throw new CommandError('Tab does not belong to this chat')
  if(session.external){await closeSession(session);return}
  await page.close();session.tabs.delete(tabId)
  if(page===session.page){const next=[...session.tabs.values()].find(p=>!p.isClosed());if(next)await selectPage(session,next);else{await session.view?.dispose();session.view=undefined;session.page=undefined;session.revision='';session.elements.clear()}}
}
function files(value:unknown){
  if(!Array.isArray(value)||value.length<1||value.length>5)throw new CommandError('Select 1–5 project files')
  let total=0
  return value.map(v=>{
    const name=text(v.name,255),mimeType=text(v.mime_type,100),encoded=text(v.data,14000000)
    if(!name || /[\/\\\0]/.test(name) || !/^[A-Za-z0-9+/]*={0,2}$/.test(encoded))throw new CommandError('Invalid upload file')
    const buffer=Buffer.from(encoded,'base64');total+=buffer.length
    if(buffer.length>10000000||total>20000000)throw new CommandError('Upload limit is 10 MB/file, 20 MB total')
    return {name,mimeType,buffer}
  })
}
function fileInputs(page:Page){return page.frames().slice(0,16).flatMap(frame=>[frame.locator('input[type=file]')])}
async function uploadInputs(page:Page){
 const inputs:unknown[]=[]
 for(const [frame_index,locator]of fileInputs(page).entries()){
  const values=await locator.evaluateAll(nodes=>nodes.slice(0,20).map(n=>{const e=n as HTMLInputElement;return {label:(e.getAttribute('aria-label')||e.labels?.[0]?.textContent?.trim()||e.name||'文件').slice(0,100),accept:e.accept,multiple:e.multiple,disabled:e.disabled}})).catch(()=>[])
  for(const value of values){if(inputs.length>=20)return inputs;inputs.push({...value,index:inputs.length,frame_index})}
 }
 return inputs
}
async function uploadInput(page:Page,index:number){
 for(const locator of fileInputs(page)){const count=await locator.count();if(index<count)return locator.nth(index);index-=count}
 throw new CommandError('File input is no longer available')
}
async function snapshot(session: Session, page: Page, filter = '') {
  await Promise.all([...session.elements.values()].map(element => element.dispose().catch(() => {})))
  session.elements.clear()
  session.revision = randomUUID()
  const frames=page.frames().slice(0,16)
  const trees:string[]=[]
  const elements: unknown[] = []
  let handleCount=0
  for(const [frameIndex,frame]of frames.entries()){
   if(frame.isDetached())continue
   if(frame!==page.mainFrame()){
    const owner=await frame.frameElement().catch(()=>undefined)
    const visible=owner?await owner.isVisible().catch(()=>false):false
    await owner?.dispose()
    if(!visible)continue
   }
   const frameId=`f${frameIndex}`
   const tree=await frame.locator('body').ariaSnapshot({timeout:Math.min(timeout,2000)}).catch(()=>'(frame unavailable)')
   trees.push(`${frameId} ${frame.url().slice(0,1000)}\n${tree}`)
   const handles=await frame.locator('a[href],button,input:not([type=hidden]),textarea,select,[role=button],[role=textbox],[role=checkbox],[contenteditable=true]').elementHandles().catch(()=>[])
   handleCount+=handles.length
   for (const element of handles) {
    if (elements.length >= 150 || (!(await element.isVisible()) && await element.getAttribute('type')!=='file')) { await element.dispose(); continue }
    const target = `e${elements.length + 1}`
    const info = await element.evaluate(node => {
      const element = node as Element
      const input = node as HTMLInputElement
      const labelled = element.getAttribute('aria-labelledby')?.split(/\s+/).map(key => document.getElementById(key)?.textContent ?? '').join(' ')
      const label = element.getAttribute('aria-label') || labelled || input.labels?.[0]?.textContent || node.textContent || input.placeholder || ''
      return { tag: element.tagName.toLowerCase(), role: element.getAttribute('role'), type: input.type, label: label.trim().slice(0,300), disabled: input.disabled === true }
    })
    if (filter && !`${info.label} ${info.tag} ${info.role ?? ''} ${info.type ?? ''}`.toLowerCase().includes(filter.toLowerCase())) {
      await element.dispose(); continue
    }
    session.elements.set(target, element)
    elements.push({ target,frame_id:frameId,frame_url:frame.url().slice(0,1000), ...info })
   }
  }
  const tree=trees.join('\n\n')
  return { tab_id:activeTab(session),tabs:await tabList(session),url: page.url(), title: await page.title(), revision: session.revision, tree: tree.slice(0,24000), truncated: tree.length > 24000 || handleCount > 150 || page.frames().length>16, elements,downloads:session.downloads,profile_persistent:Boolean(storage.root)&&!session.external,external:session.external?{endpoint:session.external.endpoint,selected_tab_only:true}:undefined }
}
async function perform(command: Command, session: Session): Promise<unknown> {
  if (stoppedRuns.has(command.run) || shuttingDown) throw new CommandError('Run cancelled')
  if(session.manual)throw new CommandError('Browser is under human control; wait until the user releases it')
  if(session.external&&command.tool==='browser_tab_open')throw new CommandError('External browser access is limited to the selected tab')
  session.lastUsed = Date.now()
  session.run = command.run
  if (command.tool === 'browser_close') { await closeSession(session); return { closed: true } }
  // Validate before launching or taking actions.
  let url: string | undefined
  let element: ElementHandle<Node> | undefined
  if (command.tool === 'browser_navigate' || command.tool === 'browser_tab_open') url = webUrl(command.args.url)
  else if (command.tool === 'browser_click' || command.tool === 'browser_fill' || command.tool === 'browser_press_key' || command.tool==='browser_upload') {
    if (command.args.revision !== session.revision || !session.revision) throw new CommandError('Stale snapshot; read browser_snapshot before acting')
    element = session.elements.get(text(command.args.target, 20))
    if (!element) throw new CommandError('Target absent from the latest snapshot')
    if(command.tool==='browser_upload'){files(command.args.files);if(await element.getAttribute('type')!=='file')throw new CommandError('Target is not a file input')}
    if (command.tool === 'browser_fill') text(command.args.value)
    if (command.tool === 'browser_press_key' && !['Enter','Tab','Escape','Space','ArrowUp','ArrowDown','ArrowLeft','ArrowRight'].includes(String(command.args.key))) throw new CommandError('Unsupported key')
  } else if (command.tool === 'browser_scroll') {
    if (!['up','down'].includes(String(command.args.direction))) throw new CommandError('Invalid scroll direction')
  } else if(command.tool==='browser_tab_select'||command.tool==='browser_tab_close'){
    if(command.args.revision!==session.revision||!session.revision)throw new CommandError('Stale snapshot; read browser_snapshot before acting')
    if(!session.tabs.has(id(command.args.tab_id)))throw new CommandError('Tab does not belong to this chat')
  } else if (readTools.has(command.tool)) {
    if (command.args.filter !== undefined) text(command.args.filter,200)
  } else throw new CommandError('Unsupported browser command')
  if (!session.page && !['browser_navigate','browser_tab_open'].includes(command.tool)) throw new CommandError('Navigate before inspecting or acting')
  if(command.tool==='browser_tab_open'&&session.tabs.size>=8)throw new CommandError('Tab limit is 8; close a tab first')
  const generation = session.generation
  session.activeRun = command.run
  let actionStarted = false
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    const operation = async () => {
      const hadPage=Boolean(session.page&&!session.page.isClosed())
      let page = await pageFor(session, generation, command.run)
      if(command.tool==='browser_tabs')return {tabs:await tabList(session),tab_id:activeTab(session),revision:session.revision}
      if (generation !== session.generation || stoppedRuns.has(command.run)) throw new CommandError('Run cancelled')
      if (mutating(command.tool)) { session.revision = ''; session.view?.invalidate() }
      const followsPopup = !session.external&&(command.tool === 'browser_click' || command.tool === 'browser_press_key')
      session.acceptingPopup = followsPopup
      session.popup = undefined
      // Search forms and target=_blank links commonly open a new page. Follow
      // only a popup caused by the approved click/key action; keep one main page.
      const popup = followsPopup ? page.waitForEvent('popup', { timeout: 750 }).catch(() => undefined) : undefined
      if(command.tool==='browser_tab_open'&&hadPage){
        if(session.tabs.size>=8)throw new CommandError('Tab limit is 8; close a tab first')
        session.creatingTab=true;try{page=await session.context!.newPage();registerTab(session,page)}finally{session.creatingTab=false}
        await selectPage(session,page)
      }else if(command.tool==='browser_tab_select'){await selectPage(session,session.tabs.get(String(command.args.tab_id))!);page=session.page!}
      else if(command.tool==='browser_tab_close'){actionStarted=true;await closeTab(session,String(command.args.tab_id));if(!session.page)return {open:false,tabs:[]};page=session.page}
      if (url) { actionStarted = true; await page.goto(url, { waitUntil: 'domcontentloaded', timeout }) }
      else if (command.tool === 'browser_click') { actionStarted = true; await element!.click({ timeout }) }
      else if(command.tool==='browser_upload'){actionStarted=true;await element!.setInputFiles(files(command.args.files),{timeout})}
      else if (command.tool === 'browser_fill') { actionStarted = true; await element!.fill(String(command.args.value), { timeout }) }
      else if (command.tool === 'browser_press_key') { actionStarted = true; await element!.press(String(command.args.key), { timeout }) }
      else if (command.tool === 'browser_scroll') {
        actionStarted = true
        await page.mouse.wheel(0, command.args.direction === 'down' ? 600 : -600)
      }
      if (generation !== session.generation || stoppedRuns.has(command.run)) throw new CommandError('Run cancelled')
      const next = await popup
      let observed = page
      if (next) {
        await next.waitForLoadState('domcontentloaded', { timeout })
        webUrl(next.url())
        if (generation !== session.generation || stoppedRuns.has(command.run)) throw new CommandError('Run cancelled')
        registerTab(session,next);await selectPage(session,next)
        observed = next
      }
      session.acceptingPopup = false
      session.popup = undefined
      if(!session.external)await storage.save(session.id,session.context!)
      const result=await snapshot(session, observed, command.tool === 'browser_snapshot' ? String(command.args.filter ?? '') : '')
      if(command.tool==='browser_screenshot'){const image=await observed.screenshot({type:'jpeg',quality:70,timeout});if(image.length>500000)throw new CommandError('Screenshot exceeds 500 KB');return {...result,mime_type:'image/jpeg',...await session.view!.dimensions(),image:image.toString('base64')}}
      return result
    }
    return await Promise.race([operation(), new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new CommandError('Browser operation timed out', actionStarted)), timeout + 1000)
    })])
  } catch (error) {
    // Closing the context stops auto-waiting and prevents a timed-out command
    // from executing later. A sent navigation/UI action may already have effects.
    await closeSession(session)
    throw new CommandError(error instanceof Error ? error.message : String(error), actionStarted && mutating(command.tool))
  } finally { clearTimeout(timer); session.activeRun = undefined }
}
function enqueue(command: Command): Promise<unknown> {
  const session = sessionFor(command.session)
  const key = `${command.run}:${command.call}`
  return queued(session,key,() => perform(command,session))
}
function sessionFor(key: string): Session {
  let session = sessions.get(key)
  if (!session) {
    if (sessions.size >= 32) throw new CommandError('Browser session limit reached; close unused sessions')
    session = { id:key,downloads:storage.downloads(key),pendingDownloads:new Set(),tail: Promise.resolve(), generation: 0, revision: '', tabs:new Map(),elements: new Map(), results: new Map(), lastUsed: Date.now() }
    sessions.set(key, session)
  }
  return session
}
function queued(session: Session, key: string, operation: () => Promise<unknown>) {
  const previous = session.results.get(key)
  if (previous) return previous
  const current = session
  const result = current.tail.then(operation)
  current.tail = result.catch(() => {})
  current.results.set(key, result)
  // Bounded deduplication. Rust never automatically retries a sent command.
  if (current.results.size > 256) current.results.delete(current.results.keys().next().value!)
  return result
}
function number(value: unknown, min: number, max: number): number {
  if(typeof value !== 'number' || !Number.isFinite(value) || value < min || value > max)throw new CommandError('Invalid coordinates')
  return value
}
function enqueueInput(key: string, value: Record<string,unknown>) {
  const action=text(value.action,40)
  const call=id(value.input_id)
  if(!['navigate','reload','back','forward','click','scroll','text','key','close','tab_open','tab_select','tab_close','upload'].includes(action))throw new CommandError('Unsupported input')
  // Validate before creating a browser or invalidating any existing references.
  const url=['navigate','tab_open'].includes(action)?webUrl(value.url):undefined
  if(action==='click' || action==='scroll') {number(value.x,0,16383);number(value.y,0,16383)}
  if(action==='scroll') {number(value.dx ?? 0,-2000,2000);number(value.dy,-2000,2000)}
  if(action==='text')text(value.text)
  if(action==='key' && !/^(?:(?:ControlOrMeta|Shift|Alt)\+){0,2}(?:Enter|Tab|Escape|Space|Backspace|Delete|Home|End|ArrowUp|ArrowDown|ArrowLeft|ArrowRight|[a-zA-Z0-9])$/.test(text(value.key,60)))throw new CommandError('Unsupported key')
  if(action==='tab_select'||action==='tab_close')id(value.tab_id)
  if(action==='upload'){number(value.input_index,0,19);files(value.files)}
  const session=url?sessionFor(key):sessions.get(key)
  if(!session)throw new CommandError('No browser page is open')
  if(session.external&&action==='tab_open')throw new CommandError('External browser access is limited to the selected tab')
  return queued(session,`human:${call}`,async()=>{
    if(shuttingDown)throw new CommandError('Service is closing')
    if(!url && (!session.page || session.page.isClosed() || !session.view || value.view_id !== session.view.id))throw new CommandError('Stale browser view; wait for a new frame')
    if((action==='tab_select'||action==='tab_close')&&!session.tabs.has(String(value.tab_id)))throw new CommandError('Tab does not belong to this chat')
    if(action==='tab_open'&&session.tabs.size>=8)throw new CommandError('Tab limit is 8; close a tab first')
    const generation=session.generation
    let started=false
    let timer: ReturnType<typeof setTimeout> | undefined
    try {
      const operation=async()=>{
        const hadPage=Boolean(session.page&&!session.page.isClosed())
        let page=await pageFor(session,generation,`human-${call}`)
        if(generation!==session.generation)throw new CommandError('Browser session closed')
        if(!url){const size=await session.view!.dimensions();if(value.view_id!==session.view!.id)throw new CommandError('Stale browser viewport; wait for a new frame');if(action==='click'||action==='scroll'){number(value.x,0,size.width-1);number(value.y,0,size.height-1)}}
        session.lastUsed=Date.now()
        session.revision=''
        session.view?.invalidate()
        if(action==='close') {started=true;await closeSession(session);return {open:false}}
        const follows=!session.external&&(action==='click' || action==='key')
        session.acceptingPopup=follows;session.popup=undefined
        const popup=follows?page.waitForEvent('popup',{timeout:750}).catch(()=>undefined):undefined
        started=true
        if(action==='tab_open'&&hadPage){if(session.tabs.size>=8)throw new CommandError('Tab limit is 8');session.creatingTab=true;try{page=await session.context!.newPage();registerTab(session,page)}finally{session.creatingTab=false}await selectPage(session,page)}
        else if(action==='tab_select'){const next=session.tabs.get(String(value.tab_id));if(!next)throw new CommandError('Tab does not belong to this chat');await selectPage(session,next);page=next}
        else if(action==='tab_close'){await closeTab(session,String(value.tab_id));if(!session.page)return {open:false};page=session.page}
        if(url)await page.goto(url,{waitUntil:'domcontentloaded',timeout})
        else if(action==='reload')await page.reload({waitUntil:'domcontentloaded',timeout})
        else if(action==='back')await page.goBack({waitUntil:'domcontentloaded',timeout})
        else if(action==='forward')await page.goForward({waitUntil:'domcontentloaded',timeout})
        else if(action==='click')await page.mouse.click(Number(value.x),Number(value.y))
        else if(action==='scroll') {await page.mouse.move(Number(value.x),Number(value.y));await page.mouse.wheel(Number(value.dx ?? 0),Number(value.dy))}
        else if(action==='upload')await(await uploadInput(page,Number(value.input_index))).setInputFiles(files(value.files),{timeout})
        else if(action==='text')await page.keyboard.insertText(String(value.text))
        else if(action==='key')await page.keyboard.press(String(value.key))
        const next=await popup
        if(generation!==session.generation)throw new CommandError('Browser session closed')
        if(next) {
          await next.waitForLoadState('domcontentloaded',{timeout});webUrl(next.url())
          if(generation!==session.generation)throw new CommandError('Browser session closed')
          registerTab(session,next);await selectPage(session,next)
        }
        if(!session.external)await storage.save(session.id,session.context!)
        return {open:true,url:session.page!.url(),view_id:session.view!.id}
      }
      return await Promise.race([operation(),new Promise<never>((_,reject)=>{timer=setTimeout(()=>reject(new CommandError('Browser input timed out',started)),timeout+1000)})])
    } catch(error) {
      if(started)await closeSession(session)
      throw new CommandError(error instanceof Error?error.message:String(error),started)
    } finally {clearTimeout(timer);session.acceptingPopup=false;session.popup=undefined}
  })
}
function respond(response: ServerResponse, status: number, value: unknown) {
  response.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' })
  response.end(JSON.stringify(value))
}
async function body(request: IncomingMessage): Promise<Record<string, unknown>> {
  let data = ''
  for await (const chunk of request) {
    data += chunk
    if (Buffer.byteLength(data) > 28000000) throw new CommandError('Request too large')
  }
  const value: unknown = JSON.parse(data)
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new CommandError('Invalid request')
  return value as Record<string, unknown>
}
const server = createServer(async (request, response) => {
  const authorization = Buffer.from(request.headers.authorization ?? '')
  const expected = Buffer.from(`Bearer ${token}`)
  if (request.headers.origin || authorization.length !== expected.length || !timingSafeEqual(authorization, expected)) {
    respond(response, 403, { ok: false, error: 'Forbidden' }); return
  }
  try {
    if (request.method !== 'POST') throw new CommandError('POST required')
    const value = await body(request)
    if(request.url==='/external'){
      const key=id(value.session),session=sessionFor(key)
      if(value.action==='extension_pair'){
        if(session.activeRun)throw new CommandError('Wait for the active browser action before pairing')
        respond(response,200,{ok:true,result:await extension.pair(key)});return
      }
      if(value.action==='extension_status'){respond(response,200,{ok:true,result:extension.status(key)});return}
      if(value.action==='extension_cancel'){extension.close(key);respond(response,200,{ok:true,result:{state:'disconnected'}});return}
      if(value.action==='list'){
        const result=await external.list(key,value.endpoint)
        respond(response,200,{ok:true,result});return
      }
      if(value.action==='detach'){
        await queued(session,`detach:${id(value.input_id)}`,async()=>{if(session.external)await closeSession(session);extension.close(key)})
        respond(response,200,{ok:true,result:{open:false}});return
      }
      if(value.action!=='attach'&&value.action!=='extension_attach')throw new CommandError('Unsupported external browser action')
      const result=await queued(session,`attach:${id(value.input_id)}`,async()=>{
        if(session.activeRun)throw new CommandError('Wait for the active browser action before attaching')
        const attached=value.action==='extension_attach'?await extension.attach(key):await external.attach(key,value.candidate_id)
        if([...sessions.values()].some(other=>other!==session&&other.external?.endpoint===attached.endpoint&&other.external.target===attached.target)){await attached.browser.close();throw new CommandError('This external tab is already attached to another chat')}
        await closeSession(session)
        session.external={browser:attached.browser,endpoint:attached.endpoint,target:attached.target};session.context=attached.page.context();session.manual=true
        registerTab(session,attached.page);session.page=attached.page;session.view=new PageView(attached.page)
        return {open:true,manual:true,external:{endpoint:attached.endpoint,selected_tab_only:true},tab_id:activeTab(session)}
      })
      respond(response,200,{ok:true,result});return
    }
    if(request.url==='/control'){
      const session=sessionFor(id(value.session))
      if(value.action==='takeover'){
        // Claim before waiting: already-approved commands finish, queued model
        // commands are rejected, and run cancellation can preserve this page.
        session.manual=true
        await session.tail
        session.revision='';session.view?.invalidate()
      }else if(value.action==='release'){
        await session.tail
        session.manual=false;session.revision='';session.view?.invalidate()
      }else throw new CommandError('Unsupported control action')
      respond(response,200,{ok:true,result:{manual:session.manual,open:Boolean(session.page&&!session.page.isClosed())}});return
    }
    if(request.url==='/profile'){
      const key=id(value.session),session=sessionFor(key)
      if(session.external)throw new CommandError('External browser data belongs to its owner; detach instead')
      if(value.action!=='clear')throw new CommandError('Unsupported profile action')
      await queued(session,`profile:${id(value.input_id)}`,async()=>{await closeSession(session);storage.clear(key);session.downloads=[];session.manual=false})
      respond(response,200,{ok:true,result:{open:false,profile_cleared:true}});return
    }
    if(request.url==='/downloads'){
      const key=id(value.session),session=sessionFor(key)
      if(value.action==='list'){respond(response,200,{ok:true,result:{downloads:session.downloads}});return}
      const download=session.downloads.find(item=>item.id===id(value.download_id))
      if(!download)throw new CommandError('Download does not belong to this chat')
      if(value.action==='read')respond(response,200,{ok:true,result:{download,data:storage.download(key,download).toString('base64')}})
      else if(value.action==='delete'){
        if(download.status==='receiving')throw new CommandError('Download is still receiving')
        storage.removeDownload(key,download);session.downloads=session.downloads.filter(item=>item!==download);storage.saveDownloads(key,session.downloads)
        respond(response,200,{ok:true,result:{downloads:session.downloads}})
      }else throw new CommandError('Unsupported download action')
      return
    }
    if(request.url==='/capture'){
      const session=sessions.get(id(value.session))
      if(!session?.page||!session.view||!Number.isInteger(value.frame_seq))throw new CommandError('No displayed browser frame')
      const result=session.view.freeze(text(value.view_id,100),Number(value.frame_seq))
      respond(response,200,{ok:true,result:{...result,tab_id:activeTab(session)}});return
    }
    if(request.url==='/selection'){
      const session=sessions.get(id(value.session))
      if(!session?.page||!session.view||value.view_id!==session.view.id)throw new CommandError('Browser view changed; select again')
      const selections=[]
      for(const [frame_id,frame]of session.page.frames().slice(0,16).entries()){
        const selected=await frame.evaluate(()=>{
          const selection=window.getSelection();if(!selection||selection.isCollapsed||!selection.rangeCount)return null
          const range=selection.getRangeAt(0)
          return {text:selection.toString().slice(0,20000),start_offset:range.startOffset,end_offset:range.endOffset,anchor_tag:range.startContainer.parentElement?.tagName.toLowerCase()??null}
        }).catch(()=>null)
        if(selected?.text)selections.push({...selected,frame_id:`f${frame_id}`,frame_url:frame.url().slice(0,8192)})
      }
      if(value.view_id!==session.view?.id)throw new CommandError('Browser view changed during selection capture')
      if(!selections.length)throw new CommandError('Select text in the browser first')
      respond(response,200,{ok:true,result:{kind:'browser_selection',url:session.page.url().slice(0,8192),title:(await session.page.title()).slice(0,300),tab_id:activeTab(session),view_id:session.view.id,observed_at:new Date().toISOString(),selections}});return
    }
    if (request.url === '/cancel') {
      const run = id(value.run)
      stoppedRuns.add(run)
      // The out-of-band cancel endpoint is deliberately outside command queues.
      await Promise.all([...sessions.values()].filter(session => session.run === run && !(session.manual&&!session.activeRun)).map(closeSession))
      respond(response, 200, { ok: true }); return
    }
    if (request.url === '/finish') {
      const run=id(value.run)
      stoppedRuns.add(run)
      // Block queued calls and stop in-flight actions, while preserving pages
      // whose commands already completed before a model/provider failure.
      const owned=[...sessions.values()].filter(session=>session.run===run || session.activeRun===run)
      await Promise.all(owned.filter(session=>session.activeRun===run).map(closeSession))
      respond(response,200,{ok:true,preserved:owned.filter(session=>session.page && !session.page.isClosed()).length});return
    }
    if (request.url === '/shutdown') { respond(response, 200, { ok: true }); void shutdown(); return }
    if (request.url === '/view') {
      const session = sessions.get(id(value.session))
      if(session?.page?.isClosed()){const remaining=[...session.tabs.values()].find(p=>!p.isClosed());if(remaining)await selectPage(session,remaining)}
      let result:unknown={open:false}
      if(session?.page && !session.page.isClosed() && session.view){
        const page=session.page,view=session.view,tab_id=activeTab(session)
        const frame=await view.read(typeof value.after==='number'&&(!value.tab_id||value.tab_id===tab_id)?value.after:undefined)
        const tabs=await tabList(session),uploads=page.isClosed()?[]:await uploadInputs(page)
        result=session.page===page&&session.view===view&&activeTab(session)===tab_id
          ? {...frame,tabs,tab_id,uploads,manual:session.manual===true,downloads:session.downloads,profile_persistent:Boolean(storage.root)&&!session.external,external:session.external?{endpoint:session.external.endpoint,selected_tab_only:true}:undefined}
          : {open:Boolean(session.page&&!session.page.isClosed()),view_id:session.view?.id,tab_id:activeTab(session),tabs:await tabList(session)}
      }
      respond(response,200,{ok:true,result}); return
    }
    if (request.url === '/input') {
      const result = await enqueueInput(id(value.session), value)
      respond(response,200,{ok:true,result}); return
    }
    if (request.url !== '/command') throw new CommandError('Unknown route')
    const command: Command = { session: id(value.session), run: id(value.run), call: id(value.call), tool: text(value.tool,80), args: value.args as Command['args'] }
    if (!command.args || typeof command.args !== 'object' || Array.isArray(command.args)) throw new CommandError('Invalid arguments')
    const result = await enqueue(command)
    respond(response, 200, { ok: true, result })
  } catch (error) {
    respond(response, 200, { ok: false, error: error instanceof Error ? error.message : String(error), outcome_unknown: error instanceof CommandError && error.unknownOutcome })
  }
})
server.requestTimeout = 5000
server.headersTimeout = 5000
const idle = setInterval(() => {
  for (const [key, session] of sessions) {
    if (Date.now() - session.lastUsed > 30 * 60 * 1000) {
      // Enqueue idle cleanup so it cannot race a command in progress.
      session.tail = session.tail.then(async () => {
        if (Date.now() - session.lastUsed > 30 * 60 * 1000) { await closeSession(session); sessions.delete(key) }
      })
    }
  }
}, 60000).unref()
async function shutdown() {
  if (shuttingDown) return
  shuttingDown = true
  clearInterval(idle)
  extension.closeAll()
  await Promise.all([...sessions.values()].map(closeSession))
  await browser?.then(value => value.close()).catch(() => {})
  server.close(() => process.exit(0))
}
process.on('SIGINT', () => { void shutdown() })
process.on('SIGTERM', () => { void shutdown() })
process.stdin.resume()
process.stdin.on('end', () => { void shutdown() })
server.listen(0, '127.0.0.1', () => {
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('Invalid listener')
  process.stdout.write(JSON.stringify({ address: `http://127.0.0.1:${address.port}` }) + '\n')
})
