const {createHash}=require('node:crypto')
function verifiedConnection(value,profiles){
  if(!value||typeof value.profile_id!=='string'||typeof value.generation!=='string'||typeof value.host_id!=='string')throw Error('远程会话无效')
  const profile=profiles.find(p=>p.id===value.profile_id),live=profile?.connection
  if(!live||['profile_id','generation','host_id','origin'].some(key=>live[key]!==value[key]))throw Error('远程会话已改变，请重新连接')
  if(live.lineage!==undefined){
    const chain=live.lineage,uuid=/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
    if(!Array.isArray(chain)||chain.length<2||chain.length>5||chain.some(id=>typeof id!=='string'||!uuid.test(id))||new Set(chain).size!==chain.length||chain.at(-1)!==live.host_id)throw Error('远程祖先主机路径无效')
    if(value.lineage!==undefined&&JSON.stringify(value.lineage)!==JSON.stringify(chain))throw Error('远程祖先主机路径已改变')
    if(live.parent_profile_id!==undefined){const parent=profiles.find(p=>p.id===live.parent_profile_id)?.connection;if(!parent||parent.generation!==live.parent_generation||!Array.isArray(parent.lineage)||parent.lineage.length>=chain.length||!parent.lineage.every((id,index)=>chain[index]===id))throw Error('下级远程会话不属于当前父连接')}
  }else if(live.parent_profile_id!==undefined||live.parent_generation!==undefined)throw Error('下级远程会话缺少祖先主机路径')
  if(!/^remote-session-[0-9a-f]{32}$/.test(value.generation))throw Error('远程会话代次无效')
  const expectedHost='nexus-remote-'+createHash('sha256').update(value.generation).digest('hex').slice(0,32)+'.localhost'
  const origin=new URL(live.origin),url=new URL(value.url||live.origin)
  if(origin.protocol!=='http:'||origin.hostname!==expectedHost||!origin.port||origin.pathname!=='/'||origin.search||origin.hash||origin.username||origin.password||url.origin!==origin.origin||url.username||url.password||url.pathname!=='/'||url.hash||![...url.searchParams.keys()].every(k=>k==='ticket'||k==='thread')||url.searchParams.getAll('ticket').length>1||url.searchParams.getAll('thread').length>1||url.searchParams.has('thread')&&!/^[A-Za-z0-9_-]{1,160}$/.test(url.searchParams.get('thread')))throw Error('远程会话地址无效')
  return {origin:origin.origin,url:url.href,key:createHash('sha256').update(`${live.profile_id}:${live.generation}`).digest('hex'),name:String(profile.name||'远程工作区').slice(0,80)}
}
const FLUSH_SCRIPT="Promise.resolve().then(async()=>{if(typeof window.nexusFlushDrafts!=='function')return false;await window.nexusFlushDrafts();return true}).catch(()=>false)"
async function flushRemote(window){
  if(window.isDestroyed())return true
  let timer;try{return await Promise.race([window.webContents.executeJavaScript(FLUSH_SCRIPT).then(ok=>ok===true).catch(()=>false),new Promise(resolve=>{timer=setTimeout(()=>resolve(false),5000)})])}finally{clearTimeout(timer)}
}
module.exports={verifiedConnection,flushRemote}
