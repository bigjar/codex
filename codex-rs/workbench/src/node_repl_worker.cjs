'use strict'
// Trusted bootstrap. Native REPL persistence is functionality; the separately
// applied deny-default macOS profile is the security boundary.
const repl=require('node:repl'),{PassThrough,Writable}=require('node:stream'),{AsyncLocalStorage,createHook}=require('node:async_hooks'),util=require('node:util'),{Console}=require('node:console')
const stdout=process.stdout.write.bind(process.stdout),als=new AsyncLocalStorage(),pending=new Map(),timers=new Map(),cells=new Map();let buffer=Buffer.alloc(0),active,sequence=0
function send(value){const bytes=Buffer.from(JSON.stringify(value));if(bytes.length>256000)throw Error('IPC output limit');const header=Buffer.alloc(4);header.writeUInt32LE(bytes.length);stdout(Buffer.concat([header,bytes]))}
function context(){const cell=als.getStore();if(!cell||cell.closed||cell!==active)throw Error('该cell已结束；后台回调不能调用下一轮工具');return cell}
function output(value){const cell=als.getStore();if(cell&&!cell.closed&&cell===active)send({type:'output',cell:cell.id,text:String(value).slice(0,16000)})}
const sink=new Writable({write(chunk,encoding,callback){try{output(chunk.toString());callback()}catch(e){callback(e)}}})
const server=repl.start({prompt:'',input:new PassThrough(),output:sink,terminal:false,useGlobal:false,ignoreUndefined:true,preview:false,breakEvalOnSigint:false})
const trustedLibraries=new Set(['node:assert/strict','node:buffer','node:crypto','node:events','node:fs','node:fs/promises','node:os','node:path','node:stream','node:stream/promises','node:string_decoder','node:url','node:util','node:zlib'])
function library(name){const canonical=String(name).startsWith('node:')?String(name):'node:'+String(name);if(!trustedLibraries.has(canonical))throw Error('库不在宿主白名单；项目npm安装与任意模块加载未授权');return require(canonical)}
function callTool(name,args={}){const cell=context(),id=++sequence;return new Promise((resolve,reject)=>{pending.set(id,{cell,resolve,reject});send({type:'tool',cell:cell.id,id,name,args})})}
const tools=new Proxy(Object.create(null),{get:(_,name)=>typeof name==='string'?(args)=>callTool(name,args):undefined})
const handles=new Map();const scope=process.env.WORKBENCH_NODE_REPL_SCOPE
function result(value){if(value?.ok===false||value?.outcome_unknown)throw Object.assign(Error(value.error||'工具操作失败/结果未知'),{receipt:value});const data=value?.result??value;if(data&&typeof data==='object'&&!Array.isArray(data)){for(const key of ['evidence','offloaded','instructions'])if(value?.[key]!==undefined&&data[key]===undefined)data[key]=value[key]}return data}
function scoped(kind,id,create){const key=kind+':'+String(id);if(!handles.has(key))handles.set(key,create());return handles.get(key)}
async function tabState(id){const state=result(await tools.browser_tabs({}));const tabs=state.tabs??state.result?.tabs??[];const tab=tabs.find(item=>String(item.id??item.tab_id)===String(id));if(!tab)throw Error('浏览器标签句柄已失效或不属于当前scope');return {state,tab}}
const browserViews=new Map(),appViews=new Map()
function tabView(id,state){const view=browserViews.get(String(id));if(!view||view.revision!==state.revision)throw Error('先显式snapshot读取该标签当前revision；句柄不自动抓屏');return view}
function browserTab(id){return scoped('tab',id,()=>Object.freeze({id:String(id),scope,
 async state(){return (await tabState(id)).tab},
 async select(){const {state,tab}=await tabState(id);if(tab.active||state.tab_id===String(id))return state;const view=result(await tools.browser_tab_select({tab_id:String(id),revision:state.revision}));browserViews.set(String(id),view);return view},
 async snapshot(){await this.select();const view=result(await tools.browser_snapshot({}));browserViews.set(String(id),view);return view},
 async screenshot(){await this.select();const view=result(await tools.browser_screenshot({}));browserViews.set(String(id),view);return view},
 async navigate(url){await this.select();const view=result(await tools.browser_navigate({url:String(url)}));browserViews.set(String(id),view);return view},
 async click(target){await this.select();const {state}=await tabState(id),view=tabView(id,state);const next=result(await tools.browser_click({target:String(target),revision:view.revision}));browserViews.set(String(id),next);return next},
 async fill(target,value){await this.select();const {state}=await tabState(id),view=tabView(id,state);const next=result(await tools.browser_fill({target:String(target),value:String(value),revision:view.revision}));browserViews.set(String(id),next);return next},
 async press(target,key){await this.select();const {state}=await tabState(id),view=tabView(id,state);const next=result(await tools.browser_press_key({target:String(target),key:String(key),revision:view.revision}));browserViews.set(String(id),next);return next},
 async close(){const {state}=await tabState(id);return result(await tools.browser_tab_close({tab_id:String(id),revision:state.revision}))}
}))}
function browser(){return scoped('browser','scope',()=>Object.freeze({scope,
 async saveDownload(downloadId,path){return result(await tools.browser_save_download({download_id:String(downloadId),path:String(path)}))},
 async tabs(){const state=result(await tools.browser_tabs({}));return (state.tabs??[]).map(item=>browserTab(item.tab_id))},
 async getTab(id){await tabState(id);return browserTab(id)},
 async newTab(url){const view=result(await tools.browser_tab_open({url:String(url)})),id=view.tab_id;if(id===undefined)throw Error('浏览器未返回稳定tab ID；请调用tabs检查真实状态');browserViews.set(String(id),view);return browserTab(id)}
}))}
async function appState(id,pid){const state=result(await tools.computer_apps({})),app=(state.apps??[]).find(item=>String(item.app_id)===String(id));if(!app||pid!==undefined&&app.pid!==pid)throw Error('应用句柄已关闭/重启或不属于当前scope');return app}
function application(id,pid){return scoped('app',id+':'+pid,()=>Object.freeze({id:String(id),pid,scope,
 async state(){return appState(id,pid)},
 async snapshot(windowId){await appState(id,pid);const args={app_id:String(id)};if(windowId!==undefined)args.window_id=Number(windowId);const view=result(await tools.computer_snapshot(args));appViews.set(id+':'+pid,view);return view},
 async windows(){await appState(id,pid);const view=appViews.get(id+':'+pid);if(!view)throw Error('先显式app.snapshot()取得真实窗口列表；枚举句柄不会自动抓屏');return (view.windows??[]).map(item=>windowHandle(id,pid,item.window_id))},
 async window(windowId){const list=await this.windows(),found=list.find(item=>item.id===Number(windowId));if(!found)throw Error('窗口ID不在显式观察的窗口列表中');return found}
}))}
function windowHandle(app,pid,id){return scoped('window',app+':'+pid+':'+id,()=>Object.freeze({id:Number(id),appId:String(app),pid,scope,
 async observed(){await appState(app,pid);const view=appViews.get(app+':'+pid),window=(view?.windows??[]).find(item=>Number(item.window_id)===Number(id));if(!window)throw Error('窗口句柄已失效');return {...window,last_observed_revision:view.revision}},
 async snapshot(){await this.observed();return application(app,pid).snapshot(id)},
 async focus(){await this.observed();appViews.delete(app+':'+pid);return result(await tools.computer_focus({app_id:String(app)}))},
 async click(args){await this.observed();const view=appViews.get(app+':'+pid);if(view.window_id!==Number(id))throw Error('须显式snapshot该窗口');const next=result(await tools.computer_click({...args,app_id:String(app),window_id:Number(id),revision:view.revision}));appViews.delete(app+':'+pid);return next},
 async type(text){await this.observed();const view=appViews.get(app+':'+pid);if(view.window_id!==Number(id))throw Error('须显式snapshot该窗口');const next=result(await tools.computer_type({text:String(text),app_id:String(app),window_id:Number(id),revision:view.revision}));appViews.delete(app+':'+pid);return next}
}))}
const documents=Object.freeze({async open(path,options={}){const view=result(await tools.artifact_open({...options,path:String(path)}));if(typeof view.version!=='string')throw Error('文档预览缺少版本；须按tool evidence核对，不把preview当全文');let current=view,closed=false;const check=()=>{if(closed)throw Error('文档句柄已关闭')};return Object.freeze({path:String(path),scope,get version(){check();return current.version},get view(){check();return current},get partial(){check();return Boolean(current.truncated||current.offloaded||current.content_truncated||current.next_part!==undefined||current.sheets?.some(sheet=>sheet.cells_truncated))},async readSource(content_offset=0,content_limit=8000){check();const next=result(await tools.artifact_open({path:String(path),content_offset,content_limit,max_parts:1}));if(next.version!==current.version)throw Error('源文件版本已变化；须重新open');return next},async readEvidence(offset=0,limit=4000){check();if(!current.evidence)throw Error('没有原始工具证据引用');return result(await tools.read_run_evidence({...current.evidence,offset,limit}))},async read(start_part=0,max_parts=100){check();const next=result(await tools.artifact_open({path:String(path),start_part,max_parts}));if(next.version!==current.version)throw Error('产物已变化；请显式重新open取得新版本句柄');return next},async edit(change){check();const next=result(await tools.artifact_edit({...change,path:String(path),version:current.version}));if(!next.artifact?.version)throw Error('缺少编辑后的版本回执；请核对证据，不自动重试');current={...next.artifact,path:String(path)};return next},close(){closed=true}})}})
const cua=Object.freeze({documents,getBrowser:async options=>{if(options!==undefined&&!(options?.id==='workbench'))throw Error('只支持当前scope已配置的workbench浏览器；不能隐式选择用户Chrome');return browser()},getTab:async id=>browser().getTab(id),createBrowserTab:async url=>browser().newTab(url),
 async getApp(id){const app=await appState(id);return application(id,app.pid)},async apps(){const state=result(await tools.computer_apps({}));return (state.apps??[]).map(item=>application(item.app_id,item.pid))}
})
Object.assign(server.context,{tools,cua,require:library,library,text:value=>output(typeof value==='string'?value:util.inspect(value,{depth:6,maxArrayLength:100,maxStringLength:8000})),console:new Console({stdout:sink,stderr:sink}),scratch:process.cwd()})
// AsyncLocalStorage binds every callback to its originating cell. A stale timer
// cannot gain the next run's authority. Native timers are cleared at cell close.
createHook({init(id,type,trigger,resource){const cell=als.getStore();if(cell&&!cell.closed&&(type==='Timeout'||type==='Immediate')){timers.set(id,{cell,type,resource});cell.timers.add(id)}},destroy(id){const value=timers.get(id);if(value){value.cell.timers.delete(id);timers.delete(id)}}}).enable()
function close(cell){cell.closed=true;for(const id of cell.timers){const timer=timers.get(id);if(timer){timer.type==='Immediate'?clearImmediate(timer.resource):clearTimeout(timer.resource);timers.delete(id)}}cell.timers.clear();for(const [id,item] of pending)if(item.cell===cell){pending.delete(id);item.reject(Error('cell已结束，嵌套工具已取消，须核对宿主回执'))}if(active===cell)active=undefined}
function complete(cell,error,value){if(cell.closed)return;const outputValue=error?undefined:util.inspect(value,{depth:5,maxArrayLength:100,maxStringLength:8000});close(cell);send({type:'done',cell:cell.id,error:error?String(error):null,value:outputValue});cells.delete(cell.id)}
server._domain.prependListener('error',error=>{const cell=als.getStore();if(cell&&!cell.closed&&cell===active)complete(cell,error);else{send({type:'fatal',error:'关闭cell的后台异常：'+String(error)});process.exit(70)}})
function receive(message){
 if(message.type==='tool_result'){const item=pending.get(message.id);if(item&&item.cell.id===message.cell){pending.delete(message.id);message.error?item.reject(Error(message.error)):item.resolve(message.result)}return}
 if(message.type==='execute'){
  if(active)throw Error('cell concurrency rejected');if(typeof message.code!=='string'||message.code.length>32000)throw Error('invalid code');const cell={id:message.cell,closed:false,timers:new Set()};active=cell;cells.set(cell.id,cell)
  als.run(cell,()=>server.eval(message.code+'\n',server.context,'node-repl-cell', (error,value)=>complete(cell,error,value)));return
 }
 if(message.type==='shutdown'){for(const cell of cells.values())close(cell);process.exit(0)}
}
process.stdin.on('data',chunk=>{buffer=Buffer.concat([buffer,chunk]);while(buffer.length>=4){const length=buffer.readUInt32LE(0);if(length>256000)process.exit(70);if(buffer.length<length+4)return;const message=JSON.parse(buffer.subarray(4,length+4));buffer=buffer.subarray(length+4);try{receive(message)}catch(error){send({type:'fatal',error:String(error)});process.exitCode=70;process.stdin.destroy()}}})
process.stdin.on('end',()=>process.exit(0));process.on('uncaughtException',error=>{send({type:'fatal',error:String(error)});process.exit(70)});process.on('unhandledRejection',()=>{})
setInterval(()=>send({type:'heartbeat'}),250).unref()
send({type:'ready',protocol:1,node:process.version,permissions:Boolean(process.permission),libraries:[...trustedLibraries],scope,heapMemoryHardLimit:false})
