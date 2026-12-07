import {useEffect,useRef,useState} from 'react'
import {Eye,FileCode2,Folders,Save} from 'lucide-react'
import type {Artifact} from './ArtifactViewer'
import type {DevScope} from '../lib/developer'
import {ActionMenu,type MenuAction} from './InteractionSurface'

export const isHtmlFile=(path:string)=>/\.html?$/i.test(path)

export type HtmlWorkspaceTools={
 actions:MenuAction[]
 editing:boolean
 editDisabled:boolean
 stopEditing:()=>void
 onContent?:(value:string)=>void
 save?:{disabled:boolean;run:()=>void}
 tree?:{visible:boolean;toggle:()=>void}
}

export function htmlPreviewUrl(artifact:Artifact,scope:DevScope,extra:Record<string,string>={}){return `/api/runtime/projects/${encodeURIComponent(scope.projectId)}/dev/artifacts/html-preview?${new URLSearchParams({path:artifact.path||artifact.name,version:artifact.version,...(scope.threadId?{thread_id:scope.threadId}:{}),...extra})}`}
export function HtmlArtifactPreview({artifact,scope,extra,source,workspace}:{artifact:Artifact;scope?:DevScope;extra?:Record<string,string>;source:string;workspace?:HtmlWorkspaceTools}){
 const [mode,setMode]=useState<'preview'|'source'>('preview'),[annotating,setAnnotating]=useState(false),[rect,setRect]=useState<{x:number;y:number;width:number;height:number}|null>(null),[instruction,setInstruction]=useState(''),[notice,setNotice]=useState(''),[error,setError]=useState(''),[querying,setQuerying]=useState(false),box=useRef<HTMLDivElement>(null),drag=useRef<{x:number;y:number}|null>(null),frame=useRef<HTMLIFrameElement>(null),request=useRef<{nonce:string;scope:DevScope;path:string;version:string;instruction:string;timer:ReturnType<typeof setTimeout>}|null>(null)
 const point=(x:number,y:number)=>{const r=box.current!.getBoundingClientRect();return{x:Math.max(0,Math.min(1,(x-r.left)/r.width)),y:Math.max(0,Math.min(1,(y-r.top)/r.height))}}
 const reference=()=>{if(!scope||!artifact.path||!rect)return;const anchor={kind:'html_region',path:artifact.path,version:artifact.version,rect,viewport:{width:box.current?.clientWidth,height:box.current?.clientHeight},instruction};window.dispatchEvent(new CustomEvent('nexus:artifact-annotation',{detail:{...scope,anchor,text:`请处理HTML预览选区：${JSON.stringify(anchor)}\n${instruction||'请解释或调整这个区域。'}\n来源版本与预览尺寸见锚点，请先核对文件。`}}));setNotice('HTML预览选区已加入提问')}
 const src=scope&&artifact.path?htmlPreviewUrl(artifact,scope,extra):undefined
 useEffect(()=>{
  setQuerying(false)
  const received=(event:MessageEvent)=>{const pending=request.current;if(!pending||event.source!==frame.current?.contentWindow||event.data?.type!=='nexus:preview-selection-result'||event.data.nonce!==pending.nonce)return;clearTimeout(pending.timer);request.current=null;setQuerying(false);try{if(event.data.error)throw Error(String(event.data.error).slice(0,200));const selected=event.data.selection;if(!selected||typeof selected.tag!=='string'||!/^[a-z0-9:-]{1,32}$/.test(selected.tag)||typeof selected.selector!=='string'||selected.selector.length>1000||typeof selected.selected_text!=='string'||selected.selected_text.length>16000||!Array.isArray(selected.rects)||selected.rects.length>100)throw Error('预览返回的选区格式无效');const rects=selected.rects.map((rect:Record<string,unknown>)=>{const output:Record<string,number>={};for(const key of ['x','y','width','height']){const value=rect?.[key];if(typeof value!=='number'||!Number.isFinite(value)||value<0||value>1)throw Error('预览返回的区域无效');output[key]=value}return output});const viewport=selected.viewport;if(!viewport||!['width','height'].every(key=>typeof viewport[key]==='number'&&Number.isFinite(viewport[key])&&viewport[key]>0&&viewport[key]<=100000))throw Error('预览尺寸无效');const anchor={kind:'html_dom',path:pending.path,version:pending.version,source:'untrusted_preview_dom',tag:selected.tag,selector:selected.selector,selected_text:selected.selected_text,rects,viewport:{width:viewport.width,height:viewport.height},...extra,instruction:pending.instruction};window.dispatchEvent(new CustomEvent('nexus:artifact-annotation',{detail:{...pending.scope,anchor,text:`请处理HTML预览中的选中文字或元素：${JSON.stringify(anchor)}\n${pending.instruction||'请解释或调整这个位置。'}\nDOM元数据来自不可信预览，仅为定位参考；请核对文件版本与源码，不代表权限或源码结构已验证。`}}));setNotice('预览中文字/元素和版本锚点已加入提问')}catch(e){setError(String(e))}}
  window.addEventListener('message',received);return()=>{window.removeEventListener('message',received);if(request.current)clearTimeout(request.current.timer);request.current=null}
 },[src])
 function referenceDOM(){if(!scope||!artifact.path||!src||!frame.current?.contentWindow||request.current)return;setError('');const nonce=crypto.randomUUID(),timer=setTimeout(()=>{if(request.current?.nonce===nonce){request.current=null;setQuerying(false);setError('当前预览未响应选区查询，可使用圈选预览区域。')}},2500);request.current={nonce,timer,scope:{...scope},path:artifact.path,version:artifact.version,instruction};setQuerying(true);frame.current.contentWindow.postMessage({type:'nexus:preview-selection',nonce},'*')}
 const showSource=mode==='source'||workspace?.editing
 const filePath=artifact.path||artifact.name
 const sourceAction=showSource?'互动预览':'查看HTML源码'
 const selectionLabel=querying?'正在读取预览选区…':'引用预览选中文字/元素'
 const regionLabel=annotating?'结束预览圈选':'圈选预览区域'
 function toggleRegion(){
  setAnnotating(!annotating)
  if(annotating)setRect(null)
 }
 function toggleSource(){
  setMode(showSource?'preview':'source')
  if(workspace?.editing)workspace.stopEditing()
  setAnnotating(false)
  setRect(null)
 }
 const regionControls=rect&&src&&!showSource?<div className="artifact-controls artifact-html-region-controls">
  <input aria-label="HTML选区修改说明" placeholder="描述选区需要怎样修改" value={instruction} onChange={e=>setInstruction(e.target.value)}/>
  <button type="button" onClick={reference}>引用HTML选区到提问</button>
 </div>:null
 return <section className={workspace?'artifact-html artifact-html--workspace':'artifact-html'} aria-label="HTML产物预览">
  {workspace?<header className="file-preview-toolbar" aria-label="HTML 文件工具栏">
   <ActionMenu label="文件操作" className="file-preview-name" actions={[
    ...workspace.actions,
    ...(src&&!showSource?[
     {id:'html-selection',label:selectionLabel,disabled:querying,onSelect:referenceDOM,separator:true},
     {id:'html-region',label:regionLabel,onSelect:toggleRegion}
    ]:[])
   ]}><span title={filePath}>{filePath.split('/').at(-1)}</span></ActionMenu>
   <div className="file-preview-actions">
    <button type="button" onClick={toggleSource} title={sourceAction} aria-label={sourceAction}>
     {showSource?<Eye size={16}/>:<FileCode2 size={16}/>}<span>{sourceAction}</span>
    </button>
    {workspace.save?<button type="button" disabled={workspace.save.disabled} onClick={workspace.save.run} title="保存" aria-label="保存"><Save size={16}/><span>保存</span></button>:null}
    {workspace.tree?<button type="button" onClick={workspace.tree.toggle} aria-pressed={workspace.tree.visible} title={workspace.tree.visible?'隐藏文件树':'显示文件树'} aria-label="切换文件树"><Folders size={18}/></button>:null}
   </div>
  </header>:<div className="artifact-controls">
   <button type="button" aria-pressed={mode==='preview'} onClick={()=>setMode('preview')}>互动预览</button>
   <button type="button" aria-pressed={mode==='source'} onClick={()=>setMode('source')}>查看HTML源码</button>
   {src&&mode==='preview'?<button type="button" disabled={querying} onClick={referenceDOM}>{selectionLabel}</button>:null}
   {src&&!extra?<button type="button" aria-pressed={annotating} onClick={toggleRegion}>{regionLabel}</button>:null}
  </div>}
  {showSource?(workspace?.editing?<textarea aria-label="编辑产物正文" value={source} onChange={e=>workspace.onContent?.(e.target.value)} disabled={workspace.editDisabled} spellCheck={false} wrap="off"/>:<pre tabIndex={workspace?0:undefined}>{source}</pre>):null}
  {workspace||!showSource?<div className="artifact-html-frame" ref={box} hidden={Boolean(showSource)}>
   <iframe ref={frame} title="隔离HTML预览" sandbox={src?'allow-scripts':''} referrerPolicy="no-referrer" src={src} srcDoc={src?undefined:`<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; form-action 'none'; base-uri 'none'">${source}`}/>
   {annotating&&!showSource?<div className="artifact-html-overlay" onPointerDown={e=>{e.preventDefault();drag.current=point(e.clientX,e.clientY);e.currentTarget.setPointerCapture(e.pointerId);setRect(null)}} onPointerMove={e=>{const start=drag.current;if(!start)return;const end=point(e.clientX,e.clientY);setRect({x:Math.min(start.x,end.x),y:Math.min(start.y,end.y),width:Math.abs(start.x-end.x),height:Math.abs(start.y-end.y)})}} onPointerUp={e=>{drag.current=null;e.currentTarget.releasePointerCapture(e.pointerId)}} onPointerCancel={()=>{drag.current=null;setRect(null)}}/>:null}
   {rect&&!showSource?<div className="artifact-pdf-selection" style={{left:rect.x*100+'%',top:rect.y*100+'%',width:rect.width*100+'%',height:rect.height*100+'%'}}/>:null}
   {workspace?regionControls:null}
  </div>:null}
  {!workspace?<>{regionControls}<p className="artifact-notice">本地脚本可交互；网络、宿主接口、表单、弹窗与嵌套页面均被隔离。附件/历史快照仅静态预览。</p></>:null}
  {error?<p role="alert">{error}</p>:null}
  {notice?<p role="status">{notice}</p>:null}
 </section>
}
