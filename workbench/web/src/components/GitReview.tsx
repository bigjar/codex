import { useEffect, useRef, useState } from 'react'
import {GitDelivery} from './GitDelivery'
import { ReviewSources, type ReviewSource } from './ReviewSources'
import { devApi, devBody, diffLines } from '../lib/developer'

type GitFile={path:string;index:string;worktree:string;untracked:boolean;conflict:boolean}
type GitStatus={root:string;branch:string;files:GitFile[];hidden:number}
type Comment={id:string;line:number;side:'old'|'new';text:string;stale:boolean}
type Preview={root:string;path:string;staged:boolean;diff:string;digest:string;status:GitStatus;comments:Comment[];conflict:boolean;hunks?:{id:string;line:number}[];source_id?:string;source?:ReviewSource;limited?:boolean}
export function GitReview({projectId,threadId,disabled,onReview,openRequest}: {projectId:string;threadId:string|null;disabled:boolean;onReview:(prompt:string)=>void;openRequest?:{path:string;nonce:number}}) {
  const scope={projectId,threadId}
  const [status,setStatus]=useState<GitStatus|null>(null),[path,setPath]=useState(''),[staged,setStaged]=useState(false),[preview,setPreview]=useState<Preview|null>(null)
  const [error,setError]=useState(''),[busy,setBusy]=useState(false),[refresh,setRefresh]=useState(0)
  const [anchor,setAnchor]=useState<{line:number;side:'old'|'new'}|null>(null),[comment,setComment]=useState('')
  const [sourceId,setSourceId]=useState(''),[source,setSource]=useState<ReviewSource|null>(null),[sourceEpoch,setSourceEpoch]=useState(0)
  const selection=useRef(0)
  const openedRequest=useRef<number|undefined>(undefined)
  useEffect(()=>{if(!openRequest||openedRequest.current===openRequest.nonce||openRequest.path&&!status)return;openedRequest.current=openRequest.nonce;setSourceId('');setPath(openRequest.path);const file=status?.files.find(file=>file.path===openRequest.path);setStaged(!!file&&file.index!==' '&&file.worktree===' ');setError('')},[openRequest,status])
  useEffect(()=>{let live=true;setSource(previous=>previous?.id===sourceId?previous:null);if(sourceId)devApi(scope,`git/sources/${sourceId}`).then(v=>{if(live)setSource(v)}).catch(e=>{if(live)setError(String(e))});return()=>{live=false}},[sourceId,refresh,sourceEpoch,projectId,threadId])
  useEffect(()=>{let active=true;setError('');devApi(scope,'git').then(value=>{if(active)setStatus(value)}).catch(e=>{if(active)setError(String(e))});return()=>{active=false}},[projectId,threadId,refresh])
  useEffect(()=>{
    const identity=++selection.current;setPreview(null);setAnchor(null);setComment('')
    if(!path)return
    devApi(scope,sourceId?`git/sources/${sourceId}/diff`:'git/diff',undefined,{path,staged:String(staged)}).then(value=>{if(selection.current===identity){setPreview(value);if(value.status)setStatus(value.status);if(value.source)setSource(value.source)}}).catch(e=>{if(selection.current===identity)setError(String(e))})
    return()=>{selection.current++}
  },[projectId,threadId,path,staged,refresh,sourceId,sourceEpoch])
  async function stage(hunkId?:string){if(!preview)return;setBusy(true);setError('');try{setStatus(await devApi(scope,hunkId?'git/hunk':'git/stage',devBody(scope,{root:preview.root,path:preview.path,digest:preview.digest,staged:preview.staged,hunk_id:hunkId})));setRefresh(v=>v+1)}catch(e){setError(String(e))}finally{setBusy(false)}}
  async function addComment(){if(!preview||!anchor||!comment.trim())return;setBusy(true);setError('');try{await devApi(scope,'git/comments',devBody(scope,{root:preview.root,path,digest:preview.digest,staged,source_id:sourceId||undefined,...anchor,text:comment}));setComment('');setRefresh(v=>v+1)}catch(e){setError(String(e))}finally{setBusy(false)}}
  async function removeComment(id:string){setBusy(true);try{await devApi(scope,`git/comments/${encodeURIComponent(id)}`,{method:'DELETE'});setRefresh(v=>v+1)}catch(e){setError(String(e))}finally{setBusy(false)}}
  const rows=preview?diffLines(preview.diff):[]
  const review=()=>{if(!preview)return;onReview(preview.source_id&&!threadId?`请审查以下 Git 评审快照，文件 ${path}，base=${source?.base_sha}，head=${source?.head_sha}，PR=${source?.url||'无'}，读取时间=${source?.fetched_at||'本地 Git'}。${preview.limited?'补丁不完整，不能据此做完整评审。':''}此快照来自新任务草稿；请核对相关代码并给出行号证据。\n\n${preview.diff.slice(0,16000)}${preview.diff.length>16000?'\n[快照截断]':''}\n${preview.comments.filter(c=>!c.stale).map(c=>`${c.side} 行 ${c.line}: ${c.text}`).join('\n')}`:preview.source_id?`请调用 read_git_review，source_id=${preview.source_id}、path=${path}，审查${source?.kind==='pr'?'已关联 PR 快照':'Git 比较差异'}及本地行级意见。核对 base/head SHA，PR 以 fetched_at 标明快照时间；检查缺陷、回归风险和必要测试，提供文件及行号证据。保留现有文件，不提交远端评审。`: `请审查当前工作目录 ${preview.root} 中 ${path} 的${staged?'已暂存':'未暂存'}差异。先用工具读取最新 Git diff 和相关文件，检查缺陷、回归风险与必要测试，并提供文件及行号证据。保留现有修改。\n${preview.comments.filter(c=>!c.stale).map(c=>`评审意见 ${c.side==='new'?'新':'旧'}行 ${c.line}：${c.text}`).join('\n')}`)}
  return <div className="git-workspace"><GitDelivery scope={scope} root={status?.root||''} disabled={disabled} onChange={()=>setRefresh(v=>v+1)}/><ReviewSources scope={scope} root={status?.root||''} selected={sourceId} onError={setError} onSelect={id=>{setSourceId(id);setPath('');setError('');setSourceEpoch(v=>v+1)}}/><section className="git-review" aria-label="Git 差异与评审">
    <aside className="git-files"><div className="dev-toolbar"><strong>变更</strong><button disabled={busy} aria-label="刷新 Git 差异" onClick={()=>{setError('');setRefresh(v=>v+1)}}>↻</button></div><small>{status?.branch}</small>
      {sourceId?<><h3>{source?.title||'正在读取差异…'}</h3><small>{source?.base_sha?.slice(0,12)} → {source?.head_sha?.slice(0,12)}</small>{source?.url?<a href={source.url} target="_blank" rel="noreferrer">打开 PR · {source.state}</a>:null}{source?.fetched_at?<small>快照读取于 {new Date(source.fetched_at).toLocaleString()}</small>:null}{source?.files.map(file=><button className={`git-file ${path===file.path?'selected':''}`} key={file.path} onClick={()=>{setPath(file.path);setStaged(false)}}>{file.path}</button>)}</>:null}
      {!sourceId?[false,true].map(indexed=><div key={String(indexed)}><h3>{indexed?'已暂存':'未暂存'}</h3>{status?.files.filter(f=>indexed?f.index!==' '&&!f.untracked:f.worktree!==' '||f.untracked).map(file=><button className={`git-file ${file.path===path&&staged===indexed?'selected':''}`} key={file.path} title={file.path} disabled={busy} onClick={()=>{setPath(file.path);setStaged(indexed);setError('')}}><span>{file.conflict?'!':file.untracked?'?':indexed?file.index:file.worktree}</span>{file.path}</button>)}</div>):null}
      {!sourceId&&status&&!status.files.length?<p>工作目录没有变更</p>:null}{(sourceId?source?.hidden:status?.hidden)?<small>{sourceId?source?.hidden:status?.hidden} 个受保护或非 UTF-8 路径未显示</small>:null}
    </aside>
    <div className="git-detail"><div className="dev-toolbar"><span title={preview?.root}>{path||'选择文件查看差异'}</span>{preview?<>{!sourceId?<button disabled={busy||disabled||preview.conflict||!preview.diff} onClick={()=>void stage()}>{staged?'取消暂存':'暂存文件'}</button>:null}<button disabled={busy||disabled||!preview.diff} onClick={review}>交给 Codex 审查</button></>:null}</div>
      {preview?<div className="diff-scroll">{preview.limited?<p className="dev-notice">此文件没有完整文本补丁，请在 GitHub 查看。</p>:null}{preview.conflict?<p className="dev-error">文件含合并冲突；解决后再暂存。</p>:null}{!preview.diff?<p>此侧没有差异，请刷新或选择其他文件。</p>:rows.slice(0,10000).map((line,index)=><div key={index} className={`diff-line diff-line--${line.kind}`}><button disabled={!line.old||preview.limited} aria-label={line.old?`评审旧行 ${line.old}`:'无旧行'} onClick={()=>setAnchor({line:line.old!,side:'old'})}>{line.old||''}</button><button disabled={!line.next||preview.limited} aria-label={line.next?`评审新行 ${line.next}`:'无新行'} onClick={()=>setAnchor({line:line.next!,side:'new'})}>{line.next||''}</button><code>{line.text}</code>{!sourceId&&preview.hunks?.find(h=>h.line===index)?<button className="hunk-action" disabled={busy||disabled||preview.conflict} onClick={()=>void stage(preview.hunks!.find(h=>h.line===index)!.id)}>{staged?'取消暂存此块':'暂存此块'}</button>:null}</div>)}{rows.length>10000?<p className="dev-notice">差异过长，仅显示前 10000 行；可用本机 Git 查看完整差异。</p>:null}</div>:<div className="dev-empty">选择左侧文件查看差异。<small>点击行号添加评审意见；暂存操作保留工作文件。</small></div>}
      {anchor?<form className="review-form" onSubmit={e=>{e.preventDefault();void addComment()}}><label>{anchor.side==='new'?'新':'旧'}文件第 {anchor.line} 行<textarea aria-label="行级评审意见" value={comment} maxLength={2000} onChange={e=>setComment(e.target.value)}/></label><button type="submit" disabled={busy||!comment.trim()}>保存评审意见</button><button type="button" onClick={()=>setAnchor(null)}>取消</button></form>:null}
      {preview?.comments.length?<div className="review-comments">{preview.comments.map(item=><article key={item.id}><strong>{item.side==='new'?'新':'旧'}行 {item.line}{item.stale?' · 差异已变化':''}</strong><p>{item.text}</p><button disabled={busy} onClick={()=>void removeComment(item.id)}>删除意见</button></article>)}</div>:null}
      {error?<p className="dev-error" role="alert">{error}</p>:null}
    </div>
  </section></div>
}
