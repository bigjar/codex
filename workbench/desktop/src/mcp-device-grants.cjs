const CAPABILITIES=new Set(['camera','microphone','geolocation','clipboardWrite'])
function requestValue(value){
 const result={}
 for(const key of ['id','projectId','threadId','viewId','policyDigest','generation']){if(typeof value?.[key]!=='string'||!value[key]||value[key].length>300||/[\s\x00-\x1f]/.test(value[key]))throw Error('MCP设备视图身份无效');result[key]=value[key]}
 return result
}
function metadata(value,request,now=Date.now()){
 const origin=new URL(value.origin),url=new URL(value.url),expires=Date.parse(value.expires_at)
 if(origin.protocol!=='http:'||(!/^[a-z0-9-]{1,60}$/.test(request.generation)||origin.hostname!==`nexus-mcp-${request.generation}.localhost`)||!origin.port||origin.pathname!=='/'||origin.search||origin.hash||origin.username||origin.password||url.origin!==origin.origin||url.username||url.password||!Number.isFinite(expires)||expires<=now||expires>now+86400000)throw Error('MCP设备视图来源或有效期无效')
 for(const [from,to]of [['id','id'],['projectId','project_id'],['threadId','thread_id'],['viewId','view_id'],['policyDigest','policy_digest'],['generation','generation']])if(request[from]!==value[to])throw Error('MCP设备视图已变化')
 if(!Array.isArray(value.permissions)||value.permissions.length>4||value.permissions.some(cap=>!CAPABILITIES.has(cap)))throw Error('MCP设备能力无效')
 return {...value,origin:origin.origin,permissions:[...new Set(value.permissions)]}
}
function permits(value,permission,details){
 if(details?.isMainFrame!==false||Date.parse(value.expires_at)<=Date.now())return false
 let origin;try{origin=new URL(details.requestingUrl).origin}catch{return false}
 if(origin!==value.origin)return false
 if(details.securityOrigin!==undefined){try{if(new URL(details.securityOrigin).origin!==value.origin)return false}catch{return false}}
 if(permission==='media'){const types=details.mediaTypes;return Array.isArray(types)&&types.length>0&&types.every(type=>type==='audio'?value.permissions.includes('microphone'):type==='video'&&value.permissions.includes('camera'))}
 if(permission==='geolocation')return value.permissions.includes('geolocation')
 if(permission==='clipboard-sanitized-write')return value.permissions.includes('clipboardWrite')
 return false
}
class McpDeviceGrants{
 constructor(fetch){this.fetch=fetch;this.owners=new Map();this.pending=new Map()}
 async read(request){const query=new URLSearchParams({project_id:request.projectId,thread_id:request.threadId,view_id:request.viewId,policy_digest:request.policyDigest,generation:request.generation});const response=await this.fetch(`/api/mcp-apps/${encodeURIComponent(request.id)}/device-status?${query}`);if(!response.ok)throw Error('MCP设备授权已撤销或视图已关闭');return metadata(await response.json(),request)}
 async register(owner,value){const request=requestValue(value);let pending=this.pending.get(owner);if(!pending){pending=new Map();this.pending.set(owner,pending)}if(pending.size>=16&&!pending.has(request.id))throw Error('设备视图数量超过上限');const token={generation:request.generation};pending.set(request.id,token);this.owners.get(owner)?.delete(request.id);try{const fresh=await this.read(request);if(owner.isDestroyed()||this.pending.get(owner)?.get(request.id)!==token)throw Error('设备视图注册已取消');let grants=this.owners.get(owner);if(!grants){grants=new Map();this.owners.set(owner,grants)}if(grants.size>=16&&!grants.has(request.id))throw Error('设备视图数量超过上限');grants.set(request.id,{request,value:fresh});return fresh}finally{if(this.pending.get(owner)?.get(request.id)===token)this.pending.get(owner).delete(request.id)}}
 unregister(owner,value){if(typeof value?.id!=='string'||typeof value.generation!=='string')throw Error('MCP设备注销身份无效');const pending=this.pending.get(owner);if(pending?.get(value.id)?.generation===value.generation)pending.delete(value.id);const grants=this.owners.get(owner),prior=grants?.get(value.id);if(prior?.request.generation===value.generation)grants.delete(value.id);if(grants?.size===0)this.owners.delete(owner)}
 clear(owner){this.owners.delete(owner);this.pending.delete(owner)}
 async allow(owner,permission,details){
  if(!owner||owner.isDestroyed()||details?.isMainFrame!==false)return false
  let origin;try{origin=new URL(details.requestingUrl).origin}catch{return false}
  const grants=this.owners.get(owner),entry=[...(grants?.values()||[])].find(entry=>entry.value.origin===origin)
  if(!entry)return false
  try{const fresh=await this.read(entry.request);if(this.owners.get(owner)?.get(entry.request.id)!==entry||fresh.origin!==origin||owner.isDestroyed())return false;entry.value=fresh;return permits(fresh,permission,details)}catch{if(grants?.get(entry.request.id)===entry)grants.delete(entry.request.id);return false}
 }
}
module.exports={requestValue,metadata,permits,McpDeviceGrants}
