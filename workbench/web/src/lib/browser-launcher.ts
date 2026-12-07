type BrowserSite={url:string;title:string}
const siteKey=(projectId:string,threadId:string)=>`nexus:browser-sites:${JSON.stringify([projectId,threadId])}`

export function addressFromInput(input:string):string{
 const value=input.trim()
 const host=value.split(/[/?#]/,1)[0]
 const local=/^(?:localhost|127\.\d+\.\d+\.\d+|\[::1\])(?::\d+)?$/i.test(host)
 const domain=/^(?:[\p{L}\d-]+\.)+[\p{L}\d-]+(?::\d+)?$/iu.test(host)
 let url:URL
 if(/^https?:\/\//i.test(value))url=new URL(value)
 else if(local||domain)url=new URL(`${local?'http':'https'}://${value}`)
 else if(/^[a-z][\w+.-]*:/i.test(value))throw Error('请输入 HTTP 或 HTTPS 网址')
 else url=new URL(`https://www.google.com/search?q=${encodeURIComponent(value)}`)
 if(url.username||url.password)throw Error('网址中不能包含登录凭据')
 return url.href
}

export async function openBrowserAddress(projectId:string,threadId:string,url:string){
 const endpoint=`/api/browser/${encodeURIComponent(threadId)}`
 const status=await fetch(`${endpoint}?${new URLSearchParams({workspace_id:projectId})}`,{cache:'no-store'})
 const view=await status.json()
 if(!status.ok||!view.ok)throw Error(view.detail??view.error??'无法读取浏览器状态')
 if(view.result.external)throw Error('已连接的外部浏览器仅支持当前网页标签')
 const response=await fetch(`${endpoint}/input`,{
  method:'POST',headers:{'Content-Type':'application/json'},
  body:JSON.stringify({workspace_id:projectId,input_id:crypto.randomUUID(),action:view.result.open?'tab_open':'navigate',url}),
 })
 const value=await response.json()
 if(!response.ok||!value.ok)throw Error(value.detail??value.error??'无法打开网页')
}

export function browserSites(projectId:string,threadId:string|null):BrowserSite[]{
 if(!threadId)return []
 try{
  const values:unknown=JSON.parse(localStorage.getItem(siteKey(projectId,threadId))||'[]')
  return Array.isArray(values)?values.filter(site=>typeof site?.url==='string'&&/^https?:\/\//i.test(site.url)&&typeof site.title==='string').slice(0,4):[]
 }catch{return []}
}

export function rememberBrowserSite(projectId:string,threadId:string,url:string,title?:string){
 try{
  const address=new URL(url)
  if(!['http:','https:'].includes(address.protocol)||address.username||address.password)return
  address.search=''
  address.hash=''
  const sites=browserSites(projectId,threadId)
  const label=(title||address.host).slice(0,140)
  if(sites[0]?.url===address.href&&sites[0].title===label)return
  localStorage.setItem(siteKey(projectId,threadId),JSON.stringify([{url:address.href,title:label},...sites.filter(site=>site.url!==address.href)].slice(0,4)))
 }catch{/* History is optional when storage is unavailable. */}
}
