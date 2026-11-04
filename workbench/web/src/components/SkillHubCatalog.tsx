import {useEffect, useRef, useState} from 'react'
import {Check, ChevronDown, Download, FileText, Plus, RefreshCw, X} from 'lucide-react'
import ReactMarkdown from 'react-markdown'
import {integrationApi, type Skill} from '../lib/integrations'
import './SkillHubCatalog.css'

type Item = {coordinate:string; slug:string; name:string; description:string; version:string; author:string; category:string; requires_api_key:boolean; downloads:number; overview?:string; changelog?:string}
type Category = {key:string; name:string}
type Listing = {items:Item[]; total:number; page:number; has_more:boolean}
type Preview = {preview_id:string; content:string; files:{path:string; size:number}[]; archive_sha256:string; item:Item}
type Props = {query:string; installed:Skill[]; projectId:string; projectLocked:boolean; onInstalled:()=>Promise<void>; onManage:()=>void}
const message = (error:unknown) => error instanceof Error ? error.message : '无法读取 SkillHub，请重试。'

export function SkillHubCatalog({query, installed, projectId, projectLocked, onInstalled, onManage}:Props) {
  const [categories, setCategories] = useState<Category[]>([])
  const [category, setCategory] = useState('')
  const [listing, setListing] = useState<Listing>({items:[],total:0,page:1,has_more:false})
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [categoryError, setCategoryError] = useState('')
  const [retry, setRetry] = useState(0)
  const [selected, setSelected] = useState<Item|null>(null)
  const request = useRef(0)
  const active = useRef<AbortController|null>(null)
  const trigger = useRef<HTMLButtonElement|null>(null)
  useEffect(() => {
    const controller = new AbortController()
    setCategoryError('')
    void integrationApi<{items:Category[]}>('/skillhub/categories',{signal:controller.signal})
      .then(value => {if (!Array.isArray(value.items)) throw new Error('技能分类返回格式无效。'); if (!controller.signal.aborted) setCategories(value.items)})
      .catch(error => {if (!controller.signal.aborted) setCategoryError(message(error))})
    return () => controller.abort()
  }, [retry])

  async function load(page:number, epoch:number, controller:AbortController) {
    const params = new URLSearchParams({query,category,page:String(page)})
    try {
      const value = await integrationApi<Listing>('/skillhub/catalog?' + params,{signal:controller.signal})
      if (!Array.isArray(value.items) || typeof value.total !== 'number' || typeof value.page !== 'number') throw new Error('技能目录返回格式无效。')
      if (request.current !== epoch || controller.signal.aborted) return
      setListing(previous => ({...value,items:page===1 ? value.items : [...previous.items,...value.items.filter(s=>!previous.items.some(old=>old.coordinate===s.coordinate))]}))
    } catch (error) {
      if (request.current === epoch && !controller.signal.aborted) setError(message(error))
    } finally {
      if (request.current === epoch && !controller.signal.aborted) setLoading(false)
    }
  }
  useEffect(() => {
    const epoch = ++request.current
    const controller = new AbortController()
    active.current?.abort(); active.current = controller
    setLoading(true); setError(''); setListing({items:[],total:0,page:1,has_more:false})
    const timer = setTimeout(() => void load(1,epoch,controller),250)
    return () => {clearTimeout(timer); controller.abort()}
  }, [query,category,retry])
  const more = () => {
    if (loading || !listing.has_more) return
    active.current?.abort()
    const controller = new AbortController(); active.current = controller
    setLoading(true); setError(''); void load(listing.page+1,++request.current,controller)
  }
  return <section className="skillhub-catalog" aria-label="技能发现">
    <div className="skillhub-categories" aria-label="技能分类"><button aria-pressed={!category} onClick={()=>setCategory('')}>全部</button>{categories.map(c=><button key={c.key} aria-pressed={category===c.key} onClick={()=>setCategory(c.key)}>{c.name}</button>)}</div>
    {categoryError ? <p className="skillhub-error" role="alert">分类暂不可用：{categoryError}<button onClick={()=>setRetry(v=>v+1)}>重试</button></p> : null}
    <div className="skillhub-section-heading"><h2>{query ? '搜索结果' : category ? categories.find(c=>c.key===category)?.name || '分类技能' : '为工作添加技能'}</h2><span>SkillHub{!loading || listing.items.length ? ` · ${listing.total.toLocaleString()} 个技能` : ''}</span></div>
    {error ? <p className="skillhub-error" role="alert">{error}<button onClick={()=>setRetry(v=>v+1)}>重试</button></p> : null}
    <div className="skillhub-list" aria-busy={loading}>
      {listing.items.map(item=>{
        const isInstalled = installed.some(s=>s.coordinate===item.coordinate)
        const open = (button:HTMLButtonElement) => {trigger.current=button; setSelected(item)}
        return <article className="skillhub-entry" key={item.coordinate}>
          <div className="skillhub-icon"><FileText size={21}/></div>
          <div className="skillhub-entry-copy"><h3><button onClick={e=>open(e.currentTarget)}>{item.name}</button></h3><p>{item.description || '查看技能的使用说明。'}</p><span>SkillHub · {item.author || item.coordinate}{item.requires_api_key ? ' · 需要 API Key' : ''}</span></div>
          <button className="skillhub-entry-action" aria-label={(isInstalled?'管理':'查看并安装')+' '+item.name} onClick={e=>isInstalled?onManage():open(e.currentTarget)}>{isInstalled?<Check size={20}/>:<Plus size={21}/>}</button>
        </article>
      })}
    </div>
    {loading ? <p role="status" className="skillhub-loading"><RefreshCw size={14}/>正在读取 SkillHub…</p> : !error && !listing.items.length ? <p className="skillhub-loading">没有匹配的技能，试试其他关键词或分类。</p> : null}
    {listing.has_more ? <button className="integration-button skillhub-more" disabled={loading} onClick={more}><ChevronDown size={15}/>加载更多</button> : null}
    {selected ? <SkillHubDialog key={selected.coordinate} item={selected} installed={installed.some(s=>s.coordinate===selected.coordinate)} projectId={projectId} projectLocked={projectLocked} onManage={onManage} onInstalled={onInstalled} onClose={()=>{setSelected(null); trigger.current?.focus()}}/> : null}
  </section>
}

