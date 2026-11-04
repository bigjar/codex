import {createServer,type Server} from 'node:http'
import {randomBytes} from 'node:crypto'
import {WebSocketServer,WebSocket} from 'ws'
import {chromium,type Browser,type Page} from 'playwright'

type Tab={title:string;url:string;targetId:string;userAgent:string}
type Pair={server:Server;wss:WebSocketServer;port:number;key:string;cdpKey:string;expires:number;timer:ReturnType<typeof setTimeout>;heartbeat:ReturnType<typeof setInterval>;extension?:WebSocket;client?:WebSocket;tab?:Tab;ready?:()=>void;failure?: (error:Error)=>void;approved:boolean;active:boolean;closed:boolean;children:Set<string>;aliases:Set<string>;browsers:Set<string>}

// One ephemeral capability, one explicitly selected tab, one CDP consumer.
// Neither the browser service's bearer credential nor other chats cross this bridge.
export class ExtensionBrowser {
 readonly pairs=new Map<string,Pair>()
 private creating=new Map<string,symbol>()
 status(session:string){const pair=this.pairs.get(session);return pair&&!pair.closed?{state:pair.active?'attached':pair.tab?'selected':'waiting',tab:pair.tab?{title:pair.tab.title,url:pair.tab.url}:undefined,expires_at:new Date(pair.expires).toISOString()}:{state:'disconnected'}}
 close(session:string){
  this.creating.delete(session)
  const pair=this.pairs.get(session);if(!pair||pair.closed)return
  pair.closed=true;clearTimeout(pair.timer);clearInterval(pair.heartbeat)
  pair.failure?.(Error('Extension connection ended; reconnect explicitly'))
  pair.extension?.close(1000,'Workbench disconnected');pair.client?.close(1000,'Selected tab disconnected')
  for(const socket of pair.wss.clients)socket.terminate()
  pair.wss.close();pair.server.close();this.pairs.delete(session)
 }
 private end(session:string,pair:Pair){if(this.pairs.get(session)===pair)this.close(session)}
 closeAll(){for(const session of new Set([...this.pairs.keys(),...this.creating.keys()]))this.close(session)}
 async pair(session:string){
  if(this.pairs.size>=16&&!this.pairs.has(session))throw Error('Too many extension pairings')
  this.close(session)
  const generation=Symbol(session);this.creating.set(session,generation)
  const server=createServer((_,response)=>{response.writeHead(404,{'cache-control':'no-store'});response.end()})
  const wss=new WebSocketServer({noServer:true,maxPayload:16_000_000,perMessageDeflate:false})
  await new Promise<void>((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',()=>{server.removeListener('error',reject);resolve()})})
  if(this.creating.get(session)!==generation){server.close();wss.close();throw Error('Pairing was superseded')}
  this.creating.delete(session)
  const port=(server.address() as {port:number}).port,key=randomBytes(32).toString('hex'),cdpKey=randomBytes(32).toString('hex')
  const pair={server,wss,port,key,cdpKey,expires:Date.now()+300_000,approved:false,active:false,closed:false,children:new Set<string>(),aliases:new Set(['root']),browsers:new Set<string>()} as Pair
  pair.timer=setTimeout(()=>this.end(session,pair),300_000)
  pair.heartbeat=setInterval(()=>{if(pair.extension?.readyState===WebSocket.OPEN)pair.extension.send(JSON.stringify({type:'ping'}))},15_000)
  this.pairs.set(session,pair)
  server.on('upgrade',(request,socket,head)=>{
   const isExtension=request.url===`/extension/${key}`
   const allowedOrigin=isExtension?typeof request.headers.origin==='string'&&/^chrome-extension:\/\/[a-p]{32}$/.test(request.headers.origin):!request.headers.origin
   if(pair.closed||request.headers.host!==`127.0.0.1:${port}`||!allowedOrigin||Date.now()>pair.expires||
    (isExtension?Boolean(pair.extension):request.url!==`/cdp/${cdpKey}`||!pair.approved||!pair.tab||Boolean(pair.client))){socket.destroy();return}
   wss.handleUpgrade(request,socket,head,ws=>{
    ws.on('error',()=>this.end(session,pair));ws.on('close',()=>this.end(session,pair))
    if(isExtension){pair.extension=ws;ws.on('message',data=>this.fromExtension(session,pair,data.toString()))}
    else{pair.client=ws;pair.active=true;ws.on('message',data=>this.fromClient(pair,data.toString()))}
   })
  })
  return {state:'waiting',pairing_url:`ws://127.0.0.1:${port}/extension/${key}`,expires_at:new Date(pair.expires).toISOString()}
 }
 private fromExtension(session:string,pair:Pair,raw:string){
  if(pair.closed||this.pairs.get(session)!==pair)return
  try{
   const message=JSON.parse(raw)
   if(message.type==='pong')return
   if(message.type==='hello'){
    if(pair.tab||pair.approved)throw Error('Pairing already selected')
    const tab=message.tab,url=new URL(tab?.url)
    if(!['http:','https:'].includes(url.protocol)||url.username||url.password||url.href.length>8192||typeof tab.targetId!=='string'||!/^[-\w]{1,160}$/.test(tab.targetId))throw Error('Select a normal HTTP(S) tab')
    pair.tab={title:String(tab.title??'').slice(0,300),url:url.href,targetId:tab.targetId,userAgent:String(tab.userAgent??'').slice(0,500)}
    return
   }
   if(message.type==='ready'&&pair.approved){pair.ready?.();return}
   if(message.type==='error'){pair.failure?.(Error(String(message.error).slice(0,500)));this.end(session,pair);return}
   if(message.type!=='cdp'||!pair.active||!message.payload)throw Error('Invalid extension message')
   const payload=message.payload
   if(payload.method==='Target.attachedToTarget'&&typeof payload.params?.sessionId==='string'){
    if(payload.params.targetInfo?.type!=='iframe'){pair.extension?.send(JSON.stringify({type:'detach_child',sessionId:payload.params.sessionId}));return}
    pair.children.add(payload.params.sessionId)
   }
   if(payload.sessionId&&!pair.aliases.has(payload.sessionId)&&!pair.children.has(payload.sessionId))return
   if(payload.method==='Target.detachedFromTarget')pair.children.delete(payload.params?.sessionId)
   if(payload.method&&payload.sessionId==='root')for(const alias of pair.aliases)this.send(pair.client,{...payload,sessionId:alias})
   else this.send(pair.client,payload)
  }catch{this.end(session,pair)}
 }
 private send(socket:WebSocket|undefined,value:unknown){if(socket?.readyState===WebSocket.OPEN){if(socket.bufferedAmount>16_000_000){socket.terminate();return};socket.send(JSON.stringify(value))}}
 private fromClient(pair:Pair,raw:string){
  if(pair.closed)return
  let message:{id:number;method:string;params?:Record<string,unknown>;sessionId?:string}
  try{message=JSON.parse(raw);if(!Number.isInteger(message.id)||typeof message.method!=='string'||message.method.length>100)throw Error('Invalid CDP request')}catch{pair.client?.close(1008,'Invalid CDP');return}
  const {id,method,params={},sessionId}=message
  const reply=(result:unknown)=>this.send(pair.client,{id,result,...(sessionId?{sessionId}:{})})
  const deny=()=>this.send(pair.client,{id,error:{code:-32000,message:'Only the explicitly shared tab is authorized'},...(sessionId?{sessionId}:{})})
  if(sessionId&&!pair.aliases.has(sessionId)&&!pair.children.has(sessionId)&&!pair.browsers.has(sessionId)){deny();return}
  const targetInfo={targetId:pair.tab!.targetId,type:'page',title:pair.tab!.title,url:pair.tab!.url,attached:true,canAccessOpener:false,browserContextId:'selected-extension-context'}
  if(!sessionId||pair.browsers.has(sessionId)){
   if(method==='Target.attachToBrowserTarget'){const alias=`browser-${randomBytes(12).toString('hex')}`;pair.browsers.add(alias);reply({sessionId:alias});return}
   if(method==='Browser.getVersion'){reply({protocolVersion:'1.3',product:`Chrome/${pair.tab!.userAgent.match(/(?:Chrome|Chromium)\/([\d.]+)/)?.[1]||'125.0.0.0'}`,revision:'extension',userAgent:pair.tab!.userAgent,jsVersion:'V8'});return}
   if(method==='Target.getBrowserContexts'){reply({browserContextIds:[]});return}
   if(method==='Target.getTargets'){reply({targetInfos:[targetInfo]});return}
   if(method==='Target.setDiscoverTargets'){reply({});return}
   if(method==='Target.setAutoAttach'){
    reply({});if(params.autoAttach)this.send(pair.client,{method:'Target.attachedToTarget',params:{sessionId:'root',targetInfo,waitingForDebugger:false}});return
   }
   if(method==='Target.attachToTarget'&&params.targetId===targetInfo.targetId){const alias=`cdp-${randomBytes(12).toString('hex')}`;pair.aliases.add(alias);reply({sessionId:alias});return}
   if(method==='Target.detachFromTarget'&&typeof params.sessionId==='string'&&params.sessionId!=='root'&&(pair.aliases.delete(params.sessionId)||pair.browsers.delete(params.sessionId))){reply({});return}
   if(method==='Target.getTargetInfo'&&(!params.targetId||params.targetId===targetInfo.targetId)){reply({targetInfo});return}
   deny();return
  }
  if(method==='Target.getTargetInfo'){reply({targetInfo});return}
  if(method.startsWith('Browser.')||method.startsWith('Storage.')||['Network.getAllCookies','Network.getCookies','Network.setCookie','Network.setCookies','Network.deleteCookies','Network.clearBrowserCookies','Network.clearBrowserCache','Page.setDownloadBehavior'].includes(method)||
    (method.startsWith('Target.')&&!['Target.setAutoAttach','Target.detachFromTarget'].includes(method))){deny();return}
  if(method==='Page.navigate'){try{const url=new URL(String(params.url));if(!['http:','https:'].includes(url.protocol)||url.username||url.password)throw Error('Invalid navigation')}catch{deny();return}}
  if(method==='Target.detachFromTarget'&&!pair.children.has(String(params.sessionId))){deny();return}
  this.send(pair.extension,{type:'command',payload:{...message,...(method==='Target.setAutoAttach'?{params:{...params,filter:[{type:'iframe',exclude:false},{exclude:true}]}}:{}),sessionId:pair.aliases.has(sessionId)?'root':sessionId,replySessionId:sessionId}})
 }
 async attach(session:string):Promise<{browser:Browser;page:Page;endpoint:string;target:string}>{
  const pair=this.pairs.get(session)
  if(!pair?.tab||!pair.extension||pair.approved||pair.closed||Date.now()>pair.expires)throw Error('Select a tab in the extension first; pairing lasts five minutes')
  pair.approved=true
  try{
   await new Promise<void>((resolve,reject)=>{const timer=setTimeout(()=>reject(Error('Extension attach timed out')),10_000);pair.ready=()=>{clearTimeout(timer);resolve()};pair.failure=error=>{clearTimeout(timer);reject(error)};this.send(pair.extension,{type:'approve'})})
   pair.expires=Date.now()+3_600_000;clearTimeout(pair.timer);pair.timer=setTimeout(()=>this.end(session,pair),3_600_000)
   const browser=await chromium.connectOverCDP(`ws://127.0.0.1:${pair.port}/cdp/${pair.cdpKey}`,{noDefaults:true,timeout:10_000})
   try{
    const page=browser.contexts()[0]?.pages()[0]
    if(!page||page.url()!==pair.tab.url)throw Error('Shared tab changed before attachment; pair again')
    return {browser,page,endpoint:'browser-extension',target:pair.tab.targetId}
   }catch(error){await browser.close();throw error}
  }catch(error){this.end(session,pair);throw error}
 }
}
