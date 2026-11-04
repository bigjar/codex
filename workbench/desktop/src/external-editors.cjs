const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto'),os=require('node:os'),{spawn}=require('node:child_process')
const hash=value=>crypto.createHash('sha256').update(value).digest('hex')
const id=/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/
const projectKey=(project,remote)=>remote?'ssh:'+remote.host_id+':'+project:project
function executable(command){
 if(typeof command!=='string'||!command||command.length>4096||/[\0\r\n]/.test(command))throw Error('编辑器命令无效')
 const candidates=path.isAbsolute(command)?[command]:command.includes('/')||command.includes('\\')?[]:(process.env.PATH||'').split(path.delimiter).filter(Boolean).map(dir=>path.join(dir,command))
 for(const candidate of candidates)try{fs.accessSync(candidate,fs.constants.X_OK);const real=fs.realpathSync(candidate),stat=fs.statSync(real);if(stat.isFile()&&stat.size<=256_000_000)return{path:real,sha256:hash(fs.readFileSync(real))}}catch{}
 throw Error('编辑器命令不存在或不可执行')
}
function preferences(raw={}){
 if(!raw||typeof raw!=='object'||!Array.isArray(raw.handlers)||raw.handlers.length>24)throw Error('最多配置24个编辑器')
 const seen=new Set(),handlers=raw.handlers.map(value=>{
  if(!value||!id.test(value.id)||seen.has(value.id)||typeof value.label!=='string'||!value.label.trim()||value.label.length>100)throw Error('编辑器ID或名称无效');seen.add(value.id)
  const args=value.args??[];if(!Array.isArray(args)||args.length>64||args.some(arg=>typeof arg!=='string'||arg.length>4096||arg.includes('\0')))throw Error('编辑器参数无效')
  const input=value.input??'path';if(!['path','json_argument','json_stdin'].includes(input)||value.supports_ssh!==undefined&&typeof value.supports_ssh!=='boolean')throw Error('编辑器输入方式无效')
  if(value.supports_ssh&&input!=='json_stdin')throw Error('SSH编辑器须使用JSON标准输入')
  return{id:value.id,label:value.label.trim(),command:value.command,args,input,supports_ssh:value.supports_ssh===true,...(value.goto===true?{goto:true}:{})}
 })
 const preferred=raw.preferred||'',projects=raw.projects||{};if(preferred&&!seen.has(preferred)||!projects||typeof projects!=='object'||Array.isArray(projects)||Object.keys(projects).length>1000||Object.entries(projects).some(([project,handler])=>!/^[-\w]{1,160}$/.test(project)&&!/^ssh:[-\w]{1,160}:[-\w]{1,160}$/.test(project)||typeof handler!=='string'||!seen.has(handler)))throw Error('首选编辑器无效')
 return{handlers,preferred,projects}
}
function defaults(){
 const handlers=[]
 for(const value of [{id:'vscode',label:'Visual Studio Code',command:'/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code',args:['--goto'],goto:true},{id:'cursor',label:'Cursor',command:'/Applications/Cursor.app/Contents/Resources/app/bin/cursor',args:['--goto'],goto:true},{id:'zed',label:'Zed',command:'/Applications/Zed.app/Contents/MacOS/cli',args:[]},{id:'textedit',label:'TextEdit',command:'/usr/bin/open',args:['-a','TextEdit']}])try{executable(value.command);handlers.push({...value,input:'path',supports_ssh:false})}catch{}
 return{handlers,preferred:handlers[0]?.id||'',projects:{}}
}
function validateTarget(target,request){
 if(!target||target.project_id!==request.project_id||String(target.thread_id||'')!==String(request.thread_id||'')||typeof target.root!=='string'||!path.isAbsolute(target.root)||typeof target.path!=='string'||!path.isAbsolute(target.path))throw Error('工作区回执与请求不一致')
 if(target.root!==request.expected_root||typeof request.expected_project_fingerprint!=='string'||!/^[a-f0-9]{64}$/.test(request.expected_project_fingerprint)||target.project_fingerprint!==request.expected_project_fingerprint)throw Error('项目目录或授权已变化，请刷新后重新选择文件')
 if(target.relative_path!==request.path||Boolean(target.remote)!==Boolean(request.remote)||request.remote&&['profile_id','host_id','generation'].some(key=>target[key]!==request.remote[key]))throw Error('本机或SSH目标范围与请求不一致')
 if(!target.remote){const real=fs.realpathSync(target.path),stat=fs.statSync(real,{bigint:true});if(real!==target.path||(!stat.isFile()&&!stat.isDirectory())||target.identity?.device!==undefined&&(String(stat.dev)!==target.identity.device||String(stat.ino)!==target.identity.inode))throw Error('文件身份已变化，请重新打开')}
 const location=target.location;if(!location||!['line','column'].every(key=>Number.isSafeInteger(location[key])&&location[key]>=1&&location[key]<=10_000_000))throw Error('编辑器位置回执无效')
 if(location.line!==(request.line??1)||location.column!==(request.column??1))throw Error('编辑器位置与请求不一致')
 return target
}
class ExternalEditors{
 constructor({read,save,prepare,spawnProcess=spawn}){this.read=read;this.save=save;this.prepare=prepare;this.spawn=spawnProcess;this.active=new Map();const saved=this.read()||{};if(typeof saved.launch_epoch!=='string'||!/^[-a-f0-9]{36}$/.test(saved.launch_epoch))this.save({...saved,launch_epoch:crypto.randomUUID()})}
 configuration(){const saved=this.read(),value=saved?.preferences||defaults(),identities=saved?.identities||Object.fromEntries(value.handlers.map(h=>{try{return[h.id,executable(h.command)]}catch{return[h.id,null]}})),launch_epoch=saved.launch_epoch;return{preferences:value,revision:hash(JSON.stringify({preferences:value,identities,launch_epoch})),identities,launch_epoch}}
 configure(request){const current=this.configuration();if(request.reviewed!==true||request.revision!==current.revision)throw Error('编辑器配置已变化，请核对命令和参数后保存');const value=preferences(request.preferences),identities=Object.fromEntries(value.handlers.map(handler=>[handler.id,executable(handler.command)]));this.save({...this.read(),preferences:value,identities});return this.configuration()}
 prefer(request){const current=this.configuration(),handler=current.preferences.handlers.find(value=>value.id===request.handler_id);if(request.revision!==current.revision||!/^[-\w]{1,160}$/.test(request.project_id||'')||request.remote&&!/^[-\w]{1,160}$/.test(request.remote.host_id||'')||!handler)throw Error('项目或编辑器配置已变化');if(JSON.stringify(executable(handler.command))!==JSON.stringify(current.identities[handler.id]))throw Error('编辑器程序已变化，请先核对设置');this.save({...this.read(),preferences:{...current.preferences,projects:{...current.preferences.projects,[projectKey(request.project_id,request.remote)]:handler.id}},identities:current.identities});return this.configuration()}
 async open(request){
  if(request&&Object.keys(request).some(key=>!['action','operation_id','project_id','thread_id','path','line','column','handler_id','remote','launch_epoch','expected_root','expected_project_fingerprint'].includes(key)))throw Error('编辑器请求含不受支持的字段')
  if(!request||!/^[-\w]{8,160}$/.test(request.operation_id||'')||!/^[-\w]{1,160}$/.test(request.project_id||'')||typeof request.path!=='string'||request.path.length>4096||request.path.includes('\0'))throw Error('打开编辑器请求无效')
  if(['line','column'].some(key=>request[key]!==undefined&&(!Number.isSafeInteger(request[key])||request[key]<1||request[key]>10_000_000)))throw Error('编辑器行列位置无效')
  if(request.remote&&(!request.remote||typeof request.remote!=='object'||!['profile_id','host_id','generation','revision'].every(key=>typeof request.remote[key]==='string'&&request.remote[key].length>0&&request.remote[key].length<=300)))throw Error('SSH编辑器连接回执无效')
  const fingerprint=hash(JSON.stringify(request)),prior=this.read()?.receipts?.find(value=>value.id===request.operation_id)
  if(prior){if(prior.fingerprint!==fingerprint)throw Error('编辑器操作ID已绑定其他请求');return{...prior,status:prior.status==='starting'?'unknown':prior.status,replayed:false}}
  if(this.active.has(request.operation_id)){const entry=this.active.get(request.operation_id);if(entry.fingerprint!==fingerprint)throw Error('编辑器操作ID已绑定其他请求');return entry.promise}
  if(typeof request.launch_epoch!=='string'||request.launch_epoch!==this.configuration().launch_epoch)throw Error('编辑器启动记录代次已变化，请人工核对旧请求后发起新的打开操作；禁止重放')
  const pending=this.launch(request,fingerprint);this.active.set(request.operation_id,{fingerprint,promise:pending});try{return await pending}finally{this.active.delete(request.operation_id)}
 }
 inspect(operation){if(!/^[-\w]{8,160}$/.test(operation||''))throw Error('编辑器操作ID无效');const value=this.read()?.receipts?.find(row=>row.id===operation);return value?{...value,status:value.status==='starting'?'unknown':value.status}:this.active.has(operation)?{id:operation,status:'preparing'}:{id:operation,status:'not_found'}}
 resolve(request){if(request.reviewed!==true||this.active.has(request.operation_id))throw Error('请等待准备结束并人工核对编辑器');const value=this.inspect(request.operation_id);if(value.status!=='unknown')throw Error('此记录无需人工核对');const saved=this.read();this.save({...saved,receipts:saved.receipts.map(row=>row.id===request.operation_id?{...row,status:'resolved',resolved_at:new Date().toISOString()}:row)});return{resolved:true}}
 clear(request){if(request.reviewed!==true)throw Error('请先核对打开记录');const saved=this.read()||{};this.save({...saved,launch_epoch:crypto.randomUUID(),receipts:(saved.receipts||[]).filter(row=>row.status==='starting'||row.status==='unknown')});return{cleared:true}}
 async launch(request,fingerprint){
  const config=this.configuration(),chosen=request.handler_id||config.preferences.projects[projectKey(request.project_id,request.remote)]||config.preferences.preferred,handler=config.preferences.handlers.find(value=>value.id===chosen);if(!handler)throw Error('请先配置首选外部编辑器')
  const identity=executable(handler.command);if(JSON.stringify(identity)!==JSON.stringify(config.identities[chosen]))throw Error('编辑器程序已变化，请重新核对并保存配置')
  const target=validateTarget(await this.prepare(request),request);if(this.configuration().revision!==config.revision)throw Error('编辑器配置在准备期间变化，请重新打开')
  if(JSON.stringify(executable(handler.command))!==JSON.stringify(identity))throw Error('编辑器程序在准备期间变化，请重新核对配置')
  if(target.remote&&(!handler.supports_ssh||handler.input!=='json_stdin'))throw Error('此编辑器未声明支持SSH上下文')
  const payload={target:'custom:'+handler.id,path:target.path,appPath:null,location:target.directory?null:target.location,hostConfig:target.remote?target.host_config:null,remoteWorkspaceRoot:target.remote?target.root:null,remotePath:target.remote?target.path:null}
  const argument=handler.goto&&!target.directory?target.path+':'+target.location.line+':'+target.location.column:target.path
  const args=[...handler.args,...(handler.input==='path'?[argument]:handler.input==='json_argument'?[JSON.stringify(payload)]:[])]
  const record={id:request.operation_id,fingerprint,status:'starting',handler_id:handler.id,created_at:new Date().toISOString()},write=value=>{const saved=this.read()||{},receipts=(saved.receipts||[]).filter(row=>row.id!==record.id);if(receipts.length>=512)throw Error('编辑器操作记录已满，请在设置中核对并清理已确认记录');this.save({...saved,receipts:[...receipts,value]});return value};write(record)
  return new Promise((resolve,reject)=>{
   const env=Object.fromEntries(['PATH','HOME','USER','LOGNAME','LANG','LC_CTYPE','TMPDIR','SHELL','DISPLAY','WAYLAND_DISPLAY','SSH_AUTH_SOCK','XDG_RUNTIME_DIR'].filter(key=>process.env[key]!==undefined).map(key=>[key,process.env[key]]))
   let child,started=false
   try{child=this.spawn(identity.path,args,{cwd:target.remote?os.homedir():target.root,env,windowsHide:true,shell:false,stdio:[handler.input==='json_stdin'?'pipe':'ignore','ignore','ignore']})}catch(error){write({...record,status:'failed',message:String(error)});reject(error);return}
   child.once('error',error=>{if(!started){try{write({...record,status:'failed',message:String(error)})}catch{}reject(error)}})
   child.once('spawn',()=>{started=true;let result;try{result=write({...record,status:'started',pid:child.pid})}catch{result={...record,status:'unknown',pid:child.pid}}resolve(result);if(handler.input==='json_stdin'){child.stdin.on('error',()=>{});child.stdin.end(JSON.stringify(payload)+'\n')}})
   child.once('exit',(code,signal)=>{if(started)try{write({...record,status:'launcher_exited',pid:child.pid,code,signal})}catch{}})
  })
 }
}
module.exports={preferences,executable,defaults,validateTarget,ExternalEditors}