function SkillHubDialog({item, installed, projectId, projectLocked, onInstalled, onManage, onClose}:{item:Item; installed:boolean; projectId:string; projectLocked:boolean; onInstalled:()=>Promise<void>; onManage:()=>void; onClose:()=>void}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const controller = useRef(new AbortController())
  const [detail, setDetail] = useState<Item|null>(null)
  const [preview, setPreview] = useState<Preview|null>(null)
  const [tab, setTab] = useState<'overview'|'files'>('overview')
  const [scope, setScope] = useState('global')
  const [busy, setBusy] = useState(false)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [retry, setRetry] = useState(0)
  const [saved, setSaved] = useState(false)
  useEffect(() => {
    dialog.current?.showModal()
    const request = new AbortController(); controller.current=request
    setLoading(true); setError('')
    void integrationApi<Item>('/skillhub/details?' + new URLSearchParams({coordinate:item.coordinate}),{signal:request.signal})
      .then(value=>{if (value.coordinate !== item.coordinate || typeof value.version !== 'string') throw new Error('技能详情返回格式无效。'); if (!request.signal.aborted) setDetail(value)})
      .catch(error=>{if (!request.signal.aborted) setError(message(error))})
      .finally(()=>{if (!request.signal.aborted) setLoading(false)})
    return ()=>request.abort()
  }, [item.coordinate,retry])
  const readPackage = async () => {
    if (busy || !detail) return
    setBusy(true); setError('')
    try {
      const value = await integrationApi<Preview>('/skillhub/prepare',{method:'POST',signal:controller.current.signal,body:JSON.stringify({coordinate:item.coordinate,version:detail.version})})
      if (!value.preview_id || !Array.isArray(value.files) || typeof value.content !== 'string') throw new Error('技能包预览返回格式无效。')
      setPreview(value); setTab('files')
    } catch (error) {if (!controller.current.signal.aborted) setError(message(error))}
    finally {if (!controller.current.signal.aborted) setBusy(false)}
  }
  const install = async () => {
    if (!preview || busy) return
    setBusy(true); setError('')
    let committed = false
    try {
      await integrationApi('/skillhub/install',{method:'POST',signal:controller.current.signal,body:JSON.stringify({preview_id:preview.preview_id,workspace_id:scope==='project'?projectId:null})})
      committed=true; setSaved(true)
      await onInstalled(); onClose()
    } catch (error) {if (!controller.current.signal.aborted) setError((committed?'技能已安装，刷新列表失败：':'')+message(error))}
    finally {if (!controller.current.signal.aborted) setBusy(false)}
  }
  const current = detail || item
  return <dialog ref={dialog} className="integration-dialog skillhub-drawer" aria-labelledby="skillhub-detail-title" onCancel={event=>{event.preventDefault(); if (!busy) onClose()}}>
    <header><div><span className="skillhub-detail-source">SkillHub · 第三方技能</span><h2 id="skillhub-detail-title">{current.name}</h2></div><button className="icon-button" aria-label="关闭 SkillHub 详情" disabled={busy} onClick={onClose}><X size={18}/></button></header>
    <p className="skillhub-detail-description">{current.description}</p>
    <dl className="skillhub-metadata"><dt>作者</dt><dd>{current.author || '未提供'}</dd><dt>版本</dt><dd>{current.version || '未提供'}</dd><dt>技能标识</dt><dd>{current.coordinate}</dd><dt>运行条件</dt><dd>{current.requires_api_key?'需要配置服务 API Key，请查看技能说明。':'依赖和适用平台见技能说明。'}</dd></dl>
    {loading ? <p role="status">正在读取技能详情…</p> : null}
    {error ? <p className="skillhub-error" role="alert">{error}{!busy?<button onClick={()=>{setPreview(null);setRetry(v=>v+1)}}>刷新详情</button>:null}</p> : null}
    <div className="integrations-tabs skillhub-detail-tabs" role="tablist" aria-label="技能详情内容"><button role="tab" aria-selected={tab==='overview'} onClick={()=>setTab('overview')}>介绍</button><button role="tab" aria-selected={tab==='files'} disabled={busy||!detail} onClick={()=>{setTab('files');if(!preview)void readPackage()}}>文件与说明</button></div>
    {tab==='overview' ? <div className="skillhub-markdown"><ReactMarkdown skipHtml>{current.overview || current.description}</ReactMarkdown>{current.changelog?<><h3>版本说明</h3><p>{current.changelog}</p></>:null}</div> : preview ? <><ul className="skillhub-files" aria-label="技能包文件">{preview.files.filter(f=>!f.path.startsWith('.codex-plugin/')).map(file=><li key={file.path}><FileText size={14}/><span>{file.path}</span><span>{file.size.toLocaleString()} B</span></li>)}</ul><details className="skillhub-instructions" open><summary>SKILL.md</summary><pre>{preview.content}</pre></details></> : <p role="status">{busy?'正在下载技能包…':'读取技能包后查看文件。'}</p>}
    {!installed && !saved ? <label className="skillhub-install-scope">安装范围<select aria-label="SkillHub 安装范围" disabled={busy} value={scope} onChange={e=>setScope(e.target.value)}><option value="global">所有项目（个人）</option><option value="project" disabled={projectLocked}>仅当前项目</option></select></label> : null}
    <footer><span className="skillhub-install-note">{busy?'正在处理…':preview?'安装将保存上述文件；依赖按技能说明配置。':'安装前可查看完整技能包。'}</span>{installed||saved ? <button className="integration-button primary" onClick={()=>{onManage();onClose()}}>管理已安装技能</button> : <button className="integration-button primary" disabled={busy||loading||!detail?.version} onClick={()=>void(preview?install():readPackage())}><Download size={15}/>{busy?'正在处理…':preview?'安装':'查看并安装'}</button>}</footer>
  </dialog>
}
