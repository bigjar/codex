import { useEffect, useRef } from 'react'
import { basicSetup, EditorView } from 'codemirror'
import { EditorState, Compartment,StateEffect } from '@codemirror/state'
import { keymap } from '@codemirror/view'
import { indentWithTab } from '@codemirror/commands'
import { javascript } from '@codemirror/lang-javascript'
import { json } from '@codemirror/lang-json'
import { rust } from '@codemirror/lang-rust'
import { python } from '@codemirror/lang-python'
import { markdown } from '@codemirror/lang-markdown'

export type EditorStateCache={states:Map<string,{state:EditorState;scroll:ReturnType<EditorView['scrollSnapshot']>}>;retain:(path:string)=>boolean}
export function CodeEditor({path, value, newline, disabled, onChange, onSave, onSelection,reveal,stateCache}: {path:string;value:string;newline:'\n'|'\r\n';disabled:boolean;onChange:(text:string)=>void;onSave:()=>void;onSelection?:(selection:{fromLine:number;toLine:number;fromColumn:number;toColumn:number})=>void;reveal?:{line:number;column:number;nonce:number};stateCache?:EditorStateCache}) {
  const host=useRef<HTMLDivElement>(null), editor=useRef<EditorView|null>(null)
  const callbacks=useRef({onChange,onSave,onSelection});callbacks.current={onChange,onSave,onSelection}
  const editable=useRef(new Compartment()),separator=useRef(new Compartment())
  useEffect(()=>{
    if(!host.current)return
    const language=/\.[cm]?[jt]sx?$/.test(path)?javascript({typescript:/\.tsx?$/.test(path),jsx:/[jt]sx$/.test(path)}):path.endsWith('.json')?json():path.endsWith('.rs')?rust():path.endsWith('.py')?python():/\.mdx?$/.test(path)?markdown():[]
    const extensions=[separator.current.of(EditorState.lineSeparator.of(newline)),basicSetup,language,editable.current.of(EditorView.editable.of(!disabled)),keymap.of([{key:'Mod-s',run:()=>{callbacks.current.onSave();return true}},indentWithTab]),EditorView.updateListener.of(update=>{if(update.docChanged)callbacks.current.onChange(update.state.sliceDoc());if(update.selectionSet||update.docChanged){const selection=update.state.selection.main;callbacks.current.onSelection?.({fromLine:update.state.doc.lineAt(selection.from).number,toLine:update.state.doc.lineAt(Math.max(selection.from,selection.to-1)).number,fromColumn:selection.from-update.state.doc.lineAt(selection.from).from+1,toColumn:selection.to-update.state.doc.lineAt(selection.to).from+1})}}),EditorView.contentAttributes.of({'aria-label':`编辑文件 ${path}`}),EditorView.theme({'&':{height:'100%',backgroundColor:'#1e1e1e',color:'#ddd'},'.cm-scroller':{overflow:'auto',fontFamily:'ui-monospace, SFMono-Regular, Menlo, monospace',fontSize:'13px'},'.cm-content':{caretColor:'#ddd'},'.cm-gutters':{backgroundColor:'#202020',color:'#777',border:'none'},'.cm-activeLine':{backgroundColor:'#ffffff08'},'.cm-activeLineGutter':{backgroundColor:'#ffffff08'}},{dark:true})]
    const cached=stateCache?.states.get(path),updated=cached?.state.update({effects:StateEffect.reconfigure.of(extensions)}).state
    const state=updated?.sliceDoc()===value?updated:EditorState.create({doc:value,extensions})
    const view=new EditorView({parent:host.current,state,scrollTo:state===updated?cached?.scroll:undefined})
    // A reused State retains explicit compartment overrides. Apply the current
    // view's permissions/newline even when those props didn't change on switch.
    view.dispatch({effects:[editable.current.reconfigure(EditorView.editable.of(!disabled)),separator.current.reconfigure(EditorState.lineSeparator.of(newline))]})
    editor.current=view
    const initial=view.state.selection.main
    callbacks.current.onSelection?.({fromLine:view.state.doc.lineAt(initial.from).number,toLine:view.state.doc.lineAt(Math.max(initial.from,initial.to-1)).number,fromColumn:initial.from-view.state.doc.lineAt(initial.from).from+1,toColumn:initial.to-view.state.doc.lineAt(initial.to).from+1})
    return()=>{if(stateCache){if(stateCache.retain(path))stateCache.states.set(path,{state:view.state,scroll:view.scrollSnapshot()});else stateCache.states.delete(path)}view.destroy();editor.current=null}
    // Draft changes are applied below without rebuilding the editor or its undo stack.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  },[path])
  useEffect(()=>{editor.current?.dispatch({effects:separator.current.reconfigure(EditorState.lineSeparator.of(newline))})},[newline])
  useEffect(()=>{const view=editor.current;if(view&&view.state.sliceDoc()!==value)view.dispatch({changes:{from:0,to:view.state.doc.length,insert:value}})},[value])
  useEffect(()=>{editor.current?.dispatch({effects:editable.current.reconfigure(EditorView.editable.of(!disabled))})},[disabled])
  useEffect(()=>{const view=editor.current;if(!view||!reveal)return;const line=view.state.doc.line(Math.min(view.state.doc.lines,Math.max(1,reveal.line))),position=Math.min(line.to,line.from+Math.max(0,reveal.column-1));view.dispatch({selection:{anchor:position},effects:EditorView.scrollIntoView(position,{y:'center'})});view.focus()},[reveal?.nonce,path])
  return <div className="code-editor" ref={host}/>
}
