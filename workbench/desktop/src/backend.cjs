const {spawn,execFile}=require('node:child_process')
const fs=require('node:fs')
const os=require('node:os')
const path=require('node:path')
const {randomBytes}=require('node:crypto')
const {EventEmitter}=require('node:events')
const {hashFile,hashFileAsync}=require('./build-identity.cjs')

const nodeHashCache=new Map()
function cachedNodeHashSync(realNode){
  const stat=fs.statSync(realNode)
  const hit=nodeHashCache.get(realNode)
  if(hit&&hit.size===stat.size&&hit.mtimeMs===stat.mtimeMs)return hit.sha256
  const sha256=hashFile(realNode)
  nodeHashCache.set(realNode,{size:stat.size,mtimeMs:stat.mtimeMs,sha256})
  return sha256
}
async function cachedNodeHashAsync(realNode){
  const stat=await fs.promises.stat(realNode)
  const hit=nodeHashCache.get(realNode)
  if(hit&&hit.size===stat.size&&hit.mtimeMs===stat.mtimeMs)return hit.sha256
  const sha256=await hashFileAsync(realNode)
  nodeHashCache.set(realNode,{size:stat.size,mtimeMs:stat.mtimeMs,sha256})
  return sha256
}
function baseBackendEnvironment(source,o,token){
  const env={}
  for(const name of ['PATH','HOME','USER','LOGNAME','SHELL','TMPDIR','TEMP','SystemRoot','WINDIR','LANG','LC_ALL','DISPLAY','XAUTHORITY','NODE_EXTRA_CA_CERTS','SSH_AUTH_SOCK','WORKBENCH_BROWSER_TIMEOUT_MS','WORKBENCH_JS_HOST','WORKBENCH_JS_HOST_SHA256'])if(source[name])env[name]=source[name]
  Object.assign(env,{WORKBENCH_DESKTOP_TOKEN:token,WORKBENCH_BROWSER_SERVICE:o.browser,WORKBENCH_BROWSER_NODE:o.node,ELECTRON_RUN_AS_NODE:'1',WORKBENCH_BROWSER_HEADLESS:'1'})
  if(o.browserExecutable)env.WORKBENCH_BROWSER_EXECUTABLE_PATH=o.browserExecutable
  if(o.computerHelper && fs.existsSync(o.computerHelper))env.WORKBENCH_COMPUTER_HELPER=o.computerHelper
  return env
}
function backendEnvironment(source,o,token){
  const env=baseBackendEnvironment(source,o,token)
  // Only the desktop operator's own bundled executable is offered to Node REPL.
  // Neither renderer API arguments nor model settings may select this path/hash.
  if(o.node && fs.existsSync(o.node)){const node=fs.realpathSync(o.node);env.WORKBENCH_NODE_REPL_NODE=node;env.WORKBENCH_NODE_REPL_NODE_SHA256=o.nodeSha256||cachedNodeHashSync(node)}
  return env
}
async function backendEnvironmentAsync(source,o,token){
  const env=baseBackendEnvironment(source,o,token)
  if(o.node && fs.existsSync(o.node)){const node=await fs.promises.realpath(o.node);env.WORKBENCH_NODE_REPL_NODE=node;env.WORKBENCH_NODE_REPL_NODE_SHA256=o.nodeSha256||await cachedNodeHashAsync(node)}
  return env
}
function isMacProtectedPath(target,home=os.homedir(),platform=process.platform){
  if(platform!=='darwin'||typeof target!=='string'||!target||!home)return false
  const resolved=path.resolve(target)
  const resolvedHome=path.resolve(home)
  for(const folder of ['Documents','Desktop','Downloads']){
    const protectedRoot=path.join(resolvedHome,folder)
    if(resolved===protectedRoot||resolved.startsWith(protectedRoot+path.sep))return true
  }
  return false
}
function parseBootStageLine(line){
  const match=typeof line==='string'?line.match(/WORKBENCH_BOOT_STAGE=(\{[^\r\n]+\})/):null
  if(!match)return null
  try{
    const parsed=JSON.parse(match[1])
    if(typeof parsed.stage==='string'&&parsed.stage.length>0&&Number.isFinite(parsed.elapsed_ms))return {stage:parsed.stage,elapsed_ms:parsed.elapsed_ms}
  }catch{}
  return null
}
function execBuildInfoAsync(binary){
  return new Promise(resolve=>{
    execFile(binary,['--build-info'],{encoding:'utf8',timeout:10000,maxBuffer:100000},(error,stdout)=>{
      if(error){resolve({status:typeof error.code==='number'?error.code:1,stdout:stdout||''});return}
      resolve({status:0,stdout:stdout||''})
    })
  })
}
const TCC_WAIT_STAGES=new Set(['spawn','lock','data','workspace'])
const TCC_WAIT_MESSAGE='正在等待 macOS 目录访问授权，请在系统弹窗中点击“允许”；若未看到弹窗，可点击下方重新确认原数据目录访问。'

