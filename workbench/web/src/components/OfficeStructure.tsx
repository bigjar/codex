import {useEffect,useEffectEvent,useRef,useState,type CSSProperties,type KeyboardEvent} from 'react'
import {PresentationToolbar,type PresentationTools,type SlideNavigator,type SlideZoom} from './PresentationToolbar'
import './PresentationViewer.css'
import type {ArtifactPart} from './ArtifactViewer'
import {OfficeObjectTools} from './OfficeObjectTools'
import type {ArtifactImageReference} from '../lib/artifactReference'
import {ArtifactChart,type ArtifactChartData} from './ArtifactChart'
export type RunStyle={bold?:boolean;italic?:boolean;underline?:boolean;font_size?:number;color?:string;font_family?:string;align?:'left'|'center'|'right'|'justify'}
export type StyleEdit={id:string;style:RunStyle}
type Run={id:string;text:string;style:RunStyle}
type Paragraph={id:string;runs:Run[];style:RunStyle;bullet:boolean}
export type Block={kind:string;object_id?:string;image?:{mime:string;data:string};chart?:ArtifactChartData;notice?:string;paragraphs?:Paragraph[];rows?:{paragraphs:Paragraph[];span:number;row_span?:number;fill?:string}[][];bbox?:{x:number;y:number;width:number;height:number};fill?:string;group_path?:string[];layer_index?:number;layer_count?:number;object_editable?:boolean;frame_editable?:boolean;geometry_valid?:boolean;geometry_notice?:string;render_transform?:number[];render_size?:{width:number;height:number}}
export type OfficeStructure={sections:{id:string;blocks:Block[];width:number;height:number;speaker_notes?:string}[];notice:string}
const SLIDE_WHEEL_THRESHOLD=40
const SLIDE_WHEEL_INTERVAL=200
const style=(value:RunStyle):CSSProperties=>({fontWeight:value.bold?700:400,fontStyle:value.italic?'italic':'normal',textDecoration:value.underline?'underline':undefined,fontSize:value.font_size?value.font_size+'pt':undefined,color:value.color,fontFamily:value.font_family,textAlign:value.align})
export function OfficeStructureView({structure,format,parts,edits,editing,onPart,onStyle,onOperation,shared=false,onReference,presentationTools}:{presentationTools?:PresentationTools;onReference?:(anchor:Record<string,unknown>,image?:ArtifactImageReference)=>void|Promise<void>;shared?:boolean;structure:OfficeStructure;format?:string;parts:ArtifactPart[];edits:StyleEdit[];editing:boolean;onPart?:(id:string,text:string)=>void;onStyle?:(id:string,style:RunStyle)=>void;onOperation?:(operation:Record<string,unknown>)=>void}){
 const [selectedObject,setSelectedObject]=useState(''),[referenceImage,setReferenceImage]=useState(false),[referenceBusy,setReferenceBusy]=useState(false),[referenceError,setReferenceError]=useState('')
 const [section,setSection]=useState(0),[selected,setSelected]=useState(parts[0]?.id||''),[scale,setScale]=useState(1),container=useRef<HTMLDivElement>(null)
 const slides=format==='pptx'
 const presentation=slides&&!!presentationTools
 const [zoom,setZoom]=useState<SlideZoom>('fit'),[navigator,setNavigator]=useState<SlideNavigator>('markers'),[notes,setNotes]=useState(false)
 const [presenting,setPresenting]=useState(false)
 const [toolRequest,setToolRequest]=useState<{kind:'image'|'chart'}|null>(null)
 const presentationRoot=useRef<HTMLElement>(null),slideNavigation=useRef<HTMLElement>(null)
 const wheelGesture=useRef<{direction:number;delta:number;time:number;lastTurn:number}|null>(null)
 const activeIndex=Math.min(section,structure.sections.length-1)
 const page=structure.sections[activeIndex],text=new Map(parts.map(part=>[part.id,part.text])),changes=new Map(edits.map(edit=>[edit.id,edit.style]))
 const hasPage=!!page
 const onCanvasWheel=useEffectEvent((event:WheelEvent,stage:HTMLDivElement)=>{
  if(event.defaultPrevented||event.ctrlKey||event.metaKey||event.altKey||
     (event.target instanceof Element&&event.target.closest('input,textarea,select,[contenteditable]'))||
     stage.scrollHeight>stage.clientHeight+1||stage.scrollWidth>stage.clientWidth+1){
   wheelGesture.current=null
   return
  }
  if(event.shiftKey||Math.abs(event.deltaY)<=Math.abs(event.deltaX))return

  event.preventDefault()
  const factor=event.deltaMode===WheelEvent.DOM_DELTA_LINE?16:event.deltaMode===WheelEvent.DOM_DELTA_PAGE?stage.clientHeight:1
  const delta=event.deltaY*factor,direction=Math.sign(delta),time=event.timeStamp
  let gesture=wheelGesture.current
  if(!gesture||gesture.direction!==direction||time-gesture.time>=SLIDE_WHEEL_INTERVAL){
   gesture={direction,delta:0,time,lastTurn:-Infinity}
   wheelGesture.current=gesture
  }
  gesture.time=time
  gesture.delta+=delta
  if(Math.abs(gesture.delta)<SLIDE_WHEEL_THRESHOLD||time-gesture.lastTurn<SLIDE_WHEEL_INTERVAL)return
  gesture.lastTurn=time
  gesture.delta=0
  selectPage(activeIndex+direction)
 })
 useEffect(()=>{
  const stage=container.current
  if(!presentation||!hasPage||!stage)return
  const wheel=(event:WheelEvent)=>onCanvasWheel(event,stage)
  stage.addEventListener('wheel',wheel,{passive:false})
  return ()=>{
   stage.removeEventListener('wheel',wheel)
   wheelGesture.current=null
  }
 },[presentation,hasPage])
 useEffect(()=>{
  const stage=container.current
  if(!stage||!page||!slides)return
  const observer=new ResizeObserver(([entry])=>{
   const {width,height}=entry.contentRect
   if(width&&height&&page.width>0&&page.height>0)setScale(Math.min(presentation?Infinity:1,width/page.width,height/page.height))
  })
  observer.observe(stage)
  return ()=>observer.disconnect()
 },[page?.width,page?.height,slides,presentation])
 useEffect(()=>{
  slideNavigation.current?.querySelector('[aria-pressed="true"]')?.scrollIntoView({block:'nearest',inline:'nearest'})
 },[activeIndex,navigator])
 useEffect(()=>{
  const root=presentationRoot.current
  if(!presentation||!root)return
  const changed=()=>setPresenting(document.fullscreenElement===root)
  root.addEventListener('fullscreenchange',changed)
  return ()=>root.removeEventListener('fullscreenchange',changed)
 },[presentation])
 useEffect(()=>{if(!editing&&toolRequest)setToolRequest(null)},[editing,toolRequest])
 if(!page)return <p>没有可呈现的段落。</p>
 const renderParagraph=(paragraph:Paragraph)=>{const align=paragraph.runs.map(run=>changes.get(run.id)?.align).find(Boolean);return <p className="office-paragraph" key={paragraph.id} style={{...style(paragraph.style),textAlign:align||paragraph.style.align}}>{paragraph.bullet?<span>• </span>:null}{paragraph.runs.map(run=>{const effective={...run.style,...changes.get(run.id)},value=text.get(run.id)??run.text;return editing?<textarea key={run.id} className={selected===run.id?'office-run selected':'office-run'} rows={Math.max(1,value.split('\n').length)} aria-label={`编辑 ${parts.find(part=>part.id===run.id)?.label||run.id}`} value={value} style={style(effective)} onFocus={()=>setSelected(run.id)} onChange={event=>onPart?.(run.id,event.target.value)}/>:<span key={run.id} style={style(effective)}>{value}</span>})}</p>}
 const renderTable=(block:Block,key?:number)=><table className="office-document-table" key={key} style={slides?{width:'100%',height:'100%',margin:0,tableLayout:'fixed'}:undefined}><tbody>{block.rows?.map((row,n)=><tr key={n}>{row.map((cell,column)=><td key={column} colSpan={cell.span} rowSpan={cell.row_span} style={cell.fill?{backgroundColor:cell.fill}:undefined}>{cell.paragraphs.map(renderParagraph)}</td>)}</tr>)}</tbody></table>
 const renderBlock=(block:Block,index:number)=>block.kind==='table'&&!slides?renderTable(block,index):<div key={block.object_id||index} data-object-id={block.object_id} onClick={()=>block.object_id&&setSelectedObject(block.object_id)} className={['office-object',block.kind==='shape'?'office-shape':'',selectedObject===block.object_id?'selected-object':''].join(' ')} style={block.bbox?{position:'absolute',left:block.render_transform?0:block.bbox.x,top:block.render_transform?0:block.bbox.y,width:block.render_size?.width??block.bbox.width,height:block.render_size?.height??block.bbox.height,transform:block.render_transform?`matrix(${block.render_transform.join(',')})`:undefined,transformOrigin:'0 0',background:block.fill||undefined}:undefined}>{block.geometry_valid===false?<small>{block.geometry_notice}；请查看Office PDF版式预览。</small>:block.kind==='table'?renderTable(block):block.kind==='image'&&block.image?<img alt="文档图片" draggable={false} src={`data:${block.image.mime};base64,${block.image.data}`} style={{width:'100%',height:'100%',objectFit:'contain',maxHeight:format==='docx'?500:undefined}}/>:block.kind==='chart'&&block.chart?<ArtifactChart chart={block.chart}/>:block.notice?<small>{block.notice}</small>:block.kind==='shape'?<div className="office-shape-content">{block.paragraphs?.map(renderParagraph)}</div>:block.paragraphs?.map(renderParagraph)}</div>
 let selectedStyle:RunStyle={};for(const block of page.blocks){const paragraphs=[...(block.paragraphs||[]),...(block.rows||[]).flatMap(row=>row.flatMap(cell=>cell.paragraphs))];for(const paragraph of paragraphs){const run=paragraph.runs.find(run=>run.id===selected);if(run)selectedStyle={...run.style,...changes.get(selected)}}}
 const selectedBlock=page.blocks.find(block=>block.object_id===selectedObject)
 const change=(patch:RunStyle)=>{if(selected)onStyle?.(selected,{...changes.get(selected),...patch})}
 const slideScale=presentation&&zoom!=='fit'&&!presenting?zoom/100:scale
 function selectPage(index:number){
  const next=Math.max(0,Math.min(index,structure.sections.length-1))
  if(next!==activeIndex){setSection(next);setSelectedObject('');setReferenceImage(false);setReferenceError('')}
 }
 function navigate(event:KeyboardEvent<HTMLElement>){
  if(!presentation||event.altKey||event.ctrlKey||event.metaKey||event.defaultPrevented||(event.target as HTMLElement).closest('input,textarea,select,[contenteditable]'))return
  const index=event.key==='Home'?0:event.key==='End'?structure.sections.length-1:
   ['ArrowRight','ArrowDown','PageDown'].includes(event.key)?activeIndex+1:
   ['ArrowLeft','ArrowUp','PageUp'].includes(event.key)?activeIndex-1:null
  if(index!==null){event.preventDefault();selectPage(index)}
 }
 async function present(){
  const root=presentationRoot.current
  if(!root)return
  setReferenceError('')
  try{await root.requestFullscreen();container.current?.focus()}
  catch{setReferenceError('当前窗口无法进入全屏放映。')}
 }
 async function requestChanges(){
  if(!onReference||referenceBusy)return
  setReferenceBusy(true);setReferenceError('')
  try{
   await onReference(selectedBlock?{
    kind:'office_object',format,section_id:page.id,slide:activeIndex+1,object_id:selectedObject,
    object_kind:selectedBlock.kind,bbox:selectedBlock.bbox,group_path:selectedBlock.group_path,
    render_transform:selectedBlock.render_transform,chart_id:selectedBlock.chart?.id,
    run_ids:selectedBlock.paragraphs?.flatMap(p=>p.runs.map(r=>r.id)),
    selected_text:selectedBlock.paragraphs?.map(p=>p.runs.map(r=>text.get(r.id)??r.text).join('')).join('\n').slice(0,4000)
   }:{kind:'office_slide',format,section_id:page.id,slide:activeIndex+1})
  }catch(error){setReferenceError(String(error))}
  finally{setReferenceBusy(false)}
 }
 function openObjectTool(kind:'image'|'chart'){
  if(!editing)presentationTools?.toggleEditing()
  setToolRequest({kind})
 }
 const navigation=<nav ref={slideNavigation} className={presentation?`presentation-slide-nav presentation-slide-nav--${navigator}`:'artifact-sections'} aria-label="Office章节">
  {structure.sections.map((item,index)=>{
   const label=slides?`幻灯片 ${index+1}`:`文档 ${index+1}`
   return <button type="button" key={item.id} aria-label={label} title={label} aria-pressed={index===activeIndex} className={index===activeIndex?'selected':''} onClick={()=>selectPage(index)}>
    {presentation&&navigator==='markers'?<span aria-hidden="true"/>:label}
   </button>
  })}
 </nav>
 const stage=<div className="office-page-container" ref={container} tabIndex={presentation?0:undefined} aria-label={presentation?'幻灯片画布':undefined} style={slides?{'--slide-ratio':page.width/page.height} as CSSProperties:undefined}>
  {slides?<div className="office-slide-frame" style={{width:page.width*slideScale,height:page.height*slideScale}}>
   <article className="office-slide" aria-label={`幻灯片 ${activeIndex+1}`} style={{width:page.width,height:page.height,transform:`scale(${slideScale})`}}>{page.blocks.map(renderBlock)}</article>
  </div>:<article className="office-document">{page.blocks.map(renderBlock)}</article>}
 </div>
 const editTools=<>{editing&&onOperation?<OfficeObjectTools toolRequest={presentation?toolRequest:null} shared={shared} format={format} structure={structure} section={Math.min(section,structure.sections.length-1)} selected={selectedObject} onSelect={setSelectedObject} onOperation={onOperation}/>:null}{editing?<div className="office-style-controls"><label>文字单元<select aria-label="样式文字单元" value={selected} onChange={event=>setSelected(event.target.value)}>{parts.map(part=><option key={part.id} value={part.id}>{part.label} · {part.text.slice(0,30)}</option>)}</select></label><label><input type="checkbox" aria-label="粗体" checked={!!selectedStyle.bold} onChange={event=>change({bold:event.target.checked})}/>粗体</label><label><input type="checkbox" aria-label="斜体" checked={!!selectedStyle.italic} onChange={event=>change({italic:event.target.checked})}/>斜体</label><label><input type="checkbox" aria-label="下划线" checked={!!selectedStyle.underline} onChange={event=>change({underline:event.target.checked})}/>下划线</label><label>字号<input aria-label="字号" type="number" min={6} max={100} value={selectedStyle.font_size||12} onChange={event=>change({font_size:Number(event.target.value)})}/></label><label>字体<input aria-label="字体" value={selectedStyle.font_family||''} onChange={event=>change({font_family:event.target.value})}/></label><label>颜色<input aria-label="文字颜色" type="color" value={selectedStyle.color||'#000000'} onChange={event=>change({color:event.target.value})}/></label><label>对齐<select aria-label="段落对齐" value={selectedStyle.align||'left'} onChange={event=>change({align:event.target.value as RunStyle['align']})}>{[['left','左'],['center','居中'],['right','右'],['justify','两端']].map(([value,label])=><option key={value} value={value}>{label}</option>)}</select></label></div>:null}{onReference&&(!slides||editing||!presentation&&selectedBlock)?<div className="artifact-controls"><span>{selectedBlock?`已选择 ${selectedBlock.kind} · ${selectedObject}`:'点击图文对象选择，再引用到提问。'}</span><button disabled={!selectedBlock||referenceBusy} onClick={async()=>{if(!selectedBlock)return;setReferenceBusy(true);setReferenceError('');try{await onReference({kind:'office_object',format,section_id:page.id,object_id:selectedObject,object_kind:selectedBlock.kind,bbox:selectedBlock.bbox,group_path:selectedBlock.group_path,render_transform:selectedBlock.render_transform,chart_id:selectedBlock.chart?.id,run_ids:selectedBlock.paragraphs?.flatMap(p=>p.runs.map(r=>r.id)),selected_text:selectedBlock.paragraphs?.map(p=>p.runs.map(r=>text.get(r.id)??r.text).join('')).join('\n').slice(0,4000)},referenceImage?selectedBlock.image:undefined)}catch(error){setReferenceError(String(error))}finally{setReferenceBusy(false)}}}>引用选中对象到提问</button>{selectedBlock?.image?<label><input type="checkbox" aria-label="附上所选Office对象图片" checked={referenceImage} onChange={e=>setReferenceImage(e.target.checked)}/>附上所选图片（需图像模型）</label>:null}{referenceError&&!presentation?<p role="alert">{referenceError}</p>:null}</div>:null}</>
 return <section ref={presentationRoot} className={`office-structure${slides?' office-structure--slides':''}${presentation?' presentation-viewer':''}`} aria-label="Office结构与样式" onKeyDown={navigate}>
  {presentationTools&&presentation?<PresentationToolbar tools={presentationTools} editing={editing} zoom={zoom} setZoom={setZoom}
   navigator={navigator} setNavigator={setNavigator} notes={notes} setNotes={setNotes} hasNotes={!!page.speaker_notes}
   onAdd={template=>onOperation?.({kind:'add_slide',template})} onObjectTool={openObjectTool}
   onReference={onReference?()=>void requestChanges():undefined} onPresent={()=>void present()}/>:null}
  {!slides?navigation:null}{presentation&&editing?<div className="presentation-edit-tools">{editTools}</div>:editTools}{presentation?<div className="presentation-stage">
    {navigator!=='hidden'?navigation:null}
    {stage}
  </div>:stage}
  {!presentation&&slides?navigation:null}
  {presentation&&notes&&page.speaker_notes?<section className="presentation-notes" aria-label="演讲者备注"><pre>{page.speaker_notes}</pre></section>:null}
  {!presentation&&slides&&page.speaker_notes?<details><summary>演讲者备注</summary><pre>{page.speaker_notes}</pre></details>:null}
  {presentation&&referenceError?<p role="alert">{referenceError}</p>:null}
  {!slides||editing?<p className="artifact-notice">{structure.notice}</p>:null}
 </section>
}
