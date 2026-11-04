export type RemoteConnection={profile_id:string;host_id:string;generation:string;origin:string;url?:string}
export type RemoteProfile={id:string;name:string;transport:'https'|'ssh';url:string;expected_host_id:string;has_token?:boolean;ssh_host:string;ssh_user:string;ssh_port:number;remote_port:number;identity_file:string;use_ssh_config?:boolean;proxy_jump?:string;connection?:RemoteConnection}
export type RemoteNestedReceipt={id:string;profile_id:string;generation:string;host_id:string;remote_profile_id?:string;remote_generation?:string;status:string}
export type RemoteHostsView={profiles:RemoteProfile[];revision:string|null;nested_connections?:RemoteProfile[];nested_cleanup?:RemoteNestedReceipt[];nested_owners?:RemoteNestedReceipt[]}
export const newRemoteProfile=():RemoteProfile=>({id:'',name:'',transport:'ssh',url:'',expected_host_id:'',ssh_host:'',ssh_user:'',ssh_port:22,remote_port:8774,identity_file:'',use_ssh_config:false,proxy_jump:''})
export async function remoteHostsApi<T>(path='',body?:object,method=body?'POST':'GET'):Promise<T>{
 const response=await fetch(`/api/remote-hosts${path}`,{method,...(body?{headers:{'content-type':'application/json'},body:JSON.stringify(body)}:{})})
 const value=await response.json();if(!response.ok)throw Error(value.detail||'远程主机操作失败');return value
}
export async function remoteWindowUrl(connection:RemoteConnection):Promise<string>{
 if(!/^remote-session-[0-9a-f]{32}$/.test(connection.generation))throw Error('远程会话代次无效')
 const digest=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(connection.generation)),hostname='nexus-remote-'+[...new Uint8Array(digest)].map(byte=>byte.toString(16).padStart(2,'0')).join('').slice(0,32)+'.localhost'

 const origin=new URL(connection.origin),target=new URL(connection.url||connection.origin)
 if(origin.protocol!=='http:'||origin.hostname!==hostname||!origin.port||origin.pathname!=='/'||origin.search||origin.hash||origin.username||origin.password||target.origin!==origin.origin||target.username||target.password||target.pathname!=='/'||target.hash||![...target.searchParams.keys()].every(key=>key==='ticket'||key==='thread'))throw Error('远程会话地址无效')
 if(target.searchParams.getAll('ticket').length>1||target.searchParams.getAll('thread').length>1||target.searchParams.has('thread')&&!/^[A-Za-z0-9_-]{1,160}$/.test(target.searchParams.get('thread')!))throw Error('远程聊天地址无效')
 return target.href
}
