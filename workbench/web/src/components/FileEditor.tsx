import { useCallback,useContext,useEffect,useLayoutEffect,useRef,useState } from 'react'
import {ChevronDown,ChevronRight,Copy,ExternalLink,FileDiff,FilePlus2,FileSearch as FileSearchIcon,Folders,FolderOpen,MoreHorizontal,RefreshCw,Save,TextSelect,MessageSquarePlus,X} from 'lucide-react'
import { CodeEditor,type EditorStateCache } from './CodeEditor'
import {ArtifactViewer,artifactPath} from './ArtifactViewer'
import {isHtmlFile} from './HtmlArtifactPreview'
import { useDurableDraft } from '../lib/drafts'
import { devApi, devBody, type DevScope } from '../lib/developer'
import type { Project } from './ProjectFiles'
import {ExternalEditorButton} from './ExternalEditor'
import {ArtifactDraftRecovery} from './ArtifactDraftRecovery'
import {ActionMenu,DialogSurface} from './InteractionSurface'
import {FileTree,FileIcon} from './FileTree'
import {MarkdownMessage} from './MarkdownMessage'
import {FileDeliveryContext} from './FileDelivery'
import {FileSearch} from './FileSearch'
import {FilePaneContext} from '../lib/file-pane'
import type {FileEntry} from '../lib/file-tree'
import '../file-panel.css'