class BackendHost extends EventEmitter {
  constructor(options) {super();this.options=options;this.token=randomBytes(32).toString('hex');this.stopping=false;this.address=undefined;this.log='';this.bootTimings=undefined;BackendHost.current=this}
  async start() {
    const o=this.options
    const startedAt=Date.now()
    let parsed=o.verifiedBuild
    const buildInfoStart=Date.now()
    if(!parsed?.app_server || !parsed?.desktop_host){
      const info=await execBuildInfoAsync(o.binary)
      try{parsed=JSON.parse(info.stdout)}catch{parsed=undefined}
      if(info.status!==0 || !parsed?.app_server || !parsed?.desktop_host)throw Error('Rust 后端缺失或尚不支持桌面生命周期，请先构建工作台。')
    }
    const buildInfoMs=Date.now()-buildInfoStart
    if(!fs.existsSync(path.join(o.web,'index.html')) || !fs.existsSync(o.browser))throw Error('工作台界面或浏览器服务尚未构建。')
    const envStart=Date.now()
    const env=await backendEnvironmentAsync(process.env,o,this.token)
    const envHashMs=Date.now()-envStart
    const startupTimeoutMs=Number.isFinite(o.startupTimeoutMs)?o.startupTimeoutMs:20000
    const tccTimeoutMs=Number.isFinite(o.tccTimeoutMs)?o.tccTimeoutMs:90000
    const tccNoticeMs=Number.isFinite(o.tccNoticeMs)?o.tccNoticeMs:3000
    const tccProtected=isMacProtectedPath(o.data,o.home,o.platform)||isMacProtectedPath(o.workspace,o.home,o.platform)
    if(!tccProtected&&!fs.statSync(o.workspace).isDirectory())throw Error('项目目录不存在，请选择现有文件夹。')
    const spawnStart=Date.now()
    this.child=spawn(o.binary,['--port','0','--data',o.data,'--workspace',o.workspace,'--web',o.web],{env,stdio:['pipe','pipe','pipe'],windowsHide:true})
    this.child.stdin.on('error',()=>{})
    this.exited=new Promise(resolve=>this.child.once('close',(code,signal)=>{this.address=undefined;resolve();if(!this.stopping)this.emit('offline',`后端已停止（${signal || code}）。${this.log.slice(-1500)}`)}))
    const stages={}
    let currentStage='spawn',waitingForTcc=false
    const address=await new Promise((resolve,reject)=>{
      let settled=false,output='',stderrRemainder=''
      let timer,tccNoticeTimer
      const scheduleDeadline=ms=>{
        clearTimeout(timer)
        timer=setTimeout(()=>finish(Error(waitingForTcc?`等待 macOS 目录访问授权超时（停留在 ${currentStage} 阶段），请点击下方重新确认原数据目录访问后重试。`:`Rust 后端启动超时（停留在 ${currentStage} 阶段），请检查数据目录与日志。`)),ms)
      }
      scheduleDeadline(startupTimeoutMs)
      if(tccProtected){
        tccNoticeTimer=setTimeout(()=>{
          if(settled||!TCC_WAIT_STAGES.has(currentStage))return
          waitingForTcc=true
          scheduleDeadline(Math.max(1000,tccTimeoutMs-(Date.now()-spawnStart)))
          this.emit('tcc-wait',TCC_WAIT_MESSAGE)
        },tccNoticeMs)
      }
      const finish=(error,value)=>{if(settled)return;settled=true;clearTimeout(timer);clearTimeout(tccNoticeTimer);error?reject(error):resolve(value)}
      const handleStage=info=>{
        currentStage=info.stage
        stages[info.stage]=info.elapsed_ms
        this.emit('stage',info)
        if(waitingForTcc&&!TCC_WAIT_STAGES.has(info.stage)){
          waitingForTcc=false
          scheduleDeadline(startupTimeoutMs)
        }
      }
      this.child.once('error',error=>finish(error))
      this.child.once('exit',()=>finish(Error(this.log.trim() || 'Rust 后端在启动时退出。')))
      this.child.stderr.on('data',chunk=>{
        const text=chunk.toString()
        this.appendLog(text)
        const lines=(stderrRemainder+text).split(/\r?\n/)
        stderrRemainder=lines.pop()||''
        for(const line of lines){const parsedStage=parseBootStageLine(line);if(parsedStage)handleStage(parsedStage)}
      })
      this.child.stdout.on('data',chunk=>{
        output=(output+chunk.toString()).slice(-12000);this.appendLog(chunk.toString())
        const match=output.match(/http:\/\/127\.0\.0\.1:([0-9]+)(?:\s|$)/)
        if(match && Number(match[1])>0 && Number(match[1])<=65535)finish(undefined,`http://127.0.0.1:${match[1]}`)
      })
    })
    const spawnToReadyMs=Date.now()-spawnStart
    this.address=address
    const healthStart=Date.now()
    const response=await this.fetch('/api/health',{signal:AbortSignal.timeout(5000)})
    const health=await response.json()
    const healthMs=Date.now()-healthStart
    if(!response.ok || health.kernel?.app_server!==true)throw Error('Rust 内核健康检查失败。')
    this.bootTimings={totalMs:Date.now()-startedAt,buildInfoMs,envHashMs,spawnToReadyMs,healthMs,stages}
    this.appendLog(`[desktop-boot] ${JSON.stringify(this.bootTimings)}\n`)
    return health
  }
  appendLog(text) {
    const clean=text.split(this.token).join('[redacted]')
    this.log=(this.log+clean).slice(-12000)
    if(this.options.logFile) {
      try {
        const file=this.options.logFile;fs.mkdirSync(path.dirname(file),{recursive:true,mode:0o700})
        if(fs.existsSync(file)&&fs.statSync(file).size>2_000_000)fs.renameSync(file,file+'.old')
        fs.appendFileSync(file,clean,{mode:0o600})
      } catch { /* Logging cannot stop the owned backend. */ }
    }
  }
  async fetch(endpoint,options={}) {
    if(!this.address)throw Error('后端暂时离线，请重启桌面后端。')
    const headers=new Headers(options.headers);headers.set('x-workbench-desktop-token',this.token)
    return fetch(this.address+endpoint,{...options,headers,redirect:'error'})
  }
  async stop() {
    if(this.stopPromise)return this.stopPromise
    this.stopping=true
    this.stopPromise=(async()=>{
      if(!this.child || this.child.exitCode!==null)return
      // EOF also works if the Electron process crashes. Rust cancels its runs
      // and closes its browser child before releasing the data-directory lock.
      this.child.stdin.end()
      let timer
      await Promise.race([this.exited,new Promise(resolve=>{timer=setTimeout(()=>{this.child.kill('SIGKILL');resolve()},15000)})])
      clearTimeout(timer)
      if(this.child.exitCode===null)await this.exited
    })()
    return this.stopPromise
  }
}
module.exports={BackendHost,backendEnvironment,backendEnvironmentAsync,isMacProtectedPath,parseBootStageLine,TCC_WAIT_MESSAGE}
