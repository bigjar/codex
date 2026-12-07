// Topology follows the shipped Codex content/bottom controllers. Left/right
// changes content/chat ordering; it never allocates a third tool sidebar.
export type ToolKind='terminal'|'editor'|'review'|'browser'|'apps'
export type Kind=ToolKind|'new-tab'
export type Destination='left'|'right'|'bottom'
export type Route={id:string;kind:Kind;sessionId?:string}
export type Pane={ids:string[];active:string|null;open:boolean}
export type ContentSplit={secondary:string;ratio:number;focus:'primary'|'secondary';others?:string[];focusedId?:string;rowRatio?:number;lowerRatio?:number}
export const CONTENT_AREA_LIMIT=4
export const SHELL_ROUTE_LIMIT=32
export type ShellState={version:1;routes:Route[];content:Pane;bottom:Pane;side:'left'|'right';full:boolean;focus:'main'|'content'|'bottom';split?:ContentSplit}
export const registry:Record<Kind,{title:string;destinations:Destination[]}>={terminal:{title:'终端',destinations:['left','right','bottom']},editor:{title:'文件',destinations:['left','right']},review:{title:'变更',destinations:['left','right']},browser:{title:'浏览器',destinations:['left','right']},apps:{title:'插件 App',destinations:['left','right']},'new-tab':{title:'新标签页',destinations:['left','right']}}
const singleRoute=(kind:Kind)=>kind!=='terminal'&&kind!=='new-tab'
const pane=():Pane=>({ids:[],active:null,open:false})
export const emptyShell=():ShellState=>({version:1,routes:[],content:pane(),bottom:pane(),side:'right',full:false,focus:'main'})
export const shellKey=(project:string,thread:string|null)=>`nexus:shell:v1:${JSON.stringify([project,thread])}`
export function contentAreas(state:ShellState):string[]{return [state.content.active,...(state.split?[state.split.secondary,...(state.split.others||[])]:[])].filter((id,index,items):id is string=>!!id&&state.content.ids.includes(id)&&items.indexOf(id)===index).slice(0,CONTENT_AREA_LIMIT)}
export function contentFocus(state:ShellState):string|null {const ids=contentAreas(state);return state.split?.focusedId&&ids.includes(state.split.focusedId)?state.split.focusedId:state.split?.focus==='secondary'?state.split.secondary:state.content.active}
function withAreas(state:ShellState,ids:string[],focus:string|null):ShellState {
 const next={...state,content:{...state.content,active:ids[0]||null}},old=state.split
 if(ids.length<2){delete next.split;return next}
 const focused=focus&&ids.includes(focus)?focus:ids[0]
 next.split={secondary:ids[1],ratio:old?.ratio??.5,focus:focused===ids[0]?'primary':'secondary',...(ids.length>2?{others:ids.slice(2),rowRatio:old?.rowRatio??.5,lowerRatio:old?.lowerRatio??.5}:{}),...(ids.indexOf(focused)>1?{focusedId:focused}:{})};return next
}
export function restoreShell(raw:string|null):ShellState {
  const state=emptyShell()
  try {const saved=JSON.parse(raw||'null');if(saved?.version!==1||!Array.isArray(saved.routes))return state
    const seen=new Set<string>(),kinds=new Set<string>()
    state.routes=saved.routes.filter((r:Route)=>{if(!r||typeof r.id!=='string'||!Object.hasOwn(registry,r.kind)||seen.has(r.id))return false;if(r.kind==='terminal'&&(typeof r.sessionId!=='string'||r.id!==`terminal:${r.sessionId}`))return false;if(singleRoute(r.kind)&&kinds.has(r.kind))return false;seen.add(r.id);kinds.add(r.kind);return true}).map((r:Route)=>({id:r.id,kind:r.kind,...(r.kind==='terminal'?{sessionId:r.sessionId}:{})})).slice(0,SHELL_ROUTE_LIMIT)
    const used=new Set<string>()
    for(const domain of ['content','bottom'] as const){const value=saved[domain];const ids=Array.isArray(value?.ids)?value.ids.filter((id:unknown)=>{if(typeof id!=='string'||used.has(id)||!state.routes.some(r=>r.id===id&&(domain!=='bottom'||r.kind==='terminal')))return false;used.add(id);return true}):[];state[domain]={ids,active:ids.includes(value?.active)?value.active:ids[0]||null,open:ids.length>0&&value?.open===true}}
    state.routes=state.routes.filter(r=>used.has(r.id));state.side=saved.side==='left'?'left':'right';state.full=saved.full===true;state.focus=saved.focus==='content'&&state.content.open?'content':saved.focus==='bottom'&&state.bottom.open?'bottom':'main'
    if(typeof saved.split?.secondary==='string'&&state.content.ids.includes(saved.split.secondary)&&saved.split.secondary!==state.content.active)state.split={secondary:saved.split.secondary,ratio:typeof saved.split.ratio==='number'&&Number.isFinite(saved.split.ratio)?Math.max(.25,Math.min(.75,saved.split.ratio)):.5,focus:saved.split.focus==='secondary'?'secondary':'primary'}
    if(state.split){const others=Array.isArray(saved.split.others)?saved.split.others.filter((id:unknown):id is string=>typeof id==='string'&&state.content.ids.includes(id)&&id!==state.content.active&&id!==state.split!.secondary).filter((id:string,index:number,items:string[])=>items.indexOf(id)===index).slice(0,2):[];if(others.length){state.split.others=others;for(const field of ['rowRatio','lowerRatio']as const){const value=saved.split[field];state.split[field]=typeof value==='number'&&Number.isFinite(value)?Math.max(.25,Math.min(.75,value)):.5}if(typeof saved.split.focusedId==='string'&&contentAreas(state).includes(saved.split.focusedId))state.split.focusedId=saved.split.focusedId}}
  }catch{/* Invalid/old preferences cannot invent sessions. */}return state
}
export function removeRoute(state:ShellState,id:string):ShellState {
  const next={...state,routes:state.routes.filter(r=>r.id!==id)}
  for(const domain of ['content','bottom'] as const){const p=state[domain],index=p.ids.indexOf(id),ids=p.ids.filter(value=>value!==id);next[domain]={...p,ids,active:p.active===id?ids[Math.max(0,index-1)]||ids[0]||null:p.active,open:p.open&&ids.length>0}}
  if(state.split&&contentAreas(state).includes(id)){const remaining=contentAreas(state).filter(value=>value!==id);const repaired=withAreas(next,remaining,contentFocus(state)===id?remaining[Math.max(0,contentAreas(state).indexOf(id)-1)]||remaining[0]:contentFocus(state));next.content=repaired.content;if(repaired.split)next.split=repaired.split;else delete next.split}
  if(!next[next.focus==='bottom'?'bottom':'content'].open)next.focus='main'
  return next
}
export function openRoute(state:ShellState,route:Route,destination?:Destination):ShellState {
  if(singleRoute(route.kind))route=state.routes.find(value=>value.kind===route.kind)||route
  const current=state.bottom.ids.includes(route.id)?'bottom':state.side
  const target=destination|| (state.routes.some(r=>r.id===route.id)?current:route.kind==='terminal'?'bottom':'right')
  if(!registry[route.kind].destinations.includes(target))return state
  const existingDomain=state.bottom.ids.includes(route.id)?'bottom':'content'
  if(state.routes.some(r=>r.id===route.id)&&existingDomain===(target==='bottom'?'bottom':'content'))return {...activateRoute(state,route.id),...(target==='bottom'?{}:{side:target,...(destination?{full:false}:{})})}
  const next=removeRoute(state,route.id),domain=target==='bottom'?'bottom':'content'
  next.routes=[...next.routes,route];next[domain]={ids:[...next[domain].ids,route.id],active:domain==='content'&&next.split?next.content.active:route.id,open:true};next.focus=domain
  if(target!=='bottom'){next.side=target;if(destination)next.full=false}
  return domain==='content'?activateRoute(next,route.id):next
}
export function openFromNewTab(state:ShellState,kind:Exclude<ToolKind,'terminal'>,newTabId?:string):ShellState {
  const route=state.routes.find(item=>item.kind===kind)??{id:kind,kind}
  if(!newTabId||!state.routes.some(item=>item.id===newTabId&&item.kind==='new-tab'))return openRoute(state,route)
  const areas=contentAreas(state)
  if(areas.includes(route.id))return activateRoute(removeRoute(state,newTabId),route.id)
  const ids=state.content.ids.filter(id=>id!==route.id).map(id=>id===newTabId?route.id:id)
  const routes=state.routes.some(item=>item.id===route.id)?state.routes.filter(item=>item.id!==newTabId):state.routes.map(item=>item.id===newTabId?route:item)
  const next:ShellState={...state,routes,content:{...state.content,ids,open:true},focus:'content'}
  return areas.includes(newTabId)?withAreas(next,areas.map(id=>id===newTabId?route.id:id),route.id):activateRoute(next,route.id)
}
export function activateRoute(state:ShellState,id:string):ShellState {
  const domain=state.bottom.ids.includes(id)?'bottom':'content'
  if(!state[domain].ids.includes(id))return state
  if(domain==='content'&&state.split){const ids=contentAreas(state);if(!ids.includes(id))ids[Math.max(0,ids.indexOf(contentFocus(state)!) )]=id;return {...withAreas(state,ids,id),content:{...state.content,active:ids[0],open:true},focus:'content'}}
  return {...state,[domain]:{...state[domain],active:id,open:true},focus:domain}
}
export function splitContent(state:ShellState,id:string):ShellState {
  const route=state.routes.find(route=>route.id===id)
  if(!route||!state.content.active)return state
  const areas=contentAreas(state);if(areas.includes(id))return activateRoute(state,id);if(areas.length>=CONTENT_AREA_LIMIT)return state
  let next=state
  if(state.bottom.ids.includes(id)){next=removeRoute(state,id);next={...next,routes:[...next.routes,route],content:{...next.content,ids:[...next.content.ids,id]}}}
  if(!next.content.ids.includes(id))return state
  return {...withAreas(next,[...areas,id],id),content:{...next.content,active:areas[0],open:true},focus:'content'}
}
export function openContentArea(state:ShellState,route:Route):ShellState {if(singleRoute(route.kind))route=state.routes.find(value=>value.kind===route.kind)||route;if(contentAreas(state).length>=CONTENT_AREA_LIMIT&&!contentAreas(state).includes(route.id))return state;if(!state.content.active)return openRoute(state,route,state.side);const next=state.routes.some(value=>value.id===route.id)?state:{...state,routes:[...state.routes,route],content:{...state.content,ids:[...state.content.ids,route.id]}};return splitContent(next,route.id)}
export function collapseContentArea(state:ShellState,id:string):ShellState {const areas=contentAreas(state);if(areas.length<2||!areas.includes(id))return state;const ids=areas.filter(value=>value!==id);return withAreas(state,ids,contentFocus(state)===id?ids[0]:contentFocus(state))}
export function mergeContent(state:ShellState):ShellState {
  if(!state.split)return state
  return withAreas(state,[contentFocus(state)!],contentFocus(state))
}
export function reorderRoute(state:ShellState,id:string,before:string):ShellState {
  const domain=state.bottom.ids.includes(id)?'bottom':'content',p=state[domain]
  if(id===before||!p.ids.includes(id)||!p.ids.includes(before))return state
  const ids=p.ids.filter(value=>value!==id);ids.splice(ids.indexOf(before),0,id)
  return {...state,[domain]:{...p,ids}}
}
