import {useEffect,useMemo,useSyncExternalStore} from 'react'
import {devApi,devBody,type DevScope} from './developer'
import {registerDraftFlusher} from './drafts'
import type {Artifact,ArtifactPart} from '../components/ArtifactViewer'
import type {StyleEdit} from '../components/OfficeStructure'
import type {SpreadsheetCell,SpreadsheetSheet} from '../components/SpreadsheetGrid'

type DraftSheet=Pick<SpreadsheetSheet,'id'|'name'|'row_count'|'column_count'>&{cells:Pick<SpreadsheetCell,'address'|'row'|'column'|'input'>[]}
export type ArtifactDraftData={version:string;content?:string;parts:ArtifactPart[];sheets?:DraftSheet[];style_edits?:StyleEdit[]}
type DraftRecord={root:string;path:string;revision:string|null;data:ArtifactDraftData|null;dirty:boolean;source_changed?:boolean;current_source_version?:string|null}
type Backup={root:string;revision:string|null;data:ArtifactDraftData;scope:DevScope;path:string;actor:string}
type RecoveryChoice={key:string;backup:Backup;raw:string}
const PREFIX='nexus:artifact-durable:'
const controllers=new Map<string,ArtifactDraftController>()
export function artifactDraftData(a:Artifact):ArtifactDraftData {
 return {version:a.version,...(a.content!==undefined?{content:a.content}:{}),parts:a.parts.map(({id,label,text})=>({id,label,text})),...(a.sheets?{sheets:a.sheets.map(({id,name,row_count,column_count,cells})=>({id,name,row_count,column_count,cells:cells.map(({address,row,column,input})=>({address,row,column,input}))}))}:{}),...(a.style_edits?{style_edits:a.style_edits}:{})}
}
function validData(data:any):data is ArtifactDraftData {
 return !!data&&typeof data.version==='string'&&/^[a-f0-9]{64}$/.test(data.version)&&Array.isArray(data.parts)&&data.parts.every((p:any)=>typeof p.id==='string'&&typeof p.label==='string'&&typeof p.text==='string')&&(data.content===undefined||typeof data.content==='string')&&(data.sheets===undefined||Array.isArray(data.sheets)&&data.sheets.every((s:any)=>typeof s.id==='string'&&typeof s.name==='string'&&Array.isArray(s.cells)&&s.cells.every((c:any)=>typeof c.address==='string'&&typeof c.input==='string')))&&(data.style_edits===undefined||Array.isArray(data.style_edits))
}
export function restoreArtifactDraft(a:Artifact,d:ArtifactDraftData):Artifact {
 return {...a,version:d.version,content:d.content,parts:d.parts,style_edits:d.style_edits,...(d.sheets?{sheets:d.sheets.map(s=>{const prior=a.sheets?.find(v=>v.id===s.id);return {...prior,...s,cells:s.cells.map(c=>({...prior?.cells.find(v=>v.address===c.address),...c,display:c.input.startsWith('=')?'待计算':c.input,value:c.input,formula:c.input.startsWith('='),error:null}))}})}:{})}
}
function logicalKey(scope:DevScope,path:string){return JSON.stringify([scope.projectId,scope.threadId,path])}
function windowActor(){let id=sessionStorage.getItem('nexus:artifact-draft-window');if(!id||!/^[-a-f0-9]{36}$/.test(id)){id=crypto.randomUUID();sessionStorage.setItem('nexus:artifact-draft-window',id)}return id}
function backupKey(scope:DevScope,path:string,actor:string){return PREFIX+JSON.stringify([scope.projectId,scope.threadId,path,actor])}
function readBackup(key:string):RecoveryChoice|null{try{const raw=localStorage.getItem(key);if(!raw)return null;const backup=JSON.parse(raw) as Backup;if(backup?.scope&&typeof backup.path==='string'&&typeof backup.actor==='string'&&key===backupKey(backup.scope,backup.path,backup.actor)&&validData(backup.data))return {key,backup,raw}}catch{}return null}
function ordered(value:unknown){return JSON.stringify(value,(_key,v)=>v&&typeof v==='object'&&!Array.isArray(v)?Object.fromEntries(Object.keys(v).sort().map(key=>[key,v[key]])):v)}
function same(a:unknown,b:unknown){return ordered(a)===ordered(b)}
export class ArtifactDraftController {
 root='';revision:string|null=null;data:ArtifactDraftData|null=null;recoveryChoices:RecoveryChoice[]=[];ready=false;pending=false;conflict=false;legacy=false;sourceChanged=false;error='';status='正在读取产物草稿…'
 private sequence=0;private listeners=new Set<()=>void>();private timer:ReturnType<typeof setTimeout>|undefined;private flight:Promise<void>|null=null;private loading:Promise<void>|null=null;private generation=0;private mutation=0
 readonly key:string;readonly logical:string;readonly legacyKey:string;readonly actor:string;private recoverySource:RecoveryChoice|null=null
 constructor(readonly scope:DevScope,readonly path:string,private api=devApi){
  this.actor=windowActor();this.logical=logicalKey(scope,path);this.key=backupKey(scope,path,this.actor);this.legacyKey=`nexus:artifact-draft:${JSON.stringify([scope.projectId,scope.threadId,path])}`
  try{const own=readBackup(this.key),others=Array.from({length:localStorage.length},(_,i)=>localStorage.key(i)).filter((k):k is string=>!!k&&k.startsWith(PREFIX)).map(readBackup).filter((c):c is RecoveryChoice=>!!c&&logicalKey(c.backup.scope,c.backup.path)===this.logical),choices=own?[own]:others;
   if(choices.length>1&&!choices.every(c=>same(c.backup.data,choices[0].backup.data)&&c.backup.root===choices[0].backup.root&&c.backup.revision===choices[0].backup.revision)){this.recoveryChoices=choices;this.pending=true;this.conflict=true;this.error='发现多个窗口恢复草稿，请明确选择或下载保留'}
   else if(choices.length){const c=choices[0];this.recoverySource=c;this.root=c.backup.root;this.revision=c.backup.revision;this.data=c.backup.data;this.pending=true}
   else {const legacy=JSON.parse(sessionStorage.getItem(this.legacyKey)||'null');if(validData(legacy)){this.data=artifactDraftData(legacy as Artifact);this.pending=true;this.legacy=true}}
  }catch{this.error='产物草稿缓存损坏，未替换服务器草稿'}
 }
 private clearCache(){localStorage.removeItem(this.key);if(this.recoverySource&&localStorage.getItem(this.recoverySource.key)===this.recoverySource.raw)localStorage.removeItem(this.recoverySource.key);this.recoverySource=null}
 async chooseRecovery(key:string){const choice=this.recoveryChoices.find(c=>c.key===key);if(!choice)throw Error('恢复候选已变化');this.recoverySource=choice;this.root=choice.backup.root;this.revision=choice.backup.revision;this.data=choice.backup.data;this.recoveryChoices=[];this.pending=true;this.conflict=false;this.cache();await this.start(true)}
 async discardRecovery(key:string){const choice=this.recoveryChoices.find(c=>c.key===key);if(!choice)throw Error('恢复候选已变化');if(localStorage.getItem(key)!==choice.raw)throw Error('恢复候选已被其他窗口更新，未丢弃');localStorage.removeItem(key);this.recoveryChoices=this.recoveryChoices.filter(c=>c.key!==key);this.changed();if(!this.recoveryChoices.length){this.pending=false;this.conflict=false;await this.start(true)}}

