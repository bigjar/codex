import { useEffect, useRef, useState } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { devApi, devBody } from '../lib/developer'
import type { Session } from '../lib/terminals'

export type { Session } from '../lib/terminals'
export { useTerminalSessions, requestTerminalFocus } from '../lib/terminals'

type Props={projectId:string;threadId:string|null;disabled:boolean;session:Session;onSessionChange?:(session:Session)=>void;focusOnMount?:boolean}

type View={terminal:Terminal;addon:FitAddon;seq:number;active:boolean;lastUsed:number;finished:boolean;inputFailed:boolean;error:string;deleted:boolean;title?:string}
const monoFont='Menlo, "SFMono-Regular", "SF Mono", Monaco, Consolas, "Liberation Mono", monospace'
function terminalFont(){const preferred=getComputedStyle(document.documentElement).getPropertyValue('--code-font').trim();return !preferred||preferred==='ui-monospace'?monoFont:`${preferred}, ${monoFont}`}
// Keep renderer state with its scoped PTY, so hiding/docking preserves scroll,
// selection and output parsing. Closed/old inactive views release their memory.
const views=new Map<string,View>()
if(typeof window!=='undefined')window.addEventListener('nexus:terminal-closed',event=>{const key=(event as CustomEvent<{scopeKey:string}>).detail?.scopeKey,view=views.get(key);if(view){view.deleted=true;view.terminal.dispose();views.delete(key)}})
function trimViews(){for(const [key,view]of [...views].sort((a,b)=>a[1].lastUsed-b[1].lastUsed)){if(views.size<=16)break;if(!view.active){view.deleted=true;view.terminal.dispose();views.delete(key)}}}

