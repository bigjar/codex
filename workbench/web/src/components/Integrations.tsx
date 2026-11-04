import {PluginHooks} from './PluginHooks'
import {PluginSources} from './PluginSources'
import {SkillHubCatalog} from './SkillHubCatalog'
import { useEffect, useRef, useState } from 'react'
import { BookOpen, Check, FileText, Package, Plus, RefreshCw, Search, Upload, X } from 'lucide-react'
import type { Project } from './ProjectFiles'
import { integrationApi, type Connector, type Plugin, type PluginList, type Skill, type SkillList } from '../lib/integrations'
import {McpFields,McpAuthorization,McpLaunchRecord,PluginOperations,mcpConfiguration,mcpBody} from './McpConfiguration'
import '../integrations.css'

type Page = 'skills' | 'plugins'
type Props = {page: Page; projectId: string; projects: Project[]; projectLocked: boolean; onPage: (page: Page) => void}
const projectQuery = (id: string | null) => id === null ? '' : '?workspace_id=' + encodeURIComponent(id)
const pluginPath = (id: string) => '/plugins/' + encodeURIComponent(id)
const sourceLabel = (skill: Skill) => skill.source === 'skillhub' ? `SkillHub · ${skill.version || ''}` : skill.source === 'local' ? '项目技能' : skill.source === 'imported' ? '独立技能' : `来自插件 · ${skill.plugin_name}`

export function ActivePlugins({plugins, onManage}: {plugins: Plugin[]; onManage: () => void}) {
  const names = plugins.filter(p => p.enabled && p.ready).map(p => p.name)
  return <div className="active-plugins"><span title={names.join('、')}>{names.length ? `已启用 · ${names.join('、')}` : '添加插件或技能'}</span><button onClick={onManage}>管理扩展</button></div>
}