 subscribe=(fn:()=>void)=>{this.listeners.add(fn);return()=>this.listeners.delete(fn)}
 mounted=()=>this.listeners.size>0
 snapshot=()=>this.sequence
 private changed(){this.sequence++;for(const fn of this.listeners)fn()}
 private record(value:any):DraftRecord {
  if(!value||typeof value.root!=='string'||value.path!==this.path||(value.revision!==null&&typeof value.revision!=='string')||value.data!==null&&!validData(value.data))throw Error('产物草稿存储响应无效')
  return value
 }
 private cache(){if(!this.data)return;const b:Backup={root:this.root,revision:this.revision,data:this.data,scope:this.scope,path:this.path,actor:this.actor};localStorage.setItem(this.key,JSON.stringify(b))}
 async start(force=false):Promise<void>{
  if(this.loading&&!force)return this.loading
  const generation=++this.generation
  const load=async()=>{try{
   if(this.flight)await this.flight
   const mutation=this.mutation
   const value=this.record(await this.api(this.scope,'drafts/artifact/file',undefined,{path:this.path}))
   if(generation!==this.generation)return
   if(mutation!==this.mutation){if(!this.ready)await this.start(true);return}
   if(this.recoveryChoices.length){this.root=value.root;this.ready=false;this.conflict=true;throw Error('发现多个窗口恢复草稿，请先明确选择或下载保留')}
   if(this.legacy){this.root=value.root;this.revision=value.revision;this.sourceChanged=!!value.source_changed;this.ready=false;this.conflict=true;throw Error('发现旧窗口产物草稿，请核对当前目录后明确迁移或下载保留')}
   if(this.pending&&this.root&&this.root!==value.root){this.ready=false;this.conflict=true;throw Error('工作目录已变化，原窗口草稿已保留；禁止复制到新目录')}
   this.root=value.root
   if(this.pending&&this.revision!==value.revision&&value.data!==null&&!same(this.data,value.data)){this.ready=false;this.conflict=true;throw Error('其他窗口已保存不同草稿，请下载本地副本并明确选择服务器版本')}
   this.revision=value.revision;this.sourceChanged=!!value.source_changed;this.ready=true;this.conflict=false;this.error=''
   if(!this.pending||same(this.data,value.data)){this.data=value.data;this.pending=false;this.clearCache()}
   this.status=this.pending?'正在保存产物草稿…':this.data?'产物草稿已落盘':'无未保存产物草稿';this.changed()
   if(this.pending)await this.flush()
  }catch(error){if(generation===this.generation){this.error=String(error);this.status='产物草稿未连接／未落盘';this.changed()}throw error}}
  const promise=load();this.loading=promise;try{await promise}finally{if(this.loading===promise)this.loading=null}
 }
 set(data:ArtifactDraftData){
  if(same(this.data,data))return
  this.mutation++;this.data=data;this.pending=true;this.error='';this.status='正在保存产物草稿…'
  try{this.cache()}catch(error){this.error='本地草稿缓存未写入：'+String(error)}
  this.changed();clearTimeout(this.timer);this.timer=setTimeout(()=>void this.flush().catch(()=>{}),250)
 }
 async flush():Promise<void>{
  clearTimeout(this.timer);if(this.flight)await this.flight;if(!this.pending)return
  if(!this.ready||this.conflict||this.legacy)throw Error(this.error||'产物草稿未连接，内容保留在当前窗口')
  const save=async()=>{while(this.pending&&this.data){
   const snapshot=this.data
   try{
    const value=this.record(await this.api(this.scope,'drafts/artifact/file',{...devBody(this.scope,{path:this.path,root:this.root,revision:this.revision,data:snapshot}),method:'PUT'}))
    if(value.root!==this.root||!same(value.data,snapshot))throw Error('产物草稿保存回执与当前目标不符')
    this.mutation++;this.revision=value.revision;this.sourceChanged=!!value.source_changed
    if(this.data===snapshot){this.pending=false;this.clearCache();sessionStorage.removeItem(this.legacyKey)}else this.cache()
    this.status=this.pending?'正在保存产物草稿…':'产物草稿已落盘';this.error='';this.changed()
   }catch(error){this.error=String(error);this.status='产物草稿未落盘';if(this.error.includes('版本冲突')){this.conflict=true;this.ready=false}try{this.cache()}catch{}this.changed();throw error}
  }}
  const promise=save();this.flight=promise;try{await promise}finally{if(this.flight===promise)this.flight=null}
 }
 async clear(expected:ArtifactDraftData|null):Promise<boolean>{
  clearTimeout(this.timer);if(this.flight)await this.flight.catch(()=>{});if(!same(this.data,expected))return false;if(this.data===null)return true
  if(!this.ready||this.conflict)throw Error(this.error||'产物草稿尚未连接')
  try{const value=this.record(await this.api(this.scope,'drafts/artifact/file',{...devBody(this.scope,{path:this.path,root:this.root,revision:this.revision,reviewed:true}),method:'DELETE'}));if(value.root!==this.root||value.data!==null)throw Error('产物草稿清除回执无效');this.mutation++;this.revision=value.revision;this.data=null;this.pending=false;this.sourceChanged=false;this.status='无未保存产物草稿';this.clearCache();sessionStorage.removeItem(this.legacyKey);this.changed();return true}catch(error){this.error=String(error);if(this.error.includes('版本冲突')){this.conflict=true;this.ready=false}this.changed();throw error}
 }
 async adoptServer(){
  // The caller first exports the current local candidate. No automatic CAS
  // retry ever turns another window's draft into an overwrite target.
  if(this.flight)await this.flight.catch(()=>{});++this.generation;const value=this.record(await this.api(this.scope,'drafts/artifact/file',undefined,{path:this.path}));this.mutation++;this.root=value.root;this.revision=value.revision;this.data=value.data;this.pending=false;this.legacy=false;this.conflict=false;this.recoveryChoices=[];this.sourceChanged=!!value.source_changed;this.ready=true;this.error='';this.status=this.data?'产物草稿已落盘':'无未保存产物草稿';this.clearCache();sessionStorage.removeItem(this.legacyKey);this.changed()
 }
 async discardLegacy(){if(!this.legacy)throw Error('旧窗口草稿不存在');++this.generation;this.mutation++;this.legacy=false;this.conflict=false;this.data=null;this.pending=false;this.clearCache();sessionStorage.removeItem(this.legacyKey);this.changed();await this.start(true)}
 async migrateLegacy(){
  if(!this.legacy||!this.data)throw Error('旧窗口草稿不存在')
  const value=this.record(await this.api(this.scope,'drafts/artifact/file',undefined,{path:this.path}))
  if(value.data!==null&&!same(value.data,this.data))throw Error('服务器已有其他草稿，请先下载旧窗口副本再采用服务器草稿')
  this.root=value.root;this.revision=value.revision;this.legacy=false;this.conflict=false;this.ready=true;this.pending=true;this.cache();await this.flush()
 }
}
function controller(scope:DevScope,path:string){const key=logicalKey(scope,path);let value=controllers.get(key);if(!value){value=new ArtifactDraftController(scope,path);controllers.set(key,value)}return value}
registerDraftFlusher('artifact-durable-cache',async()=>{
 for(const key of Array.from({length:localStorage.length},(_,i)=>localStorage.key(i))){if(!key?.startsWith(PREFIX))continue;const c=readBackup(key);if(!c)throw Error('产物草稿缓存范围无效，请保留当前窗口');const backup=c.backup;if(controllers.has(logicalKey(backup.scope,backup.path)))continue;const value=controller(backup.scope,backup.path);await value.start()}
 for(const value of controllers.values())await value.flush()
 for(let i=0;i<sessionStorage.length;i++)if(sessionStorage.key(i)?.startsWith('nexus:artifact-draft:'))throw Error('旧窗口产物草稿尚未迁移，请下载或明确迁移后关闭')
})
export function useArtifactDraft(scope:DevScope,path:string){
 const value=useMemo(()=>controller(scope,path),[scope.projectId,scope.threadId,path]);useSyncExternalStore(value.subscribe,value.snapshot)
 useEffect(()=>{void value.start().catch(()=>{});return()=>{void value.flush().then(()=>{if(!value.pending&&!value.mounted()&&controllers.get(value.logical)===value)controllers.delete(value.logical)}).catch(()=>{})}},[value])
 return value
}