/** Terminal content only. The shared shell owns tabs, location, size and visibility. */
export function TerminalPanel({projectId,threadId,disabled,session,onSessionChange,focusOnMount=true}:Props) {
  const host=useRef<HTMLDivElement>(null),term=useRef<Terminal|null>(null)
  const [error,setError]=useState('')
  const disabledRef=useRef(disabled);disabledRef.current=disabled
  const onSessionChangeRef=useRef(onSessionChange);onSessionChangeRef.current=onSessionChange
  const sessionRef=useRef(session);sessionRef.current=session
  const scopeKey=JSON.stringify([projectId,threadId,session.id])
  const currentKey=useRef(scopeKey);currentKey.current=scopeKey
  const generation=useRef(0),inputQueue=useRef(Promise.resolve()),inputFailed=useRef(false)
  const resizeRef=useRef<(()=>void)|null>(null)
  useEffect(()=>{
    if(!host.current)return
    const identity=++generation.current,scope={projectId,threadId}
    let view=views.get(scopeKey)
    if(!view){const terminal=new Terminal({cursorBlink:true,fontSize:14,lineHeight:1.25,letterSpacing:0,fontFamily:terminalFont(),scrollback:5000,theme:{background:'#181818',foreground:'#dfdfdf'},allowProposedApi:false}),addon=new FitAddon();terminal.loadAddon(addon);view={terminal,addon,seq:0,active:true,lastUsed:Date.now(),finished:false,inputFailed:false,error:'',deleted:false};views.set(scopeKey,view)}
    const cached=view,{terminal,addon}=cached;cached.active=true;cached.lastUsed=Date.now();trimViews()
    if(terminal.element)host.current.appendChild(terminal.element);else terminal.open(host.current)
    term.current=terminal;addon.fit();terminal.refresh(0,Math.max(0,terminal.rows-1));if(focusOnMount)terminal.focus();setError(cached.error)
    const appearance=()=>{terminal.options.fontFamily=terminalFont();terminal.options.theme=document.documentElement.dataset.theme==='light'?{background:'#ffffff',foreground:'#202020',cursor:'#202020',selectionBackground:'#3875d733'}:{background:'#181818',foreground:'#dfdfdf',cursor:'#eeeeee',selectionBackground:'#ffffff33',black:'#262626',red:'#e76b74',green:'#8fc78a',yellow:'#f5d34f',blue:'#3399ff',magenta:'#c792ea',cyan:'#67cbd4',white:'#d8d8d8',brightBlack:'#858585',brightRed:'#ff8088',brightGreen:'#b4df9c',brightYellow:'#ffe16b',brightBlue:'#73b5ff',brightMagenta:'#d9acff',brightCyan:'#92e0e8',brightWhite:'#ffffff'};resizeRef.current?.()}
    appearance();const appearanceObserver=new MutationObserver(appearance);appearanceObserver.observe(document.documentElement,{attributes:true,attributeFilter:['style','data-theme']})
    inputFailed.current=cached.inputFailed;inputQueue.current=Promise.resolve()
    let disposed=false,timer:ReturnType<typeof setTimeout>|undefined,resizeTimer:ReturnType<typeof setTimeout>|undefined
    const current=()=>!disposed&&!cached.deleted&&generation.current===identity&&currentKey.current===scopeKey
    const publishTitle=(value:string)=>{const title=value.replace(/[\u0000-\u001f\u007f-\u009f]/g,'').trim().slice(0,200);cached.title=title;if(current()&&sessionRef.current.title!==title)onSessionChangeRef.current?.({...sessionRef.current,title})}
    const onTitle=terminal.onTitleChange(publishTitle)
    if(cached.title)publishTitle(cached.title)
    const showError=(value:string)=>{cached.error=value;setError(value)}
    const path=`terminals/${encodeURIComponent(session.id)}`
    function send(bytes:Uint8Array) {
      if(!current()||disabledRef.current||inputFailed.current)return
      let binary='';for(const byte of bytes)binary+=String.fromCharCode(byte)
      const data=btoa(binary),input_id=crypto.randomUUID()
      inputQueue.current=inputQueue.current.then(async()=>{
        if(!current()||disabledRef.current||inputFailed.current)return
        try {await devApi(scope,`${path}/input`,devBody(scope,{root:session.root,data,input_id}))}
        catch(error) {inputFailed.current=true;cached.inputFailed=true;cached.error=`${error}。输入未自动重发；请重新连接并核对终端结果。`;if(current())showError(cached.error)}
      })
    }
    const onData=terminal.onData(data=>{const bytes=new TextEncoder().encode(data);for(let offset=0;offset<bytes.length;offset+=16384)send(bytes.slice(offset,offset+16384))})
    const onBinary=terminal.onBinary(data=>send(Uint8Array.from(data,character=>character.charCodeAt(0))))
    const focus=(event:Event)=>{if(current()&&(event as CustomEvent<{id:string}>).detail?.id===session.id)terminal.focus()}
    window.addEventListener('nexus:terminal-focus',focus)
    const resize=()=>{
      if(!current()||!host.current?.clientWidth||!host.current?.clientHeight)return
      addon.fit();clearTimeout(resizeTimer)
      resizeTimer=setTimeout(()=>{
        if(current()&&!disabledRef.current)void devApi(scope,`${path}/resize`,devBody(scope,{root:session.root,cols:terminal.cols,rows:terminal.rows})).catch(error=>{if(current())showError(String(error))})
      },100)
    }
    const observer=new ResizeObserver(resize);observer.observe(host.current);resize()
    resizeRef.current=resize
    async function poll() {
      if(!current())return
      try {
        const result=await devApi(scope,path,undefined,{after:String(cached.seq)})
        if(!current())return
        if(result.truncated){terminal.reset();terminal.writeln('[较早输出已释放，显示保留的最近输出]')}
        for(const chunk of result.chunks){terminal.write(Uint8Array.from(atob(chunk.data),character=>character.charCodeAt(0)));cached.seq=chunk.seq}
        if(result.finished){cached.finished=true;terminal.writeln(`\r\n[终端已退出：${result.exit_code??'未知'}]`);onSessionChangeRef.current?.({...sessionRef.current,running:false,exit_code:result.exit_code});return}
      } catch(error) {if(current())showError(String(error))}
      if(current())timer=setTimeout(()=>void poll(),200)
    }
    if(!cached.finished)void poll()
    return()=>{
      appearanceObserver.disconnect()
      disposed=true;generation.current++;clearTimeout(timer);clearTimeout(resizeTimer)
      window.removeEventListener('nexus:terminal-focus',focus);observer.disconnect();onData.dispose();onBinary.dispose();onTitle.dispose();cached.active=false;cached.lastUsed=Date.now();if(!cached.deleted)terminal.blur();trimViews()
      if(resizeRef.current===resize)resizeRef.current=null
      if(term.current===terminal)term.current=null
    }
  // Output/exit updates do not recreate the renderer. Remounting after hiding or
  // docking reuses the scoped renderer and continues from its last output seq.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  },[scopeKey])
  useEffect(()=>{if(!disabled)resizeRef.current?.()},[disabled])
  return <div className="terminal-content" data-terminal-id={session.id}>
    <div className="terminal-screen" ref={host}/>
    {error?<div className="dev-error" role="alert">{error}<button onClick={()=>{inputFailed.current=false;const view=views.get(scopeKey);if(view){view.inputFailed=false;view.error=''}setError('');term.current?.focus()}}>重新连接输入</button></div>:null}
  </div>
}
