let connection,selected
let approved=false,lastError='',generation=0
const children=new Set(),rejectedChildren=new Set()
const current=(socket,version)=>connection===socket&&generation===version
const send=(value,socket=connection)=>{if(socket?.readyState===WebSocket.OPEN)socket.send(JSON.stringify(value))}
const normalUrl=raw=>{const url=new URL(raw);if(!['http:','https:'].includes(url.protocol)||url.username||url.password)throw Error('请选择普通 HTTP(S) 网页标签');return url.href}
async function teardown(reason,socket,version){
 if(connection!==socket)return
 const tab=selected;selected=undefined;approved=false;children.clear();rejectedChildren.clear();connection=undefined;lastError=reason
 socket?.close()
 if(tab)await chrome.debugger.detach({tabId:tab.id}).catch(()=>{})
 if(generation===version&&!connection)await chrome.action.setBadgeText({text:''})
}
async function disconnect(reason='连接已结束',socket=connection){
 if(connection!==socket)return
 await teardown(reason,socket,++generation)
}
async function pair(raw,tabId){
 const url=new URL(raw)
 if(url.protocol!=='ws:'||url.hostname!=='127.0.0.1'||!url.port||url.username||url.password||url.search||url.hash||!/^\/extension\/[a-f0-9]{64}$/.test(url.pathname))throw Error('请输入工作台生成的本机一次性配对地址')
 const version=++generation
 const nativeTab=await chrome.tabs.get(tabId)
 const target=(await chrome.debugger.getTargets()).find(target=>target.tabId===nativeTab.id)
 if(generation!==version)throw Error('配对已被新请求替代')
 if(!target)throw Error('此标签暂时不可连接')
 const tab={id:nativeTab.id,url:target.url,title:target.title};normalUrl(tab.url)
 await teardown('',connection,version)
 if(generation!==version)throw Error('配对已被新请求替代')
 selected=tab;lastError=''
 const socket=new WebSocket(url.href);connection=socket
 socket.onclose=()=>{if(current(socket,version))void disconnect('连接已断开；请重新配对，不会自动重发操作',socket)}
 socket.onerror=()=>{if(current(socket,version))lastError='无法连接本机工作台'}
 socket.onmessage=event=>{void receive(socket,version,event.data).catch(error=>{if(!current(socket,version))return;send({type:'error',error:String(error.message).slice(0,400)},socket);void disconnect(String(error.message),socket)})}
 try{await new Promise((resolve,reject)=>{const timer=setTimeout(()=>reject(Error('配对连接超时')),5000);socket.onopen=()=>{clearTimeout(timer);resolve()};socket.addEventListener('error',()=>{clearTimeout(timer);reject(Error('配对连接失败'))},{once:true})})}
 catch(error){if(current(socket,version))await disconnect(String(error.message),socket);throw error}
 if(!current(socket,version))throw Error('配对已被新请求替代')
 send({type:'hello',tab:{title:tab.title,url:tab.url,targetId:target.id,userAgent:navigator.userAgent}},socket)
 await chrome.action.setBadgeText({text:'待确认'})
 return {selected:{title:tab.title,url:tab.url},state:'selected'}
}
async function receive(socket,version,raw){
 if(!current(socket,version)||!selected)return
 const tab=selected,message=JSON.parse(raw)
 if(message.type==='ping'){send({type:'pong'},socket);return}
 if(message.type==='approve'){
  if(approved)throw Error('此配对已确认')
  const target=(await chrome.debugger.getTargets()).find(target=>target.tabId===tab.id)
  if(!current(socket,version))return
  if(!target||normalUrl(target.url)!==tab.url)throw Error('标签已变化，请重新配对')
  await chrome.debugger.attach({tabId:tab.id},'1.3')
  if(!current(socket,version)){await chrome.debugger.detach({tabId:tab.id}).catch(()=>{});return}
  approved=true;await chrome.action.setBadgeText({text:'已连接'});if(current(socket,version))send({type:'ready'},socket);return
 }
 if(!approved)throw Error('请先在工作台确认连接')
 if(message.type==='detach_child'){
  if(rejectedChildren.delete(message.sessionId)){
   await chrome.debugger.sendCommand({tabId:tab.id,sessionId:message.sessionId},'Runtime.runIfWaitingForDebugger').catch(()=>{})
   if(current(socket,version))await chrome.debugger.sendCommand({tabId:tab.id},'Target.detachFromTarget',{sessionId:message.sessionId}).catch(()=>{})
  }
  return
 }
 if(message.type!=='command'||!message.payload)throw Error('无效命令')
 const {id,method,params={},sessionId,replySessionId=sessionId}=message.payload
 if(!Number.isInteger(id)||typeof method!=='string'||!sessionId||sessionId!=='root'&&!children.has(sessionId))throw Error('无效标签会话')
 const target=(await chrome.debugger.getTargets()).find(target=>target.tabId===tab.id)
 if(!current(socket,version))return
 if(!target)throw Error('所选标签已关闭');normalUrl(target.url)
 if(method.startsWith('Browser.')||method.startsWith('Storage.')||['Network.getAllCookies','Network.getCookies','Network.setCookie','Network.setCookies','Network.deleteCookies','Network.clearBrowserCookies','Network.clearBrowserCache','Page.setDownloadBehavior'].includes(method)||(method.startsWith('Target.')&&!['Target.setAutoAttach','Target.detachFromTarget'].includes(method)))throw Error('命令超出所选标签权限')
 if(method==='Target.detachFromTarget'&&!children.has(params.sessionId))throw Error('子会话不属于所选标签')
 if(method==='Page.navigate')normalUrl(params.url)
 const safeParams=method==='Target.setAutoAttach'?{...params,filter:[{type:'iframe',exclude:false},{exclude:true}]}:params
 try{
  const result=await chrome.debugger.sendCommand({tabId:tab.id,...(sessionId==='root'?{}:{sessionId})},method,safeParams)
  if(current(socket,version))send({type:'cdp',payload:{id,result:result??{},sessionId:replySessionId}},socket)
 }catch(error){if(current(socket,version))send({type:'cdp',payload:{id,error:{code:-32000,message:String(error.message).slice(0,1000)},sessionId:replySessionId}},socket)}
}
chrome.debugger.onEvent.addListener((source,method,params)=>{
 if(!approved||source.tabId!==selected?.id)return
 if(method==='Target.attachedToTarget'){
  if(params.targetInfo?.type==='iframe')children.add(params.sessionId)
  else rejectedChildren.add(params.sessionId)
 }
 if(source.sessionId&&!children.has(source.sessionId))return
 send({type:'cdp',payload:{method,params,sessionId:source.sessionId||'root'}})
 if(method==='Target.detachedFromTarget'){children.delete(params.sessionId);rejectedChildren.delete(params.sessionId)}
})
chrome.debugger.onDetach.addListener(source=>{if(source.tabId===selected?.id)void disconnect('调试连接被浏览器或用户终止')})
chrome.tabs.onRemoved.addListener(tabId=>{if(tabId===selected?.id)void disconnect('所选标签已关闭')})
chrome.tabs.onUpdated.addListener((tabId,change)=>{if(tabId===selected?.id&&change.url){try{normalUrl(change.url)}catch{void disconnect('所选标签离开 HTTP(S) 网页')}}})
chrome.runtime.onMessage.addListener((message,_sender,respond)=>{
 if(message.type==='status'){respond({state:approved?'attached':selected?'selected':'disconnected',selected,error:lastError});return}
 if(message.type==='disconnect'){void disconnect().then(()=>respond({ok:true}));return true}
 if(message.type==='pair'){void pair(message.url,message.tabId).then(respond,error=>respond({error:String(error.message)}));return true}
})
