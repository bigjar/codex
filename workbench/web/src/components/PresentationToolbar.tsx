import {ChartPie,ChevronDown,Download,ImagePlus,Layers,MessageSquare,MoreHorizontal,Play,Save,ScanLine,SquarePlus,Type} from 'lucide-react'
import {ActionMenu,type MenuAction} from './InteractionSurface'

export type SlideZoom='fit'|50|75|100|125|150|200
export type SlideNavigator='markers'|'list'|'hidden'
export type PresentationTools={
 disabled:boolean
 structureDisabled:boolean
 toggleEditing:()=>void
 save?:{disabled:boolean;run:()=>void}
 download?:()=>void
 actions:MenuAction[]
}

export function PresentationToolbar({tools,editing,zoom,setZoom,navigator,setNavigator,notes,setNotes,hasNotes,onAdd,onObjectTool,onReference,onPresent}:{tools:PresentationTools;editing:boolean;zoom:SlideZoom;setZoom:(value:SlideZoom)=>void;navigator:SlideNavigator;setNavigator:(value:SlideNavigator)=>void;notes:boolean;setNotes:(value:boolean)=>void;hasNotes:boolean;onAdd:(template:string)=>void;onObjectTool:(kind:'image'|'chart')=>void;onReference?:()=>void;onPresent:()=>void}){
 const editingLabel=editing?'预览':'编辑文字'
 const zoomLabel=zoom==='fit'?'适应窗口':`${zoom}%`
 const zoomValues:SlideZoom[]=['fit',50,75,100,125,150,200]
 const navModes:SlideNavigator[]=['markers','list','hidden']
 const navLabels={markers:'页标',list:'幻灯片列表',hidden:'隐藏幻灯片导航'}
 return <header className="presentation-toolbar" aria-label="演示文稿工具栏">
  <div className="presentation-tool-group">
   <ActionMenu label="幻灯片视图" actions={navModes.map(value=>({id:value,label:navLabels[value],type:'radio',checked:navigator===value,onSelect:()=>setNavigator(value)}))}>
    <Layers size={16}/><ChevronDown size={13}/>
   </ActionMenu>
  </div>
  <div className="presentation-tool-group">
   <ActionMenu label="新建幻灯片" disabled={tools.structureDisabled} actions={[
    {id:'blank',label:'空白',onSelect:()=>onAdd('blank')},
    {id:'title',label:'标题',onSelect:()=>onAdd('title')},
    {id:'title-body',label:'标题与正文',onSelect:()=>onAdd('title-body')},
    {id:'two-column',label:'两栏',onSelect:()=>onAdd('two-column')}
   ]}><SquarePlus size={16}/></ActionMenu>
   <button type="button" aria-label={editingLabel} title={editingLabel} aria-pressed={editing} disabled={tools.disabled} onClick={tools.toggleEditing}><Type size={17}/></button>
   <button type="button" aria-label="插入图片" title="插入图片" disabled={tools.structureDisabled} onClick={()=>onObjectTool('image')}><ImagePlus size={16}/></button>
   <button type="button" aria-label="打开图表工具" title="插入图表" disabled={tools.structureDisabled} onClick={()=>onObjectTool('chart')}><ChartPie size={16}/></button>
   {onReference?<button type="button" className="presentation-request" aria-label="请求修改" onClick={onReference}><ScanLine size={16}/><span>请求修改</span></button>:null}
   {tools.save?<button type="button" aria-label="保存" title="保存" disabled={tools.save.disabled} onClick={tools.save.run}><Save size={16}/></button>:null}
  </div>
  <div className="presentation-toolbar-spacer"/>
  <div className="presentation-tool-group">
   <ActionMenu label={zoomLabel} actions={zoomValues.map(value=>({id:String(value),label:value==='fit'?'适应窗口':`${value}%`,type:'radio',checked:zoom===value,onSelect:()=>setZoom(value)}))}>
    <span>{zoomLabel}</span><ChevronDown size={13}/>
   </ActionMenu>
   <button type="button" aria-label="放映幻灯片" title="放映幻灯片" onClick={onPresent}><Play size={16}/></button>
  </div>
  <div className="presentation-tool-group">
   {tools.download?<button type="button" aria-label="下载原文件" title="下载原文件" onClick={tools.download}><Download size={16}/></button>:null}
   <ActionMenu label="产物操作" actions={tools.actions}><MoreHorizontal size={17}/></ActionMenu>
  </div>
  {hasNotes?<div className="presentation-tool-group"><button type="button" aria-label="演讲者备注" title="演讲者备注" aria-pressed={notes} onClick={()=>setNotes(!notes)}><MessageSquare size={16}/></button></div>:null}
 </header>
}