export function Integrations({page, projectId, projects, projectLocked, onPage}: Props) {
  const [scope, setScope] = useState<string | null>(null)
  const [connections, setConnections] = useState<Connector[]>([])
  const [plugins, setPlugins] = useState<PluginList>({installed: [], catalog: [], errors: []})
  const [skills, setSkills] = useState<SkillList>({skills: [], errors: []})
  const [tab, setTab] = useState<'installed' | 'catalog'>('installed')
  const [skillSource, setSkillSource] = useState('all')
  const [skillTab, setSkillTab] = useState<'discover' | 'installed'>('discover')
  const [query, setQuery] = useState('')
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [busy, setBusy] = useState('')
  const [loaded, setLoaded] = useState(false)
  const [adding, setAdding] = useState(false)
  const [editing, setEditing] = useState<string | null>(null)
  const [importing, setImporting] = useState(false)
  const [inspecting, setInspecting] = useState<Skill | null>(null)
  const generation = useRef(0)

  const refresh = async () => {
    const epoch = ++generation.current
    const [c, p, s] = await Promise.all([
      integrationApi<{connectors: Connector[]}>('/connectors'),
      integrationApi<PluginList>('/plugins' + projectQuery(scope)),
      integrationApi<SkillList>('/skills' + projectQuery(scope) + (scope === null ? '?context_workspace_id=' + encodeURIComponent(projectId) : '')),
    ])
    if (generation.current === epoch) {setConnections(c.connectors); setPlugins(p); setSkills(s); setLoaded(true)}
  }
  useEffect(() => {
    void refresh().catch(e => setError(String(e.message || e)))
    return () => {generation.current++}
  }, [projectId, scope])

  const act = async (id: string, operation: () => Promise<unknown>, message = '') => {
    if (busy) return
    setBusy(id); setError(''); setNotice('')
    try {await operation(); await refresh(); setNotice(message)}
    catch (e) {setError(e instanceof Error ? e.message : '操作失败'); try {await refresh()} catch { /* Retain the original failure. */ }}
    finally {setBusy('')}
  }
  const changeScope = (next: string | null) => {setScope(next); setTab('installed'); setLoaded(false); setEditing(null); setError(''); setNotice('')}
  const configure = (plugin: Plugin, enabled: boolean | null) => act(plugin.id, () => integrationApi(pluginPath(plugin.id) + projectQuery(scope), {method: 'PATCH', body: JSON.stringify({enabled})}), enabled === null ? '已恢复继承全局配置。' : scope === null ? enabled ? '插件已全局启用，新任务会加载此能力。' : '插件已全局停用。' : '已更新此项目的覆盖设置。')
  const visiblePlugins = plugins.installed.filter(p => !p.local && p.source !== 'skill-import')
  const installedIds = new Set(visiblePlugins.map(p => p.id))
  const items = (tab === 'installed' ? visiblePlugins : plugins.catalog).filter(p => (p.name + p.description).toLowerCase().includes(query.toLowerCase()))
  const skillItems = skills.skills.filter(s => (skillSource === 'all' || s.source === skillSource) && (s.name + (s.display_name || '') + s.description + (s.plugin_name || '')).toLowerCase().includes(query.toLowerCase()))
  const selectedPlugin = scope === null ? plugins.installed.find(p => p.id === editing) : undefined
  const configureSkill = (skill: Skill, enabled: boolean | null) => act(skill.id, () => integrationApi('/skills/' + encodeURIComponent(skill.id) + projectQuery(skill.source === 'local' || skill.scope === 'project' ? skill.workspace_id || scope || projectId : scope), {method: 'PATCH', body: JSON.stringify({enabled})}), enabled === null ? '已恢复继承全局技能设置。' : skill.source === 'local' ? '已更新所属项目的技能状态。' : scope === null ? '已更新技能的全局状态。' : '已更新此项目的技能覆盖。')
  const kindLabel = (p: Plugin) => p.kind === 'tools' ? '服务工具' : p.kind === 'bundle' ? '工具与技能' : '技能包'

  return <div className={'integrations-page' + (page === 'skills' ? ' skills-page' : '')}>
    <div className="integrations-heading">
      <div><p className="integrations-eyebrow">自定义</p><h1>{page === 'skills' ? '技能' : '插件'}</h1><p>{page === 'skills' ? '管理任务流程与使用说明，让 Agent 按你的方式完成工作。' : '安装能力包，连接服务，让 Agent 使用你的工具与技能。'}</p></div>
      <div className="integrations-heading-actions">
        <button disabled={!!busy} className="integration-button" onClick={() => void act('refresh', async () => {})} aria-label="刷新扩展"><RefreshCw size={15} /></button>
        {page === 'plugins' && scope === null ? <button className="integration-button primary" disabled={!!busy} onClick={() => setAdding(true)}><Plus size={16} />添加 MCP 插件</button> : null}
        {page === 'plugins' && scope === null ? <button className="integration-button" disabled={!!busy} onClick={()=>{setBusy('reconcile');setError('');void integrationApi('/reconcile',{method:'POST'}).then(async()=>{await refresh();setNotice('已有插件已接入官方生命周期，原开关和记录保留。')}).catch(error=>setError(String(error))).finally(()=>setBusy(''))}}>同步官方插件状态</button> : null}
        <button className="integration-button" disabled={!!busy || scope !== null} onClick={() => setImporting(true)}><Upload size={16} />{page === 'skills' ? '导入技能' : '导入插件'}</button>
      </div>
    </div>
    <div className="integrations-toolbar">
      {page === 'plugins' ? <div className="integrations-tabs" role="tablist" aria-label="插件列表"><button role="tab" aria-selected={tab === 'installed'} onClick={() => setTab('installed')}>已安装 <span>{visiblePlugins.length}</span></button><button role="tab" aria-selected={tab === 'catalog'} onClick={() => setTab('catalog')}>插件目录</button></div> : <div className="integrations-tabs" role="tablist" aria-label="技能列表"><button role="tab" aria-selected={skillTab === 'discover'} onClick={() => {setSkillTab('discover'); if (!['all','skillhub'].includes(skillSource)) setSkillSource('all')}}>发现</button><button role="tab" aria-selected={skillTab === 'installed'} onClick={() => setSkillTab('installed')}>已安装 <span>{skills.skills.length}</span></button></div>}
      <label className="integrations-search"><Search size={15} /><input aria-label="搜索扩展" placeholder={page === 'skills' ? '搜索技能…' : '搜索插件…'} value={query} onChange={e => setQuery(e.target.value)} /></label>
    </div>
    {page === 'skills' ? <label className="integration-source-filter skill-source-select">来源<select aria-label="技能来源" value={skillSource} onChange={e => {setSkillSource(e.target.value); if (!['all','skillhub'].includes(e.target.value)) setSkillTab('installed')}}><option value="all">全部来源</option><option value="skillhub">SkillHub</option><option value="local">项目技能</option><option value="imported">独立技能</option><option value="plugin">插件提供</option></select></label> : null}
    {page === 'plugins' || skillTab === 'installed' ? <>
    <p className="integration-scope-note">{scope === null ? '插件、服务授权和导入技能默认全局可用。项目目录技能仅用于所属项目。' : '正在查看项目覆盖。全局停用优先，项目可停用能力或恢复继承。'}</p>
    <details className="integration-project-overrides"><summary>项目覆盖（可选）</summary><div className="integration-project"><label>查看范围<select aria-label="扩展管理范围" value={scope || ''} disabled={!!busy || projectLocked} onChange={e => changeScope(e.target.value || null)}><option value="">全局设置</option>{projects.filter(p => !p.closed).map(p => <option value={p.id} key={p.id}>{p.name} · 项目覆盖</option>)}</select></label>{scope ? <button className="integration-button" onClick={() => changeScope(null)}>返回全局设置</button> : <span>项目默认继承全局，仅在需要时单独停用。</span>}</div></details>
    </> : null}
    {error ? <p className="error-box" role="alert">{error}<button className="integration-button" onClick={() => void act('retry', async () => {})}>重试</button></p> : null}
    {notice ? <p className="integration-notice" role="status"><Check size={15} />{notice}</p> : null}
    {!loaded && !error ? <p role="status">正在加载扩展…</p> : null}
    {page === 'plugins' ? <>
      <div className="integration-grid">{(loaded ? items : []).map(p => <article className="integration-card" key={p.id}>
        <div className="integration-card-top"><div className={'integration-icon ' + (p.kind === 'skill' ? 'skill' : '')}>{p.kind === 'skill' ? <BookOpen size={22} /> : <Package size={22} />}</div><div><h2>{p.name}</h2><span className="integration-card-meta">{kindLabel(p)} · {p.version}</span></div>{tab === 'installed' ? <span className={'integration-badge ' + (p.enabled && p.ready ? 'ready' : '')}>{p.enabled ? p.ready ? '已启用' : '待连接' : '已停用'}</span> : null}</div>
        <p>{p.description || '此插件未提供描述。'}</p>{scope === null && !!p.override_count ? <p className="integration-card-meta">项目覆盖 · {p.override_count} 个，可在高级选项中恢复继承</p> : null}
        {p.connection ? <p className="integration-card-meta">{(p.connections||[p.connection]).filter(c=>c.connected).length}/{(p.connections||[p.connection]).length} 个服务已连接 · {(p.connections||[p.connection]).filter(c=>c.connected).reduce((n,c)=>n+c.tools.length,0)} 个工具</p> : null}
        {p.connection?.error ? <p className="integration-inline-error">{p.connection.error}</p> : null}
        {p.skills?.length ? <details className="integration-skills"><summary>包含 {p.skills.length} 个技能</summary>{p.skills.map(s => <p key={s.name}><strong>{s.name}</strong><br />{s.description}</p>)}<button className="integration-button" onClick={() => onPage('skills')}>在技能页管理</button></details> : null}
        <div className="integration-card-actions">{tab === 'catalog' ? <button className="integration-button primary" disabled={!!busy || scope !== null || installedIds.has(p.id)} onClick={() => void act(p.id, () => integrationApi('/plugins', {method: 'POST', body: JSON.stringify({catalog_id: p.id})}), '插件已安装并全局启用。')}>{installedIds.has(p.id) ? '已安装' : '安装'}</button> : <>
          {(p.connector||p.package||p.kind==='tools') && scope === null ? <button className="integration-button" disabled={!!busy} onClick={() => setEditing(p.id)}>{p.connection ? '插件设置' : '连接服务'}</button> : null}
          {scope === null ? <button className={'integration-button ' + (!p.enabled ? 'primary' : '')} disabled={!!busy} onClick={() => void configure(p, !p.enabled)}>{p.enabled ? '停用' : '启用'}</button> : <>{p.enabled ? <button className="integration-button" disabled={!!busy} onClick={() => void configure(p, false)}>停用此项目</button> : null}{p.overridden ? <button className="integration-button" disabled={!!busy} onClick={() => void configure(p, null)}>恢复继承</button> : <span className="integration-card-meta">继承全局{p.global_enabled === false ? ' · 全局已停用' : ''}</span>}</>}
          <button className="integration-button danger" disabled={!!busy || scope !== null} onClick={() => {if (window.confirm(`卸载“${p.name}”？这会停用所有项目中的此插件。`)) void act(p.id, () => integrationApi(pluginPath(p.id), {method: 'DELETE'}))}}>卸载</button>
        </>}</div>
      </article>)}</div>
      {loaded && !items.length ? <div className="integration-empty"><Package size={36} /><h2>{query ? '没有匹配的插件' : '添加你的第一项插件能力'}</h2><p>{query ? '试试其他关键词。' : '从目录安装技能包，或添加自己的 MCP 服务插件。服务配置和授权在插件内完成，安装后全局使用。'}</p>{!query ? <button className="integration-button primary" onClick={() => setTab('catalog')}>浏览插件目录</button> : null}</div> : null}
    </> : skillTab === 'discover' ? <SkillHubCatalog query={query} installed={skills.skills} projectId={scope || projectId} projectLocked={projectLocked} onInstalled={async () => {await refresh(); setSkillTab('installed'); setSkillSource('all'); setQuery(''); setNotice('技能已安装，可在这里管理启停和项目覆盖。')}} onManage={() => {setSkillTab('installed'); setSkillSource('all'); setQuery('')}} /> : <>
      <div className="integration-grid">{(loaded ? skillItems : []).map(skill => <article className="integration-card" key={skill.id}>
        <div className="integration-card-top"><div className="integration-icon skill"><FileText size={22} /></div><div><h2>{skill.display_name || skill.name}</h2><span className="integration-card-meta">{sourceLabel(skill)}{skill.scope === 'project' || skill.source === 'local' ? ' · ' + (projects.find(p => p.id === skill.workspace_id)?.name || skill.workspace_id) : ' · 全局'}</span></div><span className={'integration-badge ' + (skill.enabled ? 'ready' : '')}>{skill.enabled ? '已启用' : skill.source === 'plugin' && !skill.parent_enabled ? '插件未启用' : '已停用'}</span></div>
        <p>{skill.description || '此技能未提供描述。'}</p>
        {skill.source === 'local' ? <p className="integration-card-meta integration-local-path">{skill.path}</p> : null}
        <div className="integration-card-actions"><button className="integration-button" onClick={() => setInspecting(skill)}>查看技能</button>{scope === null || skill.source === 'local' || skill.scope === 'project' ? <button className={'integration-button ' + (!skill.enabled ? 'primary' : '')} disabled={!!busy || (skill.source === 'plugin' && !skill.parent_enabled)} onClick={() => void configureSkill(skill, !skill.enabled)}>{skill.enabled ? '停用' : '启用'}</button> : <>{skill.enabled ? <button className="integration-button" disabled={!!busy} onClick={() => void configureSkill(skill, false)}>停用此项目</button> : null}{skill.skill_overridden || (skill.source === 'imported' && skill.overridden) ? <button className="integration-button" disabled={!!busy} onClick={() => void configureSkill(skill, null)}>恢复继承</button> : <span className="integration-card-meta">继承全局{skill.global_enabled === false ? ' · 全局已停用' : ''}</span>}</>}{skill.source === 'plugin' && !skill.parent_enabled ? <button className="integration-button" onClick={() => onPage('plugins')}>管理所属插件</button> : null}{skill.removable && scope === null ? <button className="integration-button danger" disabled={!!busy} onClick={() => {if (window.confirm(`移除技能“${skill.display_name || skill.name}”？${skill.scope === 'project' ? '该项目将无法继续使用此技能。' : '所有项目将无法继续使用此技能。'}`)) void act(skill.id, () => integrationApi('/skills/' + encodeURIComponent(skill.id), {method: 'DELETE'}))}}>移除</button> : null}</div>
      </article>)}</div>
      {loaded && !skillItems.length ? <div className="integration-empty"><BookOpen size={36} /><h2>{query ? '没有匹配的技能' : '添加你的任务流程'}</h2><p>导入 SKILL.md，或安装包含技能的插件。项目目录中的已有 Skills 也会显示在这里。</p><button className="integration-button primary" onClick={() => setImporting(true)}>导入技能</button></div> : null}
    </>}
    {page==='plugins'?<>{scope===null?<PluginSources onChanged={refresh}/>:null}<PluginOperations onChanged={refresh}/><PluginHooks projectId={scope||projectId} plugins={plugins.installed}/></>:null}
    {(page === 'skills' ? skills.errors : plugins.errors).map((e, i) => <p className="integration-inline-error" key={i}>{e.path}：{e.error}</p>)}
    {adding ? <AddServiceDialog projects={projects} workspaceId={projectId} projectId={null} connections={connections} onClose={() => setAdding(false)} onSaved={async result => {setAdding(false); setTab('installed'); await refresh(); setError(''); setNotice(result.connection.connected ? '插件已添加并全局启用。' : '插件已添加，连接未就绪，可在插件设置中重试。')}} /> : null}
    {selectedPlugin ? <PluginSettings projects={projects} workspaceId={projectId} plugin={selectedPlugin} projectId={null} connections={connections} onClose={() => setEditing(null)} onChanged={async () => {await refresh(); setError(''); setNotice('')}} /> : null}
    {importing ? <ImportDialog kind={page === 'skills' ? 'skill' : 'manifest'} projectId={null} onClose={() => setImporting(false)} onSaved={async () => {setImporting(false); setTab('installed'); setSkillTab('installed'); setSkillSource('all'); setQuery(''); await refresh(); setNotice(page === 'skills' ? '技能已导入并全局启用。' : '插件已导入并全局启用。')}} /> : null}
    {inspecting ? <SkillDialog skill={inspecting} projectId={inspecting.scope === 'project' || inspecting.source === 'local' ? inspecting.workspace_id || scope || projectId : scope} onClose={() => setInspecting(null)} /> : null}
  </div>
}

