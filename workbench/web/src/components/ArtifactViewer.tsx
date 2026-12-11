import {useEffect,useRef,useState} from 'react'
import {MoreHorizontal} from 'lucide-react'
import {ActionMenu,type MenuAction} from './InteractionSurface'
import type {PresentationTools} from './PresentationToolbar'
import {GlobalWorkerOptions} from 'pdfjs-dist'
import pdfWorker from 'pdfjs-dist/build/pdf.worker.min.mjs?url'
import {devApi,devBody,type DevScope} from '../lib/developer'
import {ArtifactSharedSession} from './ArtifactSharedSession'
import {ArtifactHistory} from './ArtifactHistory'
import {OfficePreview} from './OfficePreview'
import {LatexProject} from './LatexProject'
import {OfficeStructureView,type OfficeStructure,type StyleEdit,type RunStyle} from './OfficeStructure'
import {SpreadsheetGrid,csvSource,cellAddress,type SpreadsheetSheet} from './SpreadsheetGrid'
import {artifactDraftData,restoreArtifactDraft,useArtifactDraft,type ArtifactDraftData} from '../lib/artifact-drafts'
import './ArtifactViewer.css'
import {PdfArtifactPreview} from './PdfArtifactPreview'
import {NotebookArtifactPreview,type NotebookCell} from './NotebookArtifactPreview'
import {referenceArtifact} from '../lib/artifactReference'
import {HtmlArtifactPreview,isHtmlFile,type HtmlWorkspaceTools} from './HtmlArtifactPreview'
GlobalWorkerOptions.workerSrc=pdfWorker
export type ArtifactPart={id:string;label:string;text:string}
export type Artifact={kind:string;name:string;path?:string;root?:string;version:string;mime_type:string;format?:string;size:number;editable:boolean;notice?:string;data?:string;content?:string;parts:ArtifactPart[];rows?:string[][];sheets?:SpreadsheetSheet[];structure?:OfficeStructure;style_edits?:StyleEdit[];cells?:NotebookCell[];outputs_truncated?:boolean;sections?:{id:string;label:string;start:number;end:number}[]}
export const artifactPath=(path:string)=>/\.(pdf|docx|pptx|xlsx|csv|tsv|ipynb|tex|html|htm)$/i.test(path)
function decoded(base64:string){return Uint8Array.from(atob(base64),c=>c.charCodeAt(0))}
function download(artifact:Artifact){if(!artifact.data)return;const url=URL.createObjectURL(new Blob([decoded(artifact.data)],{type:artifact.mime_type}));const a=document.createElement('a');a.href=url;a.download=artifact.name;a.click();setTimeout(()=>URL.revokeObjectURL(url),1000)}
export const PdfPreview=PdfArtifactPreview
export function ArtifactContent({artifact,editing=false,onPart,onContent,onCell,onStyle,onOperation,scope,presentationTools,htmlTools}:{artifact:Artifact;presentationTools?:PresentationTools;htmlTools?:HtmlWorkspaceTools;scope?:DevScope;editing?:boolean;onPart?:(id:string,text:string)=>void;onContent?:(text:string)=>void;onCell?:(sheet:string,address:string,input:string)=>void;onStyle?:(id:string,style:RunStyle)=>void;onOperation?:(operation:Record<string,unknown>)=>void}){
 const [section,setSection]=useState(0)
 useEffect(()=>setSection(0),[artifact.path,artifact.name])
 if(artifact.kind==='pdf')return <PdfPreview artifact={artifact} scope={scope}/>
 if(artifact.kind==='notebook')return <NotebookArtifactPreview artifact={artifact} scope={scope} editing={editing} onPart={onPart}/>
 if(artifact.kind==='html')return <><HtmlArtifactPreview artifact={artifact} scope={scope} source={artifact.content||''} workspace={htmlTools}/>{editing&&!htmlTools?<label className="artifact-source">HTML源码<textarea aria-label="编辑产物正文" value={artifact.content||''} onChange={e=>onContent?.(e.target.value)}/></label>:null}</>
 if(artifact.structure)return <OfficeStructureView presentationTools={presentationTools} onReference={scope?(anchor,image)=>referenceArtifact(scope,artifact,anchor,image):undefined} structure={artifact.structure} format={artifact.format} parts={artifact.parts} edits={artifact.style_edits||[]} editing={editing} onPart={onPart} onStyle={onStyle} onOperation={onOperation}/>
 if(artifact.sheets)return <><SpreadsheetGrid onReference={scope?anchor=>referenceArtifact(scope,artifact,anchor):undefined} sheets={artifact.sheets} editing={editing} onOperation={artifact.format==='xlsx'?onOperation:undefined} onCell={(sheet,address,input)=>onCell?.(sheet,address,input)}/>{artifact.content!==undefined&&editing?<details><summary>编辑原始分隔文本</summary><textarea aria-label="编辑产物正文" value={artifact.content} onChange={event=>onContent?.(event.target.value)}/></details>:null}</>
 const selected=artifact.sections?.[Math.min(section,(artifact.sections?.length||1)-1)]
 const parts=selected?artifact.parts.slice(selected.start,selected.end):artifact.parts
 return <div className="artifact-content">{artifact.sections&&artifact.sections.length>1?<nav className="artifact-sections" aria-label="文档章节">{artifact.sections.map((s,n)=><button className={n===section?'selected':''} key={s.id} onClick={()=>setSection(n)}>{s.label}</button>)}</nav>:null}
  {artifact.rows?<div className="artifact-table-scroll"><table aria-label="表格预览"><tbody>{artifact.rows.slice(0,5000).map((row,n)=><tr key={n}><th scope="row">{n+1}</th>{row.map((cell,col)=><td key={col}>{cell}</td>)}</tr>)}</tbody></table></div>:null}
  {artifact.content!==undefined?<label className="artifact-source"><span>{artifact.kind==='latex'?'LaTeX源文件':editing?'表格源文本（保存后更新预览）':'源文本'}</span>{editing?<textarea aria-label="编辑产物正文" value={artifact.content} onChange={e=>onContent?.(e.target.value)} spellCheck={false}/>:!artifact.rows?<pre>{artifact.content}</pre>:null}</label>:null}
  {parts.length?<div className={`artifact-parts artifact-parts--${artifact.kind}`}>{parts.map(part=><label key={part.id}><span>{part.label}</span>{editing?<textarea aria-label={`编辑 ${part.label}`} value={part.text} onChange={e=>onPart?.(part.id,e.target.value)}/>:<pre>{part.text}</pre>}</label>)}</div>:null}
 </div>
}
export function SnapshotArtifact({artifact}:{artifact:Artifact}){return <section className="artifact-viewer artifact-viewer--snapshot"><p className="artifact-notice">{artifact.notice}</p><button onClick={()=>download(artifact)}>下载原始快照</button><ArtifactContent artifact={artifact}/></section>}
export function ArtifactViewer({scope,path,disabled,onDirty,onReference,previewActions=[],previewTree}:{scope:DevScope;previewActions?:MenuAction[];previewTree?:HtmlWorkspaceTools['tree'];path:string;disabled:boolean;onDirty:(dirty:boolean,path:string)=>void;onReference:(path:string)=>void}){
 const [artifact,setArtifact]=useState<Artifact|null>(null),[saved,setSaved]=useState(''),[error,setError]=useState(''),[notice,setNotice]=useState(''),[busy,setBusy]=useState(false),[editing,setEditing]=useState(false),[target,setTarget]=useState(''),[sharedActive,setSharedActive]=useState(false),[sharedDirty,setSharedDirty]=useState(false)
 const personal=useArtifactDraft(scope,path),[sourceVersion,setSourceVersion]=useState('')
 const cache=`nexus:artifact-draft:${JSON.stringify([scope.projectId,scope.threadId,path])}`
 const alive=useRef(true),currentView=useRef({cache});if(currentView.current.cache!==cache)currentView.current={cache};const view=currentView.current,artifactOwner=useRef(view),visible=()=>alive.current&&currentView.current===view
 const editableData=(a:Artifact)=>JSON.stringify(artifactDraftData(a))
 const artifactRef=useRef(artifact);artifactRef.current=artifact
 const dirty=artifactOwner.current===view&&artifact!==null&&editableData(artifact)!==saved
 const sourceDirty=dirty||personal.data!==null||personal.pending
 const recoveryConflict=!!personal.data&&(personal.conflict||personal.legacy||personal.sourceChanged||personal.data.version!==sourceVersion||personal.root!==artifact?.root)
 useEffect(()=>{if(!personal.pending&&!personal.conflict&&!personal.legacy)return;const guard=(event:BeforeUnloadEvent)=>{event.preventDefault();event.returnValue=''};window.addEventListener('beforeunload',guard);return()=>window.removeEventListener('beforeunload',guard)},[personal.pending,personal.conflict,personal.legacy])
 useEffect(()=>{alive.current=true;return()=>{alive.current=false}},[])
 useEffect(()=>{if(artifactOwner.current!==view)return;onDirty(sourceDirty||sharedDirty,path);if(artifact&&!busy&&personal.ready&&!recoveryConflict&&(dirty||personal.data))personal.set(artifactDraftData(artifact))},[dirty,sourceDirty,sharedDirty,artifact,cache,onDirty,path,busy,personal.ready,personal.data,recoveryConflict])
 useEffect(()=>()=>onDirty(false,path),[onDirty,path])
 async function readArtifact(valid=visible){const result:Artifact=await devApi(scope,'artifacts',undefined,{path});await personal.start().catch(()=>{});if(!valid())return;setSourceVersion(result.version);setSaved(editableData(result));artifactOwner.current=view;const draft=personal.data;if(draft&&personal.ready&&!personal.conflict&&!personal.legacy&&!personal.sourceChanged&&draft.version===result.version&&personal.root===result.root){setArtifact(restoreArtifactDraft(result,draft));setEditing(true)}else setArtifact(result);setTarget(path+'.md')}
 useEffect(()=>{let active=true;setArtifact(null);setBusy(false);setError('');setNotice('');setEditing(false);void readArtifact(()=>active&&visible()).catch(e=>{if(active&&visible())setError(String(e))});return()=>{active=false}},[scope.projectId,scope.threadId,path])
 async function save(){if(!artifact||busy||disabled||sharedActive||!personal.ready||recoveryConflict)return;const before=artifact;setBusy(true);setError('');let fileSaved=false;try{if(dirty)personal.set(artifactDraftData(before));await personal.flush();const snapshot=personal.data;if(!dirty){await personal.clear(snapshot);if(visible())setNotice('个人草稿已与文件一致并清理');return}const result=await devApi(scope,'artifacts',{...devBody(scope,{path,root:before.root,version:before.version,content:before.content,parts:before.parts,style_edits:before.style_edits}),method:'PUT'});fileSaved=true;if(visible()){setSourceVersion(result.version);setSaved(editableData(result));const current=artifactRef.current,unchanged=current===before,next=unchanged?result:current?{...result,content:current.content,parts:current.parts,sheets:current.sheets,style_edits:current.style_edits}:result;setArtifact(next);if(unchanged)await personal.clear(snapshot);else personal.set(artifactDraftData(next));setNotice('产物已保存')}}catch(e){if(visible())setError((fileSaved?'文件已保存，但个人草稿回执未清理；请核对其他窗口。':'')+String(e))}finally{if(visible())setBusy(false)}}
 function downloadDraft(data:ArtifactDraftData|null=personal.data){const candidate=data||(artifact?artifactDraftData(artifact):null);if(!candidate)return;const file=new Blob([JSON.stringify({path,root:personal.root,data:candidate},null,2)],{type:'application/json'}),url=URL.createObjectURL(file),a=document.createElement('a');a.href=url;a.download=(artifact?.name||path.split('/').at(-1)||'artifact')+'.draft.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000)}
 async function adoptDraft(){if(!window.confirm('将先下载本窗口草稿副本，再采用服务器当前草稿。不会覆盖其他窗口版本。继续？'))return;downloadDraft();setBusy(true);setError('');try{await personal.adoptServer();await readArtifact()}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function discardDraft(){if(!window.confirm('明确丢弃当前个人产物草稿？只清除草稿，不写项目源文件。'))return;setBusy(true);setError('');try{await personal.clear(personal.data);await readArtifact();if(visible())setNotice('个人草稿已丢弃，项目文件未改动')}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function recoverCandidate(key:string){const choice=personal.recoveryChoices.find(c=>c.key===key);if(!choice||!window.confirm('恢复目录 '+choice.backup.root+'、版本 '+choice.backup.data.version.slice(0,12)+' 的窗口草稿？会先下载副本；不会自动覆盖服务器草稿。'))return;downloadDraft(choice.backup.data);setBusy(true);setError('');try{await personal.chooseRecovery(key);await readArtifact()}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function discardCandidate(key:string){if(!window.confirm('明确丢弃这个窗口恢复副本？服务器草稿及源文件不会改变。'))return;setBusy(true);setError('');try{await personal.discardRecovery(key);if(!personal.recoveryChoices.length)await readArtifact()}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function discardLegacyDraft(){if(!window.confirm('明确下载并丢弃旧窗口草稿？服务器草稿与源文件不会被覆盖。'))return;downloadDraft();setBusy(true);setError('');try{await personal.discardLegacy();await readArtifact()}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function migrateDraft(){if(!window.confirm('确认旧窗口草稿属于当前项目、路径 '+path+' 和目录 '+personal.root+'？迁移只保存草稿，不写源文件。'))return;setBusy(true);setError('');try{await personal.migrateLegacy();await readArtifact()}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 function editCell(sheetId:string,address:string,input:string){setArtifact(current=>{if(!current?.sheets)return current;const sheets=current.sheets.map(sheet=>{if(sheet.id!==sheetId)return sheet;const match=/^([A-Z]+)([0-9]+)$/.exec(address);if(!match)return sheet;let column=0;for(const char of match[1])column=column*26+char.charCodeAt(0)-64;const row=Number(match[2]);const cell={address,row,column,input,display:input.startsWith('=')?'待计算':input,value:input,formula:input.startsWith('='),error:null};return {...sheet,cells:sheet.cells.some(value=>value.address===address)?sheet.cells.map(value=>value.address===address?{...value,...cell}:value):[...sheet.cells,cell],row_count:Math.max(sheet.row_count,row),column_count:Math.max(sheet.column_count,column)}});if(current.format==='xlsx'){const id=sheetId+'#'+address;return {...current,sheets,parts:current.parts.some(part=>part.id===id)?current.parts.map(part=>part.id===id?{...part,text:input}:part):[...current.parts,{id,label:address,text:input}]}}const sheet=sheets[0],rows=Array.from({length:sheet.row_count},(_,row)=>Array.from({length:sheet.column_count},(_,column)=>sheet.cells.find(cell=>cell.address===cellAddress(row+1,column+1))?.input||''));return {...current,sheets,rows,content:csvSource(rows,current.format==='tsv'?'\t':',')}})}
 async function operation(value:Record<string,unknown>){if(!artifact||busy||disabled||sharedActive)return;if(sourceDirty){setError('请先保存当前文字/格式草稿，再执行立即保存的结构操作。');return}setBusy(true);setError('');setNotice('');try{const result=await devApi(scope,'artifacts',{...devBody(scope,{path,root:artifact.root,version:artifact.version,parts:[],operations:[value]}),method:'PUT'});if(visible()){sessionStorage.removeItem(cache);setSourceVersion(result.version);setArtifact(result);setSaved(editableData(result));setNotice('结构修改已保存，可在版本历史恢复。')}}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function calculate(){if(!artifact||busy)return;const before=artifact;setBusy(true);setError('');try{const result=await devApi(scope,'artifacts/calculate',devBody(scope,{path,root:artifact.root,version:artifact.version,content:artifact.content,parts:artifact.parts}));if(visible()){setArtifact(current=>current===before?result:current);setNotice('草稿公式已计算；保存后写入文件。')}}catch(error){if(visible())setError(String(error))}finally{if(visible())setBusy(false)}}
 async function reload(){if(sourceDirty&&!window.confirm('重新读取会替换当前产物草稿，继续？'))return;setBusy(true);setError('');try{const result:Artifact=await devApi(scope,'artifacts',undefined,{path});if(!visible())return;if(sourceDirty)await personal.clear(personal.data);if(!visible())return;await personal.start();if(!visible())return;setSourceVersion(result.version);setSaved(editableData(result));setArtifact(personal.data&&!personal.sourceChanged&&personal.data.version===result.version?restoreArtifactDraft(result,personal.data):result)}catch(e){if(visible())setError(String(e))}finally{if(visible())setBusy(false)}}
 async function exportText(){if(!artifact)return;setBusy(true);setError('');try{await devApi(scope,'artifacts/export',devBody(scope,{root:artifact.root,path,version:artifact.version,target}));if(visible())setNotice(`已导出 ${target}`)}catch(e){if(visible())setError(String(e))}finally{if(visible())setBusy(false)}}
 const workbook=artifact?.format==='xlsx'
 const docx=artifact?.format==='docx'
 const slides=artifact?.format==='pptx'&&!!artifact.structure?.sections.length
 const html=artifact?.kind==='html'
 const focused=workbook||docx||slides||html
 const editDisabled=busy||disabled||sharedActive||!artifact?.editable||!personal.ready||recoveryConflict
 const saveDisabled=!sourceDirty||busy||disabled||sharedActive||!personal.ready||recoveryConflict
 const [toolsOpen,setToolsOpen]=useState(false)
 const editButton=<button disabled={editDisabled} onClick={()=>setEditing(value=>!value)}>{editing?'预览':'编辑文字'}</button>
 const calculateButton=<button disabled={busy||disabled||sharedActive} onClick={()=>void calculate()}>计算公式</button>
 const saveButton=<button disabled={saveDisabled} onClick={()=>void save()}>保存</button>
 const previewFileActions=[
  {id:'reference',label:'引用文件到提问',onSelect:()=>onReference(path)},
  {id:'reload',label:'重新读取',disabled:busy||sharedActive,onSelect:()=>void reload()},
  {id:'tools',label:toolsOpen?'收起高级操作':'显示高级操作',onSelect:()=>setToolsOpen(value=>!value)}
 ]
 const updateContent=(content:string)=>setArtifact(current=>current?{...current,content}:current)
 const htmlTools:HtmlWorkspaceTools|undefined=html&&artifact?{
  actions:[
   ...(!editing?[{id:'edit',label:'编辑文字',disabled:editDisabled,onSelect:()=>setEditing(true)}]:[]),
   {id:'download',label:'下载原文件',disabled:!artifact.data,onSelect:()=>download({...artifact,name:path.split('/').at(-1)||artifact.name})},
   ...previewFileActions,
   ...previewActions
  ],
  editing:editing&&!sharedActive&&!recoveryConflict,
  editDisabled,
  stopEditing:()=>setEditing(false),
  onContent:updateContent,
  save:editing||sourceDirty?{disabled:saveDisabled,run:()=>void save()}:undefined,
  tree:previewTree
 }:undefined
 const presentationTools:PresentationTools|undefined=slides&&artifact?{
  disabled:editDisabled,
  structureDisabled:editDisabled||sourceDirty,
  toggleEditing:()=>setEditing(value=>!value),
  save:editing||sourceDirty?{disabled:saveDisabled,run:()=>void save()}:undefined,
  download:artifact.data?()=>download(artifact):undefined,
  actions:[
   ...previewFileActions,
   ...previewActions
  ]
 }:undefined
 const extraTools=artifact?<>{['docx','pptx','xlsx'].includes(artifact.format||'')?<OfficePreview scope={scope} path={path} version={artifact.version} root={artifact.root} dirty={sourceDirty||!personal.ready} disabled={disabled}/>:null}{artifact.kind==='latex'?<LatexProject scope={scope} path={path} version={artifact.version} dirty={sourceDirty||!personal.ready} disabled={disabled}/>:null}<ArtifactSharedSession scope={scope} path={path} artifact={artifact} dirty={sourceDirty||!personal.ready} disabled={disabled||busy} onActive={setSharedActive} onDirty={setSharedDirty} onSaved={value=>{if(visible()){sessionStorage.removeItem(cache);setSourceVersion(value.version);setArtifact(value);setSaved(editableData(value));setNotice('共享版本已保存')}}}/><ArtifactHistory scope={scope} path={path} artifact={artifact} dirty={sourceDirty||!personal.ready} disabled={disabled||busy||sharedActive} onRestore={value=>{if(visible()){sessionStorage.removeItem(cache);setSourceVersion(value.version);setArtifact(value);setSaved(editableData(value));setNotice('已恢复本机版本')}}}/><form className="artifact-export" onSubmit={e=>{e.preventDefault();void exportText()}}><label>导出提取文本<input aria-label="产物导出路径" value={target} onChange={e=>setTarget(e.target.value)}/></label><button disabled={disabled||busy||dirty||!target}>导出到项目</button>{dirty?<small>先保存产物再导出，或下载当前文字草稿。</small>:null}{sourceDirty?<button type="button" onClick={()=>downloadDraft()}>下载文字草稿</button>:null}</form></>:null
 return <section className={`artifact-viewer${focused?' artifact-viewer--focused':''}`} aria-label="富产物查看器">
  {slides||html?null:focused&&artifact?<div className="dev-toolbar artifact-preview-toolbar">
   {sourceDirty?<small>未写入文件</small>:null}
   {editing?editButton:null}
   {workbook&&editing?calculateButton:null}
   {editing||sourceDirty?saveButton:null}
   <ActionMenu className="artifact-preview-menu" label="产物操作" actions={[
    ...((workbook||docx)&&!editing?[{id:'edit',label:'编辑文字',disabled:editDisabled,onSelect:()=>setEditing(true)}]:[]),
    {id:'reference',label:'引用到提问',onSelect:()=>onReference(path)},
    {id:'download',label:'下载原文件',disabled:!artifact.data,onSelect:()=>download(artifact)},
    {id:'reload',label:'重新读取',disabled:busy||sharedActive,onSelect:()=>void reload()},
    {id:'tools',label:toolsOpen?'收起高级操作':'显示高级操作',onSelect:()=>setToolsOpen(value=>!value)}
   ]}><MoreHorizontal size={17}/></ActionMenu>
  </div>:<div className="dev-toolbar"><strong>{path}</strong>{artifact?<><small>{sourceDirty?'个人草稿（尚未写入文件）':'已保存'} · {artifact.size}字节</small>{editButton}{artifact.sheets?calculateButton:null}{saveButton}<button disabled={busy||sharedActive} onClick={()=>void reload()}>重新读取</button><button disabled={!artifact.data} onClick={()=>download(artifact)}>下载原文件</button><button onClick={()=>onReference(path)}>引用到提问</button></>:null}</div>}
  {!slides&&!html&&(/\.pptx$/i.test(path)||isHtmlFile(path))&&previewActions.length?<ActionMenu label="文件操作" actions={previewActions}><MoreHorizontal size={17}/></ActionMenu>:null}
  {!focused||editing||sourceDirty||!personal.ready?<small role="status" aria-label="产物草稿状态">{personal.status}</small>:null}{personal.error?<p role="alert">{personal.error}</p>:null}{!personal.ready&&!personal.legacy?<button disabled={busy} onClick={()=>void personal.start(true).then(()=>readArtifact()).catch(e=>setError(String(e)))}>重试产物草稿连接</button>:null}{personal.recoveryChoices.length?<section aria-label="窗口恢复草稿候选"><p>多个窗口的未落盘副本均已保留，请逐个核对。</p>{personal.recoveryChoices.map((choice,index)=><div key={choice.key}><small>{index+1} · {choice.backup.root} · {choice.backup.data.version.slice(0,12)}</small><button disabled={busy} onClick={()=>downloadDraft(choice.backup.data)}>下载恢复副本 {index+1}</button><button disabled={busy} onClick={()=>void recoverCandidate(choice.key)}>恢复窗口草稿 {index+1}</button><button disabled={busy} onClick={()=>void discardCandidate(choice.key)}>丢弃恢复副本 {index+1}</button></div>)}</section>:null}{personal.data?<div className="artifact-controls"><button disabled={busy} onClick={()=>downloadDraft()}>下载个人草稿副本</button>{personal.legacy?<><button disabled={busy} onClick={()=>void migrateDraft()}>核对并迁移旧窗口草稿</button><button disabled={busy} onClick={()=>void discardLegacyDraft()}>下载并丢弃旧窗口草稿</button></>:personal.conflict?<button disabled={busy} onClick={()=>void adoptDraft()}>下载本地副本并采用服务器草稿</button>:<button disabled={busy||!personal.ready} onClick={()=>void discardDraft()}>丢弃个人草稿</button>}</div>:null}{recoveryConflict?<div role="alert">草稿来源版本、目录或其他窗口状态已变化。草稿仍保留；先下载核对，当前文件不会被自动覆盖。{personal.data?<details><summary>查看保留的草稿数据</summary><pre>{JSON.stringify(personal.data,null,2)}</pre></details>:null}</div>:null}
  {artifact?<>{!focused?<p className="artifact-notice">{artifact.notice}</p>:null}
   <fieldset className="artifact-content-fieldset" disabled={!html&&(busy||editing&&(disabled||recoveryConflict))}><ArtifactContent artifact={artifact} scope={scope} presentationTools={presentationTools} htmlTools={htmlTools} editing={editing&&!sharedActive&&!recoveryConflict} onOperation={value=>void operation(value)} onCell={editCell} onStyle={(id,style)=>setArtifact(current=>current?{...current,style_edits:[...(current.style_edits||[]).filter(edit=>edit.id!==id),{id,style}]}:current)} onPart={(id,text)=>setArtifact(a=>a?{...a,parts:a.parts.map(p=>p.id===id?{...p,text}:p)}:a)} onContent={updateContent}/></fieldset>
   {focused?<div className="artifact-preview-tools" hidden={!toolsOpen}>
    <p className="artifact-notice">{artifact.notice}</p>{extraTools}
   </div>:extraTools}
  </>:!error?<p>正在读取产物…</p>:null}{error?<p role="alert" className="dev-error">{error}</p>:null}{notice?<p role="status">{notice}</p>:null}</section>
}
