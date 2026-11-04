export type SidebarPreferences={revision:number;sort:'updated_at'|'manual';pinned_order:string[];project_order:string[];thread_order:string[];sections:string[];thread_sections:Record<string,string>;thread_projects?:Record<string,string>}
export const emptySidebar=():SidebarPreferences=>({revision:0,sort:'updated_at',pinned_order:[],project_order:[],thread_order:[],sections:[],thread_sections:{},thread_projects:{}})
export async function sidebarApi(body?:SidebarPreferences&{rename_section?:{from:string;to:string}}):Promise<SidebarPreferences>{
 const response=await fetch('/api/runtime/sidebar',body?{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify(body)}:undefined)
 const result=await response.json();if(!response.ok)throw Error(result.detail||'侧栏设置未保存')
 if(!Number.isInteger(result.revision)||!['manual','updated_at'].includes(result.sort)||!['pinned_order','project_order','thread_order','sections'].every(key=>Array.isArray(result[key])&&result[key].every((value:unknown)=>typeof value==='string'))||!result.thread_sections||typeof result.thread_sections!=='object')throw Error('侧栏设置响应无效')
 if(result.thread_projects!==undefined&&(!result.thread_projects||Array.isArray(result.thread_projects)||typeof result.thread_projects!=='object'||Object.values(result.thread_projects).some(value=>typeof value!=='string')))throw Error('聊天项目归类响应无效')
 return result
}
export function manualOrder<T>(items:T[],order:string[],id:(item:T)=>string):T[]{const positions=new Map(order.map((value,index)=>[value,index]));return [...items].sort((a,b)=>(positions.get(id(a))??Number.MAX_SAFE_INTEGER)-(positions.get(id(b))??Number.MAX_SAFE_INTEGER))}
export function moveBefore(order:string[],id:string,before:string):string[]{if(id===before||!order.includes(id)||!order.includes(before))return order;const next=order.filter(value=>value!==id);next.splice(next.indexOf(before),0,id);return next}