function AddServiceDialog({projectId, workspaceId, projects, connections, onClose, onSaved}: {projects:Project[];workspaceId:string;projectId: string | null; connections: Connector[]; onClose: () => void; onSaved: (result: {id: string; connection: Connector}) => Promise<void>}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [name, setName] = useState('')
  const [url, setUrl] = useState('')
  const [token, setToken] = useState('')
  const [mcp,setMcp]=useState(()=>mcpConfiguration(null,workspaceId))
  const [existing, setExisting] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {dialog.current?.showModal()}, [])
  const save = async () => {
    setBusy(true); setError('')
    try {
      const result = await integrationApi<{id: string; connection: Connector}>('/plugins/mcp' + projectQuery(projectId), {method: 'POST', body: JSON.stringify({name, ...(existing ? {connector_id: existing} : {...mcpBody(mcp),...(mcp.transport==='http'?{url}:{}), ...(token ? {token} : {})})})})
      setToken(''); await onSaved(result)
    } catch (e) {setError(e instanceof Error ? e.message : '添加失败')}
    finally {setBusy(false)}
  }
  return <dialog ref={dialog} className="integration-dialog" aria-labelledby="add-service-title" onCancel={e => {e.preventDefault(); if (!busy) onClose()}}><form onSubmit={e => {e.preventDefault(); void save()}}><header><h2 id="add-service-title">添加 MCP 插件</h2><button type="button" className="icon-button" aria-label="关闭插件添加" disabled={busy} onClick={onClose}><X size={18} /></button></header><fieldset disabled={busy}><label>插件名称<input autoFocus required maxLength={80} value={name} onChange={e => setName(e.target.value)} placeholder="例如：团队知识库" /></label>{connections.length ? <label>服务配置<select value={existing} onChange={e => {setExisting(e.target.value); setToken('')}}><option value="">配置新服务</option>{connections.map(c => <option key={c.id} value={c.id}>使用已有配置 · {c.name}</option>)}</select></label> : null}{!existing ? <><McpFields value={mcp} onChange={setMcp} projects={projects}/>{mcp.transport==='http'?<><label>服务地址<input type="url" required value={url} onChange={e => setUrl(e.target.value)} placeholder="https://example.com/mcp" /></label>{mcp.auth_mode==='token'?<label>Bearer Token<input type="password" autoComplete="new-password" maxLength={4000} value={token} onChange={e => setToken(e.target.value)} placeholder="匿名服务可留空" /></label>:null}</>:null}</> : null}<small>添加后全局启用插件；普通连接会测试服务，OAuth 需另行开始授权。凭据仅保存在本机服务端。</small></fieldset>{error ? <p className="error-box" role="alert">{error}</p> : null}<footer><button type="button" className="integration-button" disabled={busy} onClick={onClose}>取消</button><button type="submit" className="integration-button primary" disabled={busy}>{busy ? '正在连接…' : '添加并连接'}</button></footer></form></dialog>
}

