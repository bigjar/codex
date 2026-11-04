const {spawn,spawnSync}=require('node:child_process')
const fs=require('node:fs')
const path=require('node:path')
const {randomBytes}=require('node:crypto')
const {EventEmitter}=require('node:events')
function backendEnvironment(source,o,token){
  const env={}
  for(const name of ['PATH','HOME','USER','LOGNAME','SHELL','TMPDIR','TEMP','SystemRoot','WINDIR','LANG','LC_ALL','DISPLAY','XAUTHORITY','NODE_EXTRA_CA_CERTS','SSH_AUTH_SOCK','WORKBENCH_BROWSER_TIMEOUT_MS','WORKBENCH_JS_HOST','WORKBENCH_JS_HOST_SHA256'])if(source[name])env[name]=source[name]
  Object.assign(env,{WORKBENCH_DESKTOP_TOKEN:token,WORKBENCH_BROWSER_SERVICE:o.browser,WORKBENCH_BROWSER_NODE:o.node,ELECTRON_RUN_AS_NODE:'1',WORKBENCH_BROWSER_HEADLESS:'1'})
  // Only the desktop operator's own bundled executable is offered to Node REPL.
  // Neither renderer API arguments nor model settings may select this path/hash.
  if(o.node && fs.existsSync(o.node)){const node=fs.realpathSync(o.node);env.WORKBENCH_NODE_REPL_NODE=node;env.WORKBENCH_NODE_REPL_NODE_SHA256=require('./build-identity.cjs').hashFile(node)}
  if(o.browserExecutable)env.WORKBENCH_BROWSER_EXECUTABLE_PATH=o.browserExecutable
  if(o.computerHelper && fs.existsSync(o.computerHelper))env.WORKBENCH_COMPUTER_HELPER=o.computerHelper
  return env
}

class BackendHost extends EventEmitter {
  constructor(options) {super();this.options=options;this.token=randomBytes(32).toString('hex');this.stopping=false;this.address=undefined;this.log='';BackendHost.current=this}
  async start() {
    const o=this.options
    const info=spawnSync(o.binary,['--build-info'],{encoding:'utf8',timeout:10000,maxBuffer:100000})
    let parsed;try{parsed=JSON.parse(info.stdout)}catch{}
    if(info.status!==0 || !parsed?.app_server || !parsed?.desktop_host)throw Error('Rust 后端缺失或尚不支持桌面生命周期，请先构建工作台。')
    if(!fs.existsSync(path.join(o.web,'index.html')) || !fs.existsSync(o.browser))throw Error('工作台界面或浏览器服务尚未构建。')
    if(!fs.statSync(o.workspace).isDirectory())throw Error('项目目录不存在，请选择现有文件夹。')
    const env=backendEnvironment(process.env,o,this.token)
    this.child=spawn(o.binary,['--port','0','--data',o.data,'--workspace',o.workspace,'--web',o.web],{env,stdio:['pipe','pipe','pipe'],windowsHide:true})
    this.child.stdin.on('error',()=>{})
    this.exited=new Promise(resolve=>this.child.once('close',(code,signal)=>{this.address=undefined;resolve();if(!this.stopping)this.emit('offline',`后端已停止（${signal || code}）。${this.log.slice(-1500)}`)}))
    const address=await new Promise((resolve,reject)=>{
      let settled=false,output=''
      const timer=setTimeout(()=>finish(Error('Rust 后端启动超时，请检查数据目录与日志。')),20000)
      const finish=(error,value)=>{if(settled)return;settled=true;clearTimeout(timer);error?reject(error):resolve(value)}
      this.child.once('error',error=>finish(error))
      this.child.once('exit',()=>finish(Error(this.log.trim() || 'Rust 后端在启动时退出。')))
      this.child.stderr.on('data',chunk=>this.appendLog(chunk.toString()))
      this.child.stdout.on('data',chunk=>{
        output=(output+chunk.toString()).slice(-12000);this.appendLog(chunk.toString())
        const match=output.match(/http:\/\/127\.0\.0\.1:([0-9]+)(?:\s|$)/)
        if(match && Number(match[1])>0 && Number(match[1])<=65535)finish(undefined,`http://127.0.0.1:${match[1]}`)
      })
    })
    this.address=address
    const response=await this.fetch('/api/health',{signal:AbortSignal.timeout(5000)})
    const health=await response.json()
    if(!response.ok || health.kernel?.app_server!==true)throw Error('Rust 内核健康检查失败。')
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
module.exports={BackendHost,backendEnvironment}
