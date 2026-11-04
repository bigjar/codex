const path=require('node:path')
const {ExternalEditors}=require('./external-editors.cjs')

// Fixed system targets share the existing editor launch receipt/identity logic.
// Their history is separate; existing custom editor preferences are untouched.
const fixedPreferences=()=>({handlers:[{id:'finder',label:'Finder',command:'/usr/bin/open',args:[],input:'path',supports_ssh:false},{id:'terminal',label:'Terminal',command:'/usr/bin/open',args:['-a','Terminal'],input:'path',supports_ssh:false}],preferred:'finder',projects:{}})
class ThreadWorkspaceTargets{
 constructor({read,save,prepare,spawnProcess,platform=process.platform}){
  this.platform=platform
  this.launcher=new ExternalEditors({read:()=>({...read(),preferences:fixedPreferences()}),save:value=>save({...value,preferences:fixedPreferences()}),prepare,...(spawnProcess?{spawnProcess}:{})})
 }
 open(request){
  if(this.platform!=='darwin')throw Error('Finder/Terminal 工作区打开仅支持 macOS')
  if(!request||typeof request!=='object'||Array.isArray(request)||Object.keys(request).some(key=>!['project_id','thread_id','expected_root','expected_project_fingerprint','target','operation_id'].includes(key))||!['finder','terminal'].includes(request.target)||typeof request.expected_root!=='string'||!path.isAbsolute(request.expected_root)||request.expected_root.length>4096||request.expected_root.includes('\0')||typeof request.expected_project_fingerprint!=='string'||!/^[a-f0-9]{64}$/.test(request.expected_project_fingerprint)||request.thread_id!==undefined&&(typeof request.thread_id!=='string'||!/^[-\w]{0,160}$/.test(request.thread_id)))throw Error('工作区打开请求无效')
  return this.launcher.open({action:'open',operation_id:request.operation_id,project_id:request.project_id,thread_id:request.thread_id||'',path:'.',line:1,column:1,handler_id:request.target,launch_epoch:this.launcher.configuration().launch_epoch,expected_root:request.expected_root,expected_project_fingerprint:request.expected_project_fingerprint})
 }
 operation(request){
  if(!request||typeof request!=='object'||Array.isArray(request)||Object.keys(request).some(key=>!['action','operation_id','reviewed'].includes(key)))throw Error('工作区打开记录请求无效')
  if(request.action==='inspect')return this.launcher.inspect(request.operation_id)
  if(request.action==='resolve')return this.launcher.resolve(request)
  if(request.action==='clear-history')return this.launcher.clear(request)
  throw Error('工作区打开记录操作无效')
 }
}
module.exports={ThreadWorkspaceTargets}