function PluginSettings({plugin, projectId, workspaceId, projects, connections, onClose, onChanged}: {plugin: Plugin;projects:Project[];workspaceId:string; projectId: string | null; connections: Connector[]; onClose: () => void; onChanged: () => Promise<void>}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [url, setUrl] = useState(plugin.connection?.url || '')
  const [token, setToken] = useState('')
  const [mcp,setMcp]=useState(()=>mcpConfiguration(plugin.connection,workspaceId))
  const [clearToken, setClearToken] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [selectedConnection,setSelectedConnection]=useState(plugin.connection?.id||'')
  const connection = plugin.connections?.find(c=>c.id===selectedConnection)||(plugin.connection?.id===selectedConnection?plugin.connection:null)
  const connectionPath=pluginPath(plugin.id)+(connection?'/connections/'+connection.id:'/connection')
  const chooseConnection=(id:string)=>{const c=plugin.connections?.find(c=>c.id===id)||connections.find(c=>c.id===id)||null;setSelectedConnection(id);setMcp(mcpConfiguration(c,workspaceId));setUrl(c?.url||'');setToken('');setClearToken(false);setNotice('')}
  useEffect(() => {dialog.current?.showModal()}, [])
  const act = async (operation: () => Promise<void>) => {
    setBusy(true); setError(''); setNotice('')
    try {await operation(); await onChanged()}
    catch (e) {setError(e instanceof Error ? e.message : '操作失败'); try {await onChanged()} catch { /* Preserve the original error. */ }}
    finally {setBusy(false)}
  }
  const save = () => act(async () => {
    const added=await integrationApi<{connector_id?:string}>(connection?connectionPath:pluginPath(plugin.id)+'/connections', {method: connection?'PUT':'POST', body: JSON.stringify({reviewed:true,...mcpBody(mcp),...(mcp.transport==='http'?{url}:{}), ...(clearToken ? {token: ''} : token ? {token} : {})})})
    if(added.connector_id)setSelectedConnection(added.connector_id)
    setToken(''); setClearToken(false); setNotice('服务配置已保存，请测试连接。')
  })
  const test = () => act(async () => {
    const tested = await integrationApi<Connector>(connectionPath + '/test' + projectQuery(projectId), {method: 'POST'})
    if (!tested.connected) throw new Error(tested.error)
    setNotice('连接测试成功。')
  })
  return <dialog ref={dialog} className="integration-dialog plugin-settings-dialog" aria-labelledby="plugin-settings-title" onCancel={e => {e.preventDefault(); if (!busy) onClose()}}><form onSubmit={e => {e.preventDefault(); void save()}}><header><div><h2 id="plugin-settings-title">{plugin.name} · 插件设置</h2><p className="integration-card-meta">服务连接、授权与工具权限</p></div><button type="button" className="icon-button" aria-label="关闭插件设置" disabled={busy} onClick={onClose}><X size={18} /></button></header><fieldset disabled={busy}>
    <label>插件服务<select aria-label="插件服务" value={selectedConnection} onChange={e=>chooseConnection(e.target.value)}><option value="">新增服务配置</option>{(plugin.connections||[plugin.connection].filter((c):c is Connector=>!!c)).map(c=><option key={c.id} value={c.id}>{c.name} · {c.connected?'已连接':'未连接'}</option>)}</select></label>
    {connection?<button type="button" className="integration-button" onClick={()=>void act(async()=>{await integrationApi(pluginPath(plugin.id)+'/connections',{method:'DELETE',body:JSON.stringify({connector_id:connection.id,reviewed:true})});chooseConnection('');setNotice('已解除关联，服务配置保留供其它插件使用。')})}>解除此服务关联</button>:null}
    {!connection && connections.length ? <label>已有服务配置<select defaultValue="" onChange={e => {const id=e.target.value;void act(async () => {await integrationApi(pluginPath(plugin.id) + '/connections' + projectQuery(projectId), {method: 'POST', body: JSON.stringify({reviewed:true, connector_id:id})});chooseConnection(id)})}}><option value="" disabled>选择已有配置，或在下方填写新服务</option>{connections.filter(c=>!plugin.connections?.some(existing=>existing.id===c.id)).map(c => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label> : null}
    {plugin.package?<section aria-label="包内组件"><p>本地包 · {plugin.package.digest?.slice(0,12)} · {plugin.package.files?.length} 个资源</p><small>{plugin.package.notice} 每个服务逐项审核、连接与授权；只有已连接的服务会向模型提供工具。</small>{Object.entries(plugin.package.mcp_servers||{}).map(([name,server])=><div key={name}><strong>{name}</strong><pre>{JSON.stringify(server,null,2)}</pre><button type="button" onClick={()=>{const marker=String.fromCharCode(36)+'{PLUGIN_ROOT}';setMcp({...mcpConfiguration(null,workspaceId),transport:server.url?'http':'stdio',command:(server.command||'').replaceAll(marker,plugin.package!.root||''),args:JSON.stringify((server.args||[]).map(arg=>arg.replaceAll(marker,plugin.package!.root||'')))});setUrl(server.url||'');setNotice('已填入服务声明，请核对绝对程序路径、参数和权限后保存。环境值需单独配置。')}}>填入此服务配置</button></div>)}</section>:null}
    <McpFields value={mcp} onChange={setMcp} projects={projects} savedEnvKeys={connection?.env_keys}/>{mcp.transport==='http'?<><label>服务地址<input type="url" required value={url} onChange={e => setUrl(e.target.value)} placeholder="https://example.com/mcp" /></label>{mcp.auth_mode==='token'?<label>Bearer Token<input type="password" autoComplete="new-password" maxLength={4000} value={token} disabled={clearToken} onChange={e => setToken(e.target.value)} placeholder={connection?.has_token ? '已配置，留空保留' : '匿名服务可留空'} /></label>:null}{connection?.has_token ? <label className="integration-checkbox"><input type="checkbox" checked={clearToken} onChange={e => setClearToken(e.target.checked)} />清除已有 Token</label> : null}</>:null}
    <div className="integration-card-actions"><button type="submit" className="integration-button">保存配置</button><button type="button" className="integration-button" disabled={!connection} onClick={() => void test()}>测试连接</button>{connection?.connected ? <button type="button" className="integration-button" onClick={() => void act(async () => {await integrationApi(connectionPath + '/disconnect' + projectQuery(projectId), {method: 'POST'}); setNotice('服务已断开，后续工具调用将被拒绝。')})}>断开服务</button> : null}</div>
    {connection&&mcp.transport==='http'&&mcp.auth_mode==='oauth'?<McpAuthorization path={connectionPath} onChanged={onChanged}/>:null}
    {connection&&mcp.transport==='stdio'?<McpLaunchRecord path={connectionPath}/>:null}
    <small>Token 不回显。服务授权为全局配置，修改后用于各项目。</small>
    {connection?.tools.length ? <section className="integration-tools"><h3>工具权限 · {connection.tools.length}</h3><p>仅将已确认无副作用的工具标记为只读。</p>{connection.tools.map(tool => <div className="integration-tool" key={tool.name}><div><strong>{tool.name}</strong><p>{tool.description || '服务未提供工具说明'}</p></div><select aria-label={`${plugin.name} ${tool.name} 权限`} value={tool.policy} onChange={e => void act(async () => {await integrationApi('/connectors/' + connection.id + '/tools', {method: 'PUT', body: JSON.stringify({name: tool.name, policy: e.target.value})})})}><option value="approval">需审批</option><option value="read">只读</option><option value="disabled">禁用</option></select></div>)}</section> : null}
  </fieldset>{notice ? <p className="integration-notice" role="status">{notice}</p> : null}{error ? <p className="error-box" role="alert">{error}</p> : null}<footer><button type="button" className="integration-button primary" disabled={busy} onClick={onClose}>完成</button></footer></form></dialog>
}

function ImportDialog({kind, projectId, onClose, onSaved}: {kind: 'skill' | 'manifest'; projectId: string | null; onClose: () => void; onSaved: () => Promise<void>}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [content, setContent] = useState('')
  const [filename, setFilename] = useState('SKILL.md')
  const [packageFiles,setPackageFiles]=useState<{path:string;data:string}[]|null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const label = kind === 'skill' ? '技能' : '插件'
  useEffect(() => {dialog.current?.showModal()}, [])
  const save = async () => {
    setBusy(true); setError('')
    try {
      await integrationApi(kind === 'skill' ? '/skills' + projectQuery(projectId) : '/plugins', {method: 'POST', body: JSON.stringify(kind === 'skill' ? {content, filename} : packageFiles?{package:{files:packageFiles}}:{manifest: JSON.parse(content)})})
      await onSaved()
    } catch (e) {setError(e instanceof Error ? e.message : '导入失败')}
    finally {setBusy(false)}
  }
  return <dialog ref={dialog} className="integration-dialog integration-import" aria-labelledby="import-dialog-title" onCancel={e => {e.preventDefault(); if (!busy) onClose()}}><form onSubmit={e => {e.preventDefault(); void save()}}><header><h2 id="import-dialog-title">导入{label}</h2><button type="button" className="icon-button" disabled={busy} aria-label={`关闭${label}导入`} onClick={onClose}><X size={18} /></button></header><fieldset disabled={busy}>{kind==='manifest'?<label className="integration-upload">选择本地插件根目录<input type="file" multiple ref={node=>{if(node)node.setAttribute('webkitdirectory','')}} onChange={async event=>{const files=Array.from(event.currentTarget.files||[]);if(!files.length)return;setBusy(true);setError('');try{if(files.length>500||files.reduce((n,f)=>n+f.size,0)>5_000_000)throw Error('插件包上限500文件、5 MB');const prepared=await Promise.all(files.map(async file=>({path:file.webkitRelativePath.split('/').slice(1).join('/'),data:await new Promise<string>((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(String(reader.result).split(',')[1]);reader.onerror=()=>reject(Error('文件读取失败'));reader.readAsDataURL(file)})})));const manifest=files.find(file=>file.webkitRelativePath.split('/').slice(1).join('/')==='.codex-plugin/plugin.json');if(!manifest)throw Error('请选择含.codex-plugin/plugin.json的根目录');setContent(await manifest.text());setPackageFiles(prepared);setFilename(manifest.name)}catch(e){setError(String(e));setPackageFiles(null)}finally{setBusy(false)}}}/></label>:null}<label className="integration-upload">选择文件<input type="file" accept={kind === 'skill' ? '.md' : '.json'} onChange={async e => {const file = e.target.files?.[0]; if (!file) return; if (file.size > 240000) {setError('文件超过 240000 字节限制'); return} try {setContent(await file.text()); setPackageFiles(null); setFilename(file.name); setError('')} catch {setError('无法读取文件')}}} /></label><label>{label}内容<textarea required readOnly={packageFiles!==null} maxLength={240000} rows={11} value={content} onChange={e => setContent(e.target.value)} placeholder={kind === 'skill' ? '---\nname: weekly-report\ndescription: 根据任务记录生成周报\n---\n# 周报流程\n…' : '{"id":"my-helper","name":"我的助手","version":"1.0.0","connector":true,"skills":[]}'} /></label><small>{kind === 'skill' ? '导入 SKILL.md 后会全局启用，可在技能页单独管理。' : packageFiles?'已选择本地包；按摘要保存，不在导入时执行程序。MCP和hooks仍需核对授权。':'导入声明式 JSON 清单，或选择含.codex-plugin/plugin.json的本地包目录。'}</small></fieldset>{error ? <p className="error-box" role="alert">{error}</p> : null}<footer><button type="button" className="integration-button" disabled={busy} onClick={onClose}>取消</button><button type="submit" className="integration-button primary" disabled={busy || !content.trim()}>{busy ? '正在导入…' : '导入'}</button></footer></form></dialog>
}

function SkillDialog({skill, projectId, onClose}: {skill: Skill; projectId: string | null; onClose: () => void}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [content, setContent] = useState('')
  const [resources, setResources] = useState<{package_resource:string; size:number}[]>([])
  const [error, setError] = useState('')
  useEffect(() => {
    dialog.current?.showModal()
    const controller = new AbortController()
    void integrationApi<{content: string; resources?: {package_resource:string; size:number}[]}>('/skills/' + encodeURIComponent(skill.id) + projectQuery(projectId), {signal: controller.signal})
      .then(value => {setContent(value.content); setResources(value.resources || [])}).catch(e => {if (!controller.signal.aborted) setError(String(e.message || e))})
    return () => controller.abort()
  }, [skill.id, projectId])
  return <dialog ref={dialog} className="integration-dialog integration-import" aria-labelledby="skill-dialog-title" onCancel={e => {e.preventDefault(); onClose()}}><header><div><h2 id="skill-dialog-title">{skill.display_name || skill.name}</h2><p className="integration-card-meta">{sourceLabel(skill)}</p></div><button className="icon-button" aria-label="关闭技能详情" onClick={onClose}><X size={18} /></button></header>{error ? <p className="error-box" role="alert">{error}</p> : <pre className="skill-content">{content || '正在读取技能…'}</pre>}<ul className="skillhub-files" aria-label="已安装技能资源">{resources.map(resource=><li key={resource.package_resource}><FileText size={14}/><span>{resource.package_resource}</span><span>{resource.size} B</span></li>)}</ul><footer><button className="integration-button" onClick={onClose}>完成</button></footer></dialog>
}
