import {randomUUID} from 'node:crypto'
import {chromium,type Browser,type Page} from 'playwright'

type Candidate={id:string;endpoint:string;target:string;title:string;url:string;expires:number}
export class ExternalBrowser {
 readonly candidates=new Map<string,Map<string,Candidate>>()
 endpoint(raw:unknown){
  if(typeof raw!=='string'||raw.length>1000)throw Error('Provide a loopback HTTP CDP endpoint')
  const url=new URL(raw)
  if(url.hostname==='localhost')url.hostname='127.0.0.1'
  if(url.protocol!=='http:'||!['127.0.0.1','[::1]'].includes(url.hostname)||!url.port||url.username||url.password||url.search||url.hash||url.pathname!=='/')throw Error('CDP endpoint must be an HTTP loopback origin with an explicit port')
  return url.origin
 }
 private async json(endpoint:string,route:string){
  const controller=new AbortController(),timer=setTimeout(()=>controller.abort(),5000)
  try{
   const response=await fetch(endpoint+route,{redirect:'error',signal:controller.signal})
   if(!response.ok||!response.body)throw Error('CDP discovery failed')
   const chunks:Uint8Array[]=[];let size=0
   const reader=response.body.getReader()
   try{for(;;){const {value,done}=await reader.read();if(done)break;size+=value.length;if(size>128_000){controller.abort();throw Error('CDP discovery response exceeds 128 KB')};chunks.push(value)}}finally{reader.releaseLock()}
   return JSON.parse(Buffer.concat(chunks).toString('utf8'))
  }finally{clearTimeout(timer)}
 }
 async list(session:string,raw:unknown){
  const endpoint=this.endpoint(raw),targets=await this.json(endpoint,'/json/list')
  if(!Array.isArray(targets))throw Error('Invalid CDP target inventory')
  const items:Candidate[]=targets.filter(target=>target.type==='page'&&typeof target.id==='string'&&target.id.length<=160&&typeof target.url==='string'&&/^https?:\/\//.test(target.url)).slice(0,100).map(target=>({id:randomUUID(),endpoint,target:target.id,title:String(target.title??'').slice(0,300),url:target.url.slice(0,8192),expires:Date.now()+300_000}))
  this.candidates.set(session,new Map(items.map(item=>[item.id,item])))
  return {endpoint,tabs:items.map(({id,title,url})=>({candidate_id:id,title,url})),expires_in_seconds:300}
 }
 async attach(session:string,candidate:unknown):Promise<{browser:Browser;page:Page;endpoint:string;target:string}>{
  if(typeof candidate!=='string')throw Error('Select a discovered browser tab')
  const selected=this.candidates.get(session)?.get(candidate)
  if(!selected||selected.expires<Date.now())throw Error('Browser selection expired; list tabs and select again')
  const version=await this.json(selected.endpoint,'/json/version'),ws=new URL(version.webSocketDebuggerUrl)
  const origin=new URL(selected.endpoint)
  if(ws.hostname==='localhost')ws.hostname='127.0.0.1'
  if(ws.protocol!=='ws:'||ws.hostname!==origin.hostname||ws.port!==origin.port||ws.username||ws.password||ws.search||ws.hash||!/^\/devtools\/browser\/[-a-zA-Z0-9_]+$/.test(ws.pathname))throw Error('CDP discovery returned an invalid browser WebSocket')
  const browser=await chromium.connectOverCDP(ws.href,{noDefaults:true,timeout:10000})
  try{
   for(const context of browser.contexts())for(const page of context.pages()){
    const cdp=await context.newCDPSession(page)
    let target:string
    try{target=(await cdp.send('Target.getTargetInfo')).targetInfo.targetId}finally{await cdp.detach()}
    if(target===selected.target){
     if(page.url()!==selected.url)throw Error('Selected browser tab navigated; rediscover before attaching')
     this.candidates.delete(session)
     return {browser,page,endpoint:selected.endpoint,target}
    }
   }
   throw Error('Selected browser tab is no longer available')
  }catch(error){await browser.close();throw error}
 }
}
