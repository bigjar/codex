import {useEffect,useRef,useState} from 'react'
import {Check,Copy,Pencil,RotateCcw} from 'lucide-react'

export function MessageActions({content,role,createdAt,retryDisabled,onRetry}:{content:string;role:'user'|'assistant';createdAt?:string;retryDisabled:boolean;onRetry:()=>void}){
  const [feedback,setFeedback]=useState<'copied'|'error'|null>(null)
  const alive=useRef(true),attempt=useRef(0),timer=useRef<ReturnType<typeof setTimeout>|undefined>(undefined)
  useEffect(()=>{alive.current=true;return()=>{alive.current=false;attempt.current++;clearTimeout(timer.current)}},[])
  const date=createdAt?new Date(createdAt):null
  const validDate=date&&Number.isFinite(date.getTime())?date:null
  async function copy(){
    const current=++attempt.current
    clearTimeout(timer.current)
    try{await navigator.clipboard.writeText(content);if(alive.current&&current===attempt.current)setFeedback('copied')}
    catch{if(alive.current&&current===attempt.current)setFeedback('error')}
    if(alive.current&&current===attempt.current)timer.current=setTimeout(()=>setFeedback(null),2500)
  }
  const copyLabel=role==='user'?'复制用户消息':'复制助手回复',retryLabel=role==='user'?'编辑并重发':'重新生成'
  return <div className={`message-actions message-actions--${role}`}>
    {role==='user'&&validDate?<time dateTime={createdAt} title={validDate.toLocaleString()}>{validDate.toLocaleTimeString([],{hour:'2-digit',minute:'2-digit',hour12:false})}</time>:null}
    <button type="button" aria-label={copyLabel} title={feedback==='copied'?'已复制':copyLabel} onClick={()=>void copy()}>{feedback==='copied'?<Check size={16}/>:<Copy size={16}/>}</button>
    <button type="button" aria-label={retryLabel} title={retryLabel} disabled={retryDisabled} onClick={onRetry}>{role==='user'?<Pencil size={16}/>:<RotateCcw size={16}/>}</button>
    {feedback?<span role={feedback==='error'?'alert':'status'} className="message-action-feedback">{feedback==='copied'?'已复制':'复制失败，请选择文本复制。'}</span>:null}
  </div>
}