type Draft = {path:string;root:string;project_fingerprint?:string;version:string|null;content:string;saved:string;create?:boolean}
type Listing={root:string;project_fingerprint:string;entries:{name:string;path:string;directory:boolean}[];limited?:boolean}
const draftKey=(scope:DevScope)=>`workbench-editor:${scope.projectId}:${scope.threadId||''}`
const emptyEntries:FileEntry[]=[]
const isMarkdown=(path:string)=>/\.(md|markdown)$/i.test(path)
let lastTreeWidth=250
function restore(scope:DevScope):Draft[]{try{return JSON.parse(sessionStorage.getItem(draftKey(scope))||'[]')}catch{return []}}
export function FileEditor({project,threadId,disabled,visible,onReference,onDirty,openRequest,onReview=()=>{}}: {project:Project;threadId:string|null;disabled:boolean;visible:boolean;onReference:(path:string)=>void;onDirty:(dirty:boolean)=>void;openRequest?:{path:string;nonce:number;line?:number;column?:number};onReview?:(path?:string)=>void}) {
  const scope={projectId:project.id,threadId}
  const scopeIdentity=JSON.stringify([project.id,threadId]),scopeOwner=useRef(scopeIdentity);scopeOwner.current=scopeIdentity
  const [markdownSource,setMarkdownSource]=useState<string|null>(null)
  const [markdownTreeVisible,setMarkdownTreeVisible]=useState(false)
  const [htmlTreeVisible,setHtmlTreeVisible]=useState(false)
  const [slidesTreeVisible,setSlidesTreeVisible]=useState(false)
  const [selection,setSelection]=useState({fromLine:1,toLine:1,fromColumn:1,toColumn:1})
  const [artifactTabs,setArtifactTabs]=useState<string[]>([]),[dirtyArtifacts,setDirtyArtifacts]=useState<Set<string>>(()=>new Set()),[externalPath,setExternalPath]=useState<string|null>(null)
  const setArtifactDirty=useCallback((dirty:boolean,path:string)=>{
    setDirtyArtifacts(current=>{
      if(current.has(path)===dirty)return current
      const next=new Set(current)
      if(dirty)next.add(path)
      else next.delete(path)
      return next
    })
  },[])
  const [folder,setFolder]=useState('.'),[listing,setListing]=useState<Listing|null>(null)
  const {value:drafts,setValue:setDrafts,loading:draftLoading,status:draftStatus,reload:reloadDraft}=useDurableDraft<Draft[]>(scope,'editor',()=>restore(scope))
  const [selected,setSelected]=useState<string|null>(()=>restore(scope)[0]?.path||null),[error,setError]=useState(''),[notice,setNotice]=useState(''),[mutating,setBusy]=useState(false),[readBusy,setReadBusy]=useState(false),[refresh,setRefresh]=useState(0)
  const artifact=selected&&artifactTabs.includes(selected)?selected:null
  const artifactDirty=dirtyArtifacts.size>0
  const retainedPaths=useRef(new Set<string>());retainedPaths.current=new Set(drafts.map(d=>d.path))
  const stateCache=useRef<EditorStateCache>({states:new Map(),retain:path=>retainedPaths.current.has(path)})
  useEffect(()=>{for(const path of stateCache.current.states.keys())if(!retainedPaths.current.has(path))stateCache.current.states.delete(path)},[drafts])
  const [tabOrder,setTabOrder]=useState(()=>restore(scope).map(draft=>draft.path))
  const busy=mutating||readBusy
  const [newPath,setNewPath]=useState(''),[creating,setCreating]=useState(false)
  const publish=useContext(FilePaneContext),[preview,setPreview]=useState<string|null>(null),[treeVisible,setTreeVisible]=useState(()=>restore(scope).length?localStorage.getItem('nexus:file-tree-open')!=='false':true),[treeWidth,setTreeWidth]=useState(lastTreeWidth),[searchOpen,setSearchOpen]=useState(false),[externalOpen,setExternalOpen]=useState(false)
  const [reveal,setReveal]=useState<{path:string;line:number;column:number;nonce:number}>(),[navigate,setNavigate]=useState<{path:string;nonce:number}|null>(null)
  const openGeneration=useRef(0)
  const treeDrag=useRef<{pointer:number;x:number;width:number}|null>(null),container=useRef<HTMLElement>(null)
  useEffect(()=>{lastTreeWidth=treeWidth},[treeWidth])
  useEffect(()=>{const node=container.current;if(!node)return;const observer=new ResizeObserver(()=>{if(node.clientWidth>=520)setTreeWidth(value=>Math.min(value,Math.max(200,node.clientWidth*.6)))});observer.observe(node);return()=>observer.disconnect()},[])
  const alive=useRef(true);useEffect(()=>{alive.current=true;return()=>{alive.current=false}},[])
  const dirty=drafts.some(d=>d.content!==d.saved||d.create)||artifactDirty
  useEffect(()=>{try{sessionStorage.setItem(draftKey(scope),JSON.stringify(drafts.filter(d=>d.content!==d.saved||d.create)))}catch{setError('浏览器草稿存储已满；当前编辑仍保留，请及时保存。')}onDirty(dirty)},[drafts,dirty,project.id,threadId,onDirty])
  useEffect(()=>()=>onDirty(false),[onDirty])
  useEffect(()=>{if(!dirty||draftStatus==='草稿已保存')return;const guard=(event:BeforeUnloadEvent)=>{event.preventDefault();event.returnValue=''};window.addEventListener('beforeunload',guard);return()=>window.removeEventListener('beforeunload',guard)},[dirty,draftStatus])
  useEffect(()=>{if(!visible)return;let active=true;setListing(null);setError('');devApi(scope,'files',undefined,{path:'.'}).then(result=>{if(active)setListing(result)}).catch(e=>{if(active)setError(String(e))});return()=>{active=false}},[project.id,threadId,refresh,visible,disabled])
  useEffect(()=>{if(!selected&&drafts.length)setSelected(drafts[0].path)},[drafts,selected])
  const current=drafts.find(d=>d.path===selected)
  const patch=(path:string,update:Partial<Draft>)=>setDrafts(all=>all.map(d=>d.path===path?{...d,...update}:d))
  function addTab(path:string){
    setTabOrder(order=>order.includes(path)?order:[...order,path])
  }
  async function open(path:string,pinned=false,line?:number,column=1) {
    const request=++openGeneration.current
    setExternalPath(path);setError('');setNotice('')
    setMarkdownSource(line?path:null)
    if(line)setReveal({path,line,column,nonce:Date.now()})
    if(pinned&&preview===path)setPreview(null)
    if((container.current?.clientWidth||0)<520){
      if(isMarkdown(path))setMarkdownTreeVisible(false)
      else if(/\.pptx$/i.test(path))setSlidesTreeVisible(false)
      else if(isHtmlFile(path))setHtmlTreeVisible(false)
      else setTreeVisible(false)
    }
    if(drafts.some(d=>d.path===path)){setSelected(path);setReadBusy(false);return}
    if(artifactPath(path)){
      setArtifactTabs(tabs=>tabs.includes(path)?tabs:[...tabs,path])
      addTab(path)
      setSelected(path)
      setReadBusy(false)
      return
    }
    setReadBusy(true)
    try{const file=await devApi(scope,'files',undefined,{path});if(alive.current&&openGeneration.current===request){setDrafts(all=>[...all.filter(d=>d.path!==path&&(d.path!==preview||d.create||d.content!==d.saved)),{...file,saved:file.content}]);addTab(path);setSelected(path);setPreview(pinned?null:path)}}catch(e){if(alive.current&&openGeneration.current===request)setError(String(e))}finally{if(alive.current&&openGeneration.current===request)setReadBusy(false)}
  }
  const openedRequest=useRef<number|undefined>(undefined)
  useEffect(()=>{if(!openRequest||openedRequest.current===openRequest.nonce||artifactDirty||busy)return;openedRequest.current=openRequest.nonce;void open(openRequest.path,false,openRequest.line,openRequest.column)},[openRequest?.nonce,artifactDirty,busy])
  async function save() {
    if(!current||disabled||busy)return
    setBusy(true);setError('');setNotice('')
    const draft={...current}
    try {
      const file=await devApi(scope,'files',{...devBody(scope,draft),method:'PUT'})
      if(alive.current){setDrafts(all=>all.map(d=>d.path===draft.path?{...d,version:file.version,project_fingerprint:file.project_fingerprint,saved:draft.content,create:false}:d));setRefresh(n=>n+1);setNotice('已保存')}
    }catch(e){if(alive.current)setError(String(e))}finally{if(alive.current)setBusy(false)}
  }
  async function reload() {
    if(!current||busy)return
    if((current.content!==current.saved||current.create)&&!window.confirm('重新读取会替换当前草稿，是否继续？'))return
    setBusy(true);setError('')
    try{const file=await devApi(scope,'files',undefined,{path:current.path});if(alive.current)patch(current.path,{...file,saved:file.content,create:false})}catch(e){if(alive.current)setError(String(e))}finally{if(alive.current)setBusy(false)}
  }
  async function referenceSelection(){if(!current||!current.version||current.content!==current.saved){setError('先保存当前文件，再引用选区。');return}setBusy(true);setError('');try{const result=await devApi(scope,'attachments/selection',devBody(scope,{path:current.path,version:current.version,start_line:selection.fromLine,end_line:selection.toLine}));window.dispatchEvent(new CustomEvent('nexus:attachments-added',{detail:{...scope,attachments:result.attachments}}));setNotice('选区快照已加入提问附件')}catch(e){setError(String(e))}finally{setBusy(false)}}
  function selectFile(path:string){
    openGeneration.current++
    setReadBusy(false)
    if(path===selected)return
    setSelected(path)
    setExternalPath(path)
    setError('')
    setNotice('')
  }
  function closeFiles(paths:string[]){
    if(busy)return
    const removed=new Set<string>()
    for(const path of paths){
      if(artifactTabs.includes(path)){
        if(dirtyArtifacts.has(path)&&!window.confirm('关闭产物后文字草稿会保留，继续？'))break
      }else{
        const draft=drafts.find(d=>d.path===path)
        if(!draft)continue
        if((draft.content!==draft.saved||draft.create)&&!window.confirm('关闭 '+path+' 并丢弃未保存草稿？'))break
      }
      removed.add(path)
    }
    if(!removed.size)return
    setArtifactTabs(all=>all.filter(path=>!removed.has(path)))
    setDrafts(all=>all.filter(d=>!removed.has(d.path)))
    setTabOrder(all=>all.filter(path=>!removed.has(path)))
    if(selected&&removed.has(selected)){
      const index=tabs.findIndex(tab=>tab.id===selected)
      const next=[...tabs.slice(index+1),...tabs.slice(0,index).reverse()].find(tab=>!removed.has(tab.id))?.id??null
      setSelected(next)
      setExternalPath(next)
    }
    if(preview&&removed.has(preview))setPreview(null)
  }
  function pinFile(path:string){setPreview(value=>value===path?null:value)}
  function reorderFiles(from:string,to:string){const ordered=tabs.map(tab=>tab.id),index=ordered.indexOf(from);if(index<0||from===to||!ordered.includes(to))return;ordered.splice(index,1);ordered.splice(ordered.indexOf(to),0,from);setTabOrder(ordered)}
  const paneCallbacks=useRef({select:selectFile,close:closeFiles,pin:pinFile,reorder:reorderFiles});paneCallbacks.current={select:selectFile,close:closeFiles,pin:pinFile,reorder:reorderFiles}
  const tabs=[
    ...artifactTabs.map(path=>({id:path,title:path.split('/').pop()||path,dirty:dirtyArtifacts.has(path),preview:false})),
    ...drafts.map(d=>({id:d.path,title:d.path.split('/').pop()||d.path,dirty:d.create===true||d.content!==d.saved,preview:d.path===preview}))
  ].sort((a,b)=>(tabOrder.indexOf(a.id)<0?1e6:tabOrder.indexOf(a.id))-(tabOrder.indexOf(b.id)<0?1e6:tabOrder.indexOf(b.id)))
  const paneSnapshot=JSON.stringify({tabs,active:selected,busy})
  useLayoutEffect(()=>{publish?.({...JSON.parse(paneSnapshot),select:(id:string)=>paneCallbacks.current.select(id),close:(id:string)=>paneCallbacks.current.close([id]),closeMany:(ids:string[])=>paneCallbacks.current.close(ids),pin:(id:string)=>paneCallbacks.current.pin(id),reorder:(from:string,to:string)=>paneCallbacks.current.reorder(from,to)})},[publish,paneSnapshot])
  useEffect(()=>()=>publish?.(null),[publish])
  useEffect(()=>{if(!visible)return;const handler=(event:KeyboardEvent)=>{if((event.metaKey||event.ctrlKey)&&event.shiftKey&&event.key.toLowerCase()==='f'&&container.current?.contains(document.activeElement)){event.preventDefault();setSearchOpen(true)}};window.addEventListener('keydown',handler);return()=>window.removeEventListener('keydown',handler)},[visible])
  async function createLatexProject(){if(disabled||busy||!listing)return;const directory=window.prompt('新建TeX项目目录（相对项目根目录，须不存在）','latex-project');if(!directory)return;const owner=scopeIdentity,current=()=>alive.current&&scopeOwner.current===owner;setBusy(true);setError('');try{const result=await devApi(scope,'artifacts/latex/create',devBody(scope,{root:listing.root,project:directory}));if(current()){await open(result.project+'/main.tex');setRefresh(value=>value+1)}}catch(error){if(current())setError(String(error))}finally{if(current())setBusy(false)}}
  function create(){const path=newPath.trim();if(!path||!listing)return;if(!tabs.some(tab=>tab.id===path)){setDrafts(all=>[...all,{path,root:listing.root,content:'',saved:'',version:null,create:true}]);addTab(path)}selectFile(path);setCreating(false);setNewPath('')}
  const markdown=!artifact&&!!current&&isMarkdown(current.path)
  const markdownPreview=markdown&&!current.create&&markdownSource!==current.path
  const activePath=artifact||current?.path||'',parts=activePath.split('/').filter(Boolean)
  const slides=!!artifact&&/\.pptx$/i.test(artifact)
  const html=!!artifact&&isHtmlFile(artifact)
  const showTree=slides?slidesTreeVisible:html?htmlTreeVisible:markdown?markdownTreeVisible:treeVisible
  const showSource=()=>{if(current)setMarkdownSource(markdownPreview?current.path:null)}
  const openExternal=()=>{setExternalPath(activePath||null);setExternalOpen(true)}
  function toggleTree(){
    if(slides)setSlidesTreeVisible(value=>!value)
    else if(html)setHtmlTreeVisible(value=>!value)
    else if(markdown)setMarkdownTreeVisible(value=>!value)
    else setTreeVisible(value=>{localStorage.setItem('nexus:file-tree-open',String(!value));return !value})
  }
  function beginCreate(){setNewPath(folder==='.'?'':folder+'/');setCreating(true)}
  async function copyMarkdown(){
    if(!current)return
    try{await navigator.clipboard.writeText(current.content);if(alive.current){setError('');setNotice('已复制 Markdown')}}
    catch{if(alive.current)setError('无法复制 Markdown，请检查剪贴板权限。')}
  }
  const fileActions=[
    {id:'new',label:'新建文件',icon:<FilePlus2 size={16}/>,disabled:disabled||!listing,onSelect:beginCreate},
    {id:'refresh',label:'刷新文件',icon:<RefreshCw size={16}/>,disabled:busy,onSelect:()=>setRefresh(n=>n+1)},
    {id:'external',label:'在外部编辑器打开…',disabled:!window.workbenchDesktop?.editors,onSelect:openExternal},
    {id:'tex',label:'新建 TeX 项目',disabled:busy||disabled||!listing,onSelect:()=>{void createLatexProject()}}
  ]
  const treeButton=<button type="button" aria-label="切换文件树" title={showTree?'隐藏文件树':'显示文件树'} aria-pressed={showTree} onClick={toggleTree}><Folders size={18}/></button>
  return <section ref={container} className="developer-files file-workspace" aria-label="文件编辑器" style={{'--file-tree-width':treeWidth+'px'} as React.CSSProperties}>
    {slides||html?null:markdown&&current?<header className="file-preview-toolbar" aria-label="Markdown 文件工具栏">
      <ActionMenu label="文件操作" className="file-preview-name" actions={[
          {id:'search',label:'在文件中搜索',icon:<FileSearchIcon size={16}/>,onSelect:()=>setSearchOpen(true)},
          {id:'reload-source',label:'重新读取',disabled:busy||current.create,onSelect:()=>void reload()},
          {id:'reference',label:'引用到提问',disabled,onSelect:()=>onReference(current.path)},
          ...fileActions
        ]}><span title={activePath}>{parts.at(-1)}</span></ActionMenu>
      <div className="file-preview-actions">
        <button type="button" disabled={current.create||disabled||busy||dirty} onClick={()=>onReview(current.path)} title="显示更改" aria-label="显示更改"><FileDiff size={16}/><span>显示更改</span></button>
        <button type="button" disabled={current.create} onClick={showSource} title={markdownPreview?'查看源代码':'查看预览'} aria-label={markdownPreview?'查看源代码':'查看预览'}><FileSearchIcon size={16}/><span>{markdownPreview?'查看源代码':'查看预览'}</span></button>
        {window.workbenchDesktop?.editors?<button type="button" disabled={busy||disabled||current.create||current.content!==current.saved} onClick={openExternal} title="打开" aria-label="打开"><ExternalLink size={15}/><span>打开</span><ChevronDown size={13}/></button>:null}
        {treeButton}
      </div>
    </header>:<header className="file-workspace-toolbar">
      <nav className="file-breadcrumbs" aria-label="文件路径">
        <button className="file-root-crumb" title={project.path} aria-label="工作区根目录" onClick={()=>{setFolder('.');setNavigate({path:'.',nonce:Date.now()});setTreeVisible(true)}}>/</button>
        {parts.map((part,index)=><span key={parts.slice(0,index+1).join('/')}><ChevronRight size={12}/>{index<parts.length-1?<button onClick={()=>{const path=parts.slice(0,index+1).join('/');setFolder(path);setNavigate({path,nonce:Date.now()});setTreeVisible(true)}}>{part}</button>:<span title={activePath}>{part}</span>}</span>)}
      </nav>
      <div className="file-workspace-controls">
        <ActionMenu label="文件操作" className="file-icon-button" actions={fileActions}><MoreHorizontal size={18}/></ActionMenu>
        <div className="file-view-actions"><button aria-label="在文件中搜索" title="在文件中搜索 ⇧⌘F" onClick={()=>setSearchOpen(true)}><FileSearchIcon size={19}/></button>{treeButton}</div>
      </div>
    </header>}
    <div className="file-workspace-body"><div className="editor-area">
      {!publish&&tabs.length?<nav className="editor-tabs" aria-label="打开的文件">{tabs.map(tab=><div key={tab.id} className={selected===tab.id?'selected':''}><button onClick={()=>selectFile(tab.id)}>{tab.title}{tab.dirty?' ●':''}</button><button aria-label={'关闭文件 '+tab.id} disabled={busy} onClick={()=>closeFiles([tab.id])}>×</button></div>)}</nav>:null}
      {artifactTabs.map(path=><div className="file-artifact-tab" key={path} hidden={path!==artifact} inert={path!==artifact}>
       <ArtifactViewer scope={scope} path={path} disabled={disabled} onDirty={setArtifactDirty} onReference={onReference} previewTree={isHtmlFile(path)?{visible:showTree,toggle:toggleTree}:undefined} previewActions={[
       {id:'tree',label:showTree?'隐藏文件树':'显示文件树',icon:<Folders size={16}/>,onSelect:toggleTree,separator:true},
       {id:'search',label:'在文件中搜索',icon:<FileSearchIcon size={16}/>,onSelect:()=>setSearchOpen(true)},
       ...fileActions
      ]}/></div>)}
      {artifact?null:current?<>{!markdownPreview||current.content!==current.saved?<div className="dev-toolbar file-editor-actions">{!markdownPreview||current.content!==current.saved?<small>{current.create?'新文件':current.content!==current.saved?'未保存':'已保存'}</small>:null}{!markdownPreview||current.content!==current.saved?<button aria-label="保存 ⌘S" title="保存 ⌘S" disabled={busy||disabled} onClick={()=>void save()}><Save size={16}/></button>:null}{!markdown?<><button aria-label="重新读取" title="重新读取" disabled={busy||current.create} onClick={()=>void reload()}><RefreshCw size={16}/></button><button aria-label="引用到提问" title="引用到提问" disabled={disabled} onClick={()=>onReference(current.path)}><MessageSquarePlus size={16}/></button></>:null}{!markdownPreview?<button aria-label={'引用选区 '+selection.fromLine+'–'+selection.toLine+' 行'} title="引用选区" disabled={disabled||busy||current.create||current.content!==current.saved} onClick={()=>void referenceSelection()}><TextSelect size={16}/></button>:null}</div>:null}
       {markdownPreview?<article className="markdown-file-preview" aria-label="Markdown 正文">
        <button className="markdown-copy" type="button" aria-label="复制 Markdown" title="复制 Markdown" onClick={()=>void copyMarkdown()}><Copy size={15}/></button>
        <FileDeliveryContext.Provider value={{files:[],disabled:artifactDirty,open:reference=>{
          const target=reference.path
          const folder=current.path.slice(0,current.path.lastIndexOf('/')+1)
          const path=target.startsWith('/')||target.startsWith('@root/')?target:folder+target
          void open(path,false,reference.line,reference.column)
        }}}>
         <MarkdownMessage content={current.content} document/>
        </FileDeliveryContext.Provider>
       </article>:<CodeEditor stateCache={stateCache.current} path={current.path} value={current.content} newline={current.saved.includes('\r\n')?'\r\n':'\n'} disabled={busy||draftLoading} onChange={content=>{setPreview(value=>value===current.path?null:value);patch(current.path,{content})}} onSelection={setSelection} onSave={()=>void save()} reveal={reveal?.path===current.path?reveal:undefined}/>}
      </>:<div className="file-open-empty"><FolderOpen size={29} strokeWidth={1.5}/><strong>打开文件</strong><span>从工作区目录树中选择文件</span></div>}
      {!artifact&&current&&(!markdownPreview||draftStatus.includes('冲突'))?<small className="draft-status" role="status">{draftStatus}{draftStatus.includes('冲突')?<button onClick={()=>void reloadDraft()}>重新读取已保存草稿</button>:null}</small>:null}
      {error?<p className="dev-error" role="alert">{error}</p>:null}{notice?<p className="dev-notice" role="status">{notice}</p>:null}{disabled&&current?<small className="dev-notice">模型运行期间可以编辑草稿，结束后保存。</small>:null}
    </div>
    <aside hidden={!showTree} className="file-explorer" aria-label="工作区文件树"><div className="file-tree-resizer" role="separator" aria-label="调整文件树宽度" aria-orientation="vertical" tabIndex={0} aria-valuenow={treeWidth} aria-valuemin={200} aria-valuemax={Math.max(200,Math.floor((container.current?.clientWidth||640)*.6))} onPointerDown={event=>{if(event.button!==0)return;event.preventDefault();event.currentTarget.setPointerCapture(event.pointerId);treeDrag.current={pointer:event.pointerId,x:event.clientX,width:treeWidth}}} onPointerMove={event=>{const drag=treeDrag.current;if(drag?.pointer===event.pointerId)setTreeWidth(Math.max(200,Math.min(drag.width+drag.x-event.clientX,(container.current?.clientWidth||640)*.6)))}} onPointerUp={()=>{treeDrag.current=null}} onLostPointerCapture={()=>{treeDrag.current=null}} onKeyDown={event=>{const max=Math.max(200,(container.current?.clientWidth||640)*.6),next=event.key==='Home'?250:event.key==='ArrowLeft'?treeWidth+20:event.key==='ArrowRight'?treeWidth-20:null;if(next!==null){event.preventDefault();setTreeWidth(Math.max(200,Math.min(next,max)))}}}/><FileTree scope={scope} visible={visible&&showTree} revision={refresh} entries={listing?.entries||emptyEntries} limited={listing?.limited} selected={activePath||null} navigate={navigate} onOpen={(...args)=>{void open(...args)}} onFolder={setFolder} onReview={onReview} onError={setError}><ArtifactDraftRecovery compact scope={scope} visible={visible&&showTree} onOpen={path=>open(path,true)} activePath={artifact} activeDirty={!!artifact&&dirtyArtifacts.has(artifact)}/></FileTree></aside>
    </div>
    <DialogSurface open={creating} title="新建文件" onClose={()=>setCreating(false)} className="file-new-dialog"><form onSubmit={event=>{event.preventDefault();create()}}><label>文件相对路径<input autoFocus aria-label="新文件相对路径" placeholder="src/new.ts" value={newPath} onChange={event=>setNewPath(event.target.value)}/></label><button type="submit" disabled={!newPath.trim()||disabled}>创建草稿</button></form></DialogSurface>
    <DialogSurface open={externalOpen} title="在外部编辑器打开" onClose={()=>setExternalOpen(false)} className="file-external-dialog"><ExternalEditorButton scope={scope} path={externalPath||folder} expectedRoot={current?.path===externalPath?current.root:listing?.root} projectFingerprint={current?.path===externalPath?current.project_fingerprint:listing?.project_fingerprint} line={current?.path===externalPath?selection.fromLine:1} column={current?.path===externalPath?selection.fromColumn:1} disabled={disabled||busy||folder==='@root'||Boolean(externalPath&&((current?.path===externalPath&&(current.create||current.content!==current.saved))||(dirtyArtifacts.has(externalPath))))}/></DialogSurface>
    <FileSearch open={searchOpen} scope={scope} onClose={()=>setSearchOpen(false)} onOpen={(...args)=>{void open(...args)}}/>
  </section>
}
