import { useEffect, useRef, useState } from 'react'
import { BookOpen, Check, FileText, Package, Plus, RefreshCw, Search, Upload, X } from 'lucide-react'
import type { Project } from './ProjectFiles'
import { integrationApi, type Connector, type Plugin, type PluginList, type Skill, type SkillList } from '../lib/integrations'
import '../integrations.css'

type Page = 'skills' | 'plugins'
type Props = {page: Page; projectId: string; projects: Project[]; projectLocked: boolean; onPage: (page: Page) => void}
const projectQuery = (id: string | null) => id === null ? '' : '?workspace_id=' + encodeURIComponent(id)
const pluginPath = (id: string) => '/plugins/' + encodeURIComponent(id)
const sourceLabel = (skill: Skill) => skill.source === 'local' ? '项目技能' : skill.source === 'imported' ? '独立技能' : `来自插件 · ${skill.plugin_name}`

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
  const skillItems = skills.skills.filter(s => (skillSource === 'all' || s.source === skillSource) && (s.name + s.description + (s.plugin_name || '')).toLowerCase().includes(query.toLowerCase()))
  const selectedPlugin = scope === null ? plugins.installed.find(p => p.id === editing) : undefined
  const configureSkill = (skill: Skill, enabled: boolean | null) => act(skill.id, () => integrationApi('/skills/' + encodeURIComponent(skill.id) + projectQuery(skill.source === 'local' ? skill.workspace_id || scope || projectId : scope), {method: 'PATCH', body: JSON.stringify({enabled})}), enabled === null ? '已恢复继承全局技能设置。' : skill.source === 'local' ? '已更新所属项目的技能状态。' : scope === null ? '已更新技能的全局状态。' : '已更新此项目的技能覆盖。')
  const kindLabel = (p: Plugin) => p.kind === 'tools' ? '服务工具' : p.kind === 'bundle' ? '工具与技能' : '技能包'

  return <div className="integrations-page">
    <div className="integrations-heading">
      <div><p className="integrations-eyebrow">自定义</p><h1>{page === 'skills' ? '技能' : '插件'}</h1><p>{page === 'skills' ? '管理任务流程与使用说明，让 Agent 按你的方式完成工作。' : '安装能力包，连接服务，让 Agent 使用你的工具与技能。'}</p></div>
      <div className="integrations-heading-actions">
        <button disabled={!!busy} className="integration-button" onClick={() => void act('refresh', async () => {})} aria-label="刷新扩展"><RefreshCw size={15} /></button>
        {page === 'plugins' && scope === null ? <button className="integration-button primary" disabled={!!busy} onClick={() => setAdding(true)}><Plus size={16} />添加 MCP 插件</button> : null}
        <button className="integration-button" disabled={!!busy || scope !== null} onClick={() => setImporting(true)}><Upload size={16} />{page === 'skills' ? '导入技能' : '导入插件'}</button>
      </div>
    </div>
    <div className="integrations-toolbar">
      {page === 'plugins' ? <div className="integrations-tabs" role="tablist" aria-label="插件列表"><button role="tab" aria-selected={tab === 'installed'} onClick={() => setTab('installed')}>已安装 <span>{visiblePlugins.length}</span></button><button role="tab" aria-selected={tab === 'catalog'} onClick={() => setTab('catalog')}>插件目录</button></div> : <label className="integration-source-filter">来源<select aria-label="技能来源" value={skillSource} onChange={e => setSkillSource(e.target.value)}><option value="all">全部技能 · {skills.skills.length}</option><option value="local">项目技能</option><option value="imported">独立技能</option><option value="plugin">插件提供</option></select></label>}
      <label className="integrations-search"><Search size={15} /><input aria-label="搜索扩展" placeholder={page === 'skills' ? '搜索技能…' : '搜索插件…'} value={query} onChange={e => setQuery(e.target.value)} /></label>
    </div>
    <p className="integration-scope-note">{scope === null ? '插件、服务授权和导入技能默认全局可用。项目目录技能仅用于所属项目。' : '正在查看项目覆盖。全局停用优先，项目可停用能力或恢复继承。'}</p>
    <details className="integration-project-overrides"><summary>项目覆盖（可选）</summary><div className="integration-project"><label>查看范围<select aria-label="扩展管理范围" value={scope || ''} disabled={!!busy || projectLocked} onChange={e => changeScope(e.target.value || null)}><option value="">全局设置</option>{projects.filter(p => !p.closed).map(p => <option value={p.id} key={p.id}>{p.name} · 项目覆盖</option>)}</select></label>{scope ? <button className="integration-button" onClick={() => changeScope(null)}>返回全局设置</button> : <span>项目默认继承全局，仅在需要时单独停用。</span>}</div></details>
    {error ? <p className="error-box" role="alert">{error}<button className="integration-button" onClick={() => void act('retry', async () => {})}>重试</button></p> : null}
    {notice ? <p className="integration-notice" role="status"><Check size={15} />{notice}</p> : null}
    {!loaded && !error ? <p role="status">正在加载扩展…</p> : null}
    {page === 'plugins' ? <>
      <div className="integration-grid">{(loaded ? items : []).map(p => <article className="integration-card" key={p.id}>
        <div className="integration-card-top"><div className={'integration-icon ' + (p.kind === 'skill' ? 'skill' : '')}>{p.kind === 'skill' ? <BookOpen size={22} /> : <Package size={22} />}</div><div><h2>{p.name}</h2><span className="integration-card-meta">{kindLabel(p)} · {p.version}</span></div>{tab === 'installed' ? <span className={'integration-badge ' + (p.enabled && p.ready ? 'ready' : '')}>{p.enabled ? p.ready ? '已启用' : '待连接' : '已停用'}</span> : null}</div>
        <p>{p.description || '此插件未提供描述。'}</p>{scope === null && !!p.override_count ? <p className="integration-card-meta">项目覆盖 · {p.override_count} 个，可在高级选项中恢复继承</p> : null}
        {p.connection ? <p className="integration-card-meta">{p.connection.connected ? '服务已连接' : '服务未连接'} · {p.connection.tools.length} 个工具</p> : null}
        {p.connection?.error ? <p className="integration-inline-error">{p.connection.error}</p> : null}
        {p.skills?.length ? <details className="integration-skills"><summary>包含 {p.skills.length} 个技能</summary>{p.skills.map(s => <p key={s.name}><strong>{s.name}</strong><br />{s.description}</p>)}<button className="integration-button" onClick={() => onPage('skills')}>在技能页管理</button></details> : null}
        <div className="integration-card-actions">{tab === 'catalog' ? <button className="integration-button primary" disabled={!!busy || scope !== null || installedIds.has(p.id)} onClick={() => void act(p.id, () => integrationApi('/plugins', {method: 'POST', body: JSON.stringify({catalog_id: p.id})}), '插件已安装并全局启用。')}>{installedIds.has(p.id) ? '已安装' : '安装'}</button> : <>
          {p.connector && scope === null ? <button className="integration-button" disabled={!!busy} onClick={() => setEditing(p.id)}>{p.connection ? '插件设置' : '连接服务'}</button> : null}
          {scope === null ? <button className={'integration-button ' + (!p.enabled ? 'primary' : '')} disabled={!!busy} onClick={() => void configure(p, !p.enabled)}>{p.enabled ? '停用' : '启用'}</button> : <>{p.enabled ? <button className="integration-button" disabled={!!busy} onClick={() => void configure(p, false)}>停用此项目</button> : null}{p.overridden ? <button className="integration-button" disabled={!!busy} onClick={() => void configure(p, null)}>恢复继承</button> : <span className="integration-card-meta">继承全局{p.global_enabled === false ? ' · 全局已停用' : ''}</span>}</>}
          <button className="integration-button danger" disabled={!!busy || scope !== null} onClick={() => {if (window.confirm(`卸载“${p.name}”？这会停用所有项目中的此插件。`)) void act(p.id, () => integrationApi(pluginPath(p.id), {method: 'DELETE'}))}}>卸载</button>
        </>}</div>
      </article>)}</div>
      {loaded && !items.length ? <div className="integration-empty"><Package size={36} /><h2>{query ? '没有匹配的插件' : '添加你的第一项插件能力'}</h2><p>{query ? '试试其他关键词。' : '从目录安装技能包，或添加自己的 MCP 服务插件。服务配置和授权在插件内完成，安装后全局使用。'}</p>{!query ? <button className="integration-button primary" onClick={() => setTab('catalog')}>浏览插件目录</button> : null}</div> : null}
    </> : <>
      <div className="integration-grid">{(loaded ? skillItems : []).map(skill => <article className="integration-card" key={skill.id}>
        <div className="integration-card-top"><div className="integration-icon skill"><FileText size={22} /></div><div><h2>{skill.name}</h2><span className="integration-card-meta">{sourceLabel(skill)}{skill.source === 'local' ? ' · ' + (projects.find(p => p.id === skill.workspace_id)?.name || skill.workspace_id) : ' · 全局'}</span></div><span className={'integration-badge ' + (skill.enabled ? 'ready' : '')}>{skill.enabled ? '已启用' : skill.source === 'plugin' && !skill.parent_enabled ? '插件未启用' : '已停用'}</span></div>
        <p>{skill.description || '此技能未提供描述。'}</p>
        {skill.source === 'local' ? <p className="integration-card-meta integration-local-path">{skill.path}</p> : null}
        <div className="integration-card-actions"><button className="integration-button" onClick={() => setInspecting(skill)}>查看技能</button>{scope === null || skill.source === 'local' ? <button className={'integration-button ' + (!skill.enabled ? 'primary' : '')} disabled={!!busy || (skill.source === 'plugin' && !skill.parent_enabled)} onClick={() => void configureSkill(skill, !skill.enabled)}>{skill.enabled ? '停用' : '启用'}</button> : <>{skill.enabled ? <button className="integration-button" disabled={!!busy} onClick={() => void configureSkill(skill, false)}>停用此项目</button> : null}{skill.skill_overridden || (skill.source === 'imported' && skill.overridden) ? <button className="integration-button" disabled={!!busy} onClick={() => void configureSkill(skill, null)}>恢复继承</button> : <span className="integration-card-meta">继承全局{skill.global_enabled === false ? ' · 全局已停用' : ''}</span>}</>}{skill.source === 'plugin' && !skill.parent_enabled ? <button className="integration-button" onClick={() => onPage('plugins')}>管理所属插件</button> : null}{skill.removable && scope === null ? <button className="integration-button danger" disabled={!!busy} onClick={() => {if (window.confirm(`移除技能“${skill.name}”？其他项目也将无法使用此独立技能。`)) void act(skill.id, () => integrationApi('/skills/' + encodeURIComponent(skill.id), {method: 'DELETE'}))}}>移除</button> : null}</div>
      </article>)}</div>
      {loaded && !skillItems.length ? <div className="integration-empty"><BookOpen size={36} /><h2>{query ? '没有匹配的技能' : '添加你的任务流程'}</h2><p>导入 SKILL.md，或安装包含技能的插件。项目目录中的已有 Skills 也会显示在这里。</p><button className="integration-button primary" onClick={() => setImporting(true)}>导入技能</button></div> : null}
    </>}
    {(page === 'skills' ? skills.errors : plugins.errors).map((e, i) => <p className="integration-inline-error" key={i}>{e.path}：{e.error}</p>)}
    {adding ? <AddServiceDialog projectId={null} connections={connections} onClose={() => setAdding(false)} onSaved={async result => {setAdding(false); setTab('installed'); await refresh(); setError(''); setNotice(result.connection.connected ? '插件已添加并全局启用。' : '插件已添加，连接未就绪，可在插件设置中重试。')}} /> : null}
    {selectedPlugin ? <PluginSettings plugin={selectedPlugin} projectId={null} connections={connections} onClose={() => setEditing(null)} onChanged={async () => {await refresh(); setError(''); setNotice('')}} /> : null}
    {importing ? <ImportDialog kind={page === 'skills' ? 'skill' : 'manifest'} projectId={null} onClose={() => setImporting(false)} onSaved={async () => {setImporting(false); setTab('installed'); await refresh(); setNotice(page === 'skills' ? '技能已导入并全局启用。' : '插件已导入并全局启用。')}} /> : null}
    {inspecting ? <SkillDialog skill={inspecting} projectId={inspecting.source === 'local' ? inspecting.workspace_id || scope || projectId : scope} onClose={() => setInspecting(null)} /> : null}
  </div>
}

function AddServiceDialog({projectId, connections, onClose, onSaved}: {projectId: string | null; connections: Connector[]; onClose: () => void; onSaved: (result: {id: string; connection: Connector}) => Promise<void>}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [name, setName] = useState('')
  const [url, setUrl] = useState('')
  const [token, setToken] = useState('')
  const [existing, setExisting] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {dialog.current?.showModal()}, [])
  const save = async () => {
    setBusy(true); setError('')
    try {
      const result = await integrationApi<{id: string; connection: Connector}>('/plugins/mcp' + projectQuery(projectId), {method: 'POST', body: JSON.stringify({name, ...(existing ? {connector_id: existing} : {url, ...(token ? {token} : {})})})})
      setToken(''); await onSaved(result)
    } catch (e) {setError(e instanceof Error ? e.message : '添加失败')}
    finally {setBusy(false)}
  }
  return <dialog ref={dialog} className="integration-dialog" aria-labelledby="add-service-title" onCancel={e => {e.preventDefault(); if (!busy) onClose()}}><form onSubmit={e => {e.preventDefault(); void save()}}><header><h2 id="add-service-title">添加 MCP 插件</h2><button type="button" className="icon-button" aria-label="关闭插件添加" disabled={busy} onClick={onClose}><X size={18} /></button></header><fieldset disabled={busy}><label>插件名称<input autoFocus required maxLength={80} value={name} onChange={e => setName(e.target.value)} placeholder="例如：团队知识库" /></label>{connections.length ? <label>服务配置<select value={existing} onChange={e => {setExisting(e.target.value); setToken('')}}><option value="">配置新服务</option>{connections.map(c => <option key={c.id} value={c.id}>使用已有配置 · {c.name}</option>)}</select></label> : null}{!existing ? <><label>服务地址<input type="url" required value={url} onChange={e => setUrl(e.target.value)} placeholder="https://example.com/mcp" /></label><label>Bearer Token<input type="password" autoComplete="new-password" maxLength={4000} value={token} onChange={e => setToken(e.target.value)} placeholder="匿名服务可留空" /></label></> : null}<small>添加后会测试服务连接，并全局启用插件。Token 仅保存在本机服务端。</small></fieldset>{error ? <p className="error-box" role="alert">{error}</p> : null}<footer><button type="button" className="integration-button" disabled={busy} onClick={onClose}>取消</button><button type="submit" className="integration-button primary" disabled={busy}>{busy ? '正在连接…' : '添加并连接'}</button></footer></form></dialog>
}

function PluginSettings({plugin, projectId, connections, onClose, onChanged}: {plugin: Plugin; projectId: string | null; connections: Connector[]; onClose: () => void; onChanged: () => Promise<void>}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [url, setUrl] = useState(plugin.connection?.url || '')
  const [token, setToken] = useState('')
  const [clearToken, setClearToken] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const connection = plugin.connection
  useEffect(() => {dialog.current?.showModal()}, [])
  const act = async (operation: () => Promise<void>) => {
    setBusy(true); setError(''); setNotice('')
    try {await operation(); await onChanged()}
    catch (e) {setError(e instanceof Error ? e.message : '操作失败'); try {await onChanged()} catch { /* Preserve the original error. */ }}
    finally {setBusy(false)}
  }
  const save = () => act(async () => {
    await integrationApi(pluginPath(plugin.id) + '/connection' + projectQuery(projectId), {method: 'PUT', body: JSON.stringify({url, ...(clearToken ? {token: ''} : token ? {token} : {})})})
    setToken(''); setClearToken(false); setNotice('服务配置已保存，请测试连接。')
  })
  const test = () => act(async () => {
    const tested = await integrationApi<Connector>(pluginPath(plugin.id) + '/connection/test' + projectQuery(projectId), {method: 'POST'})
    if (!tested.connected) throw new Error(tested.error)
    setNotice('连接测试成功。')
  })
  return <dialog ref={dialog} className="integration-dialog plugin-settings-dialog" aria-labelledby="plugin-settings-title" onCancel={e => {e.preventDefault(); if (!busy) onClose()}}><form onSubmit={e => {e.preventDefault(); void save()}}><header><div><h2 id="plugin-settings-title">{plugin.name} · 插件设置</h2><p className="integration-card-meta">服务连接、授权与工具权限</p></div><button type="button" className="icon-button" aria-label="关闭插件设置" disabled={busy} onClick={onClose}><X size={18} /></button></header><fieldset disabled={busy}>
    {!connection && connections.length ? <label>已有服务配置<select defaultValue="" onChange={e => void act(async () => {await integrationApi(pluginPath(plugin.id) + projectQuery(projectId), {method: 'PATCH', body: JSON.stringify({enabled: !!plugin.enabled, connector_id: e.target.value})}); setUrl(connections.find(c => c.id === e.target.value)?.url || '')})}><option value="" disabled>选择已有配置，或在下方填写新服务</option>{connections.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label> : null}
    <label>服务地址<input type="url" required value={url} onChange={e => setUrl(e.target.value)} placeholder="https://example.com/mcp" /></label><label>Bearer Token<input type="password" autoComplete="new-password" maxLength={4000} value={token} disabled={clearToken} onChange={e => setToken(e.target.value)} placeholder={connection?.has_token ? '已配置，留空保留' : '匿名服务可留空'} /></label>{connection?.has_token ? <label className="integration-checkbox"><input type="checkbox" checked={clearToken} onChange={e => setClearToken(e.target.checked)} />清除已有 Token</label> : null}
    <div className="integration-card-actions"><button type="submit" className="integration-button">保存配置</button><button type="button" className="integration-button" disabled={!connection} onClick={() => void test()}>测试连接</button>{connection?.connected ? <button type="button" className="integration-button" onClick={() => void act(async () => {await integrationApi(pluginPath(plugin.id) + '/connection/disconnect' + projectQuery(projectId), {method: 'POST'}); setNotice('服务已断开，后续工具调用将被拒绝。')})}>断开服务</button> : null}</div>
    <small>Token 不回显。服务授权为全局配置，修改后用于各项目。</small>
    {connection?.tools.length ? <section className="integration-tools"><h3>工具权限 · {connection.tools.length}</h3><p>仅将已确认无副作用的工具标记为只读。</p>{connection.tools.map(tool => <div className="integration-tool" key={tool.name}><div><strong>{tool.name}</strong><p>{tool.description || '服务未提供工具说明'}</p></div><select aria-label={`${plugin.name} ${tool.name} 权限`} value={tool.policy} onChange={e => void act(async () => {await integrationApi('/connectors/' + connection.id + '/tools', {method: 'PUT', body: JSON.stringify({name: tool.name, policy: e.target.value})})})}><option value="approval">需审批</option><option value="read">只读</option><option value="disabled">禁用</option></select></div>)}</section> : null}
  </fieldset>{notice ? <p className="integration-notice" role="status">{notice}</p> : null}{error ? <p className="error-box" role="alert">{error}</p> : null}<footer><button type="button" className="integration-button primary" disabled={busy} onClick={onClose}>完成</button></footer></form></dialog>
}

function ImportDialog({kind, projectId, onClose, onSaved}: {kind: 'skill' | 'manifest'; projectId: string | null; onClose: () => void; onSaved: () => Promise<void>}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [content, setContent] = useState('')
  const [filename, setFilename] = useState('SKILL.md')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const label = kind === 'skill' ? '技能' : '插件'
  useEffect(() => {dialog.current?.showModal()}, [])
  const save = async () => {
    setBusy(true); setError('')
    try {
      await integrationApi(kind === 'skill' ? '/skills' + projectQuery(projectId) : '/plugins', {method: 'POST', body: JSON.stringify(kind === 'skill' ? {content, filename} : {manifest: JSON.parse(content)})})
      await onSaved()
    } catch (e) {setError(e instanceof Error ? e.message : '导入失败')}
    finally {setBusy(false)}
  }
  return <dialog ref={dialog} className="integration-dialog integration-import" aria-labelledby="import-dialog-title" onCancel={e => {e.preventDefault(); if (!busy) onClose()}}><form onSubmit={e => {e.preventDefault(); void save()}}><header><h2 id="import-dialog-title">导入{label}</h2><button type="button" className="icon-button" disabled={busy} aria-label={`关闭${label}导入`} onClick={onClose}><X size={18} /></button></header><fieldset disabled={busy}><label className="integration-upload">选择文件<input type="file" accept={kind === 'skill' ? '.md' : '.json'} onChange={async e => {const file = e.target.files?.[0]; if (!file) return; if (file.size > 240000) {setError('文件超过 240000 字节限制'); return} try {setContent(await file.text()); setFilename(file.name); setError('')} catch {setError('无法读取文件')}}} /></label><label>{label}内容<textarea required maxLength={240000} rows={11} value={content} onChange={e => setContent(e.target.value)} placeholder={kind === 'skill' ? '---\nname: weekly-report\ndescription: 根据任务记录生成周报\n---\n# 周报流程\n…' : '{"id":"my-helper","name":"我的助手","version":"1.0.0","connector":true,"skills":[]}'} /></label><small>{kind === 'skill' ? '导入 SKILL.md 后会全局启用，可在技能页单独管理。' : '导入声明式 JSON 清单，可组合多个 Skills 和外部工具。'}</small></fieldset>{error ? <p className="error-box" role="alert">{error}</p> : null}<footer><button type="button" className="integration-button" disabled={busy} onClick={onClose}>取消</button><button type="submit" className="integration-button primary" disabled={busy || !content.trim()}>{busy ? '正在导入…' : '导入'}</button></footer></form></dialog>
}

function SkillDialog({skill, projectId, onClose}: {skill: Skill; projectId: string | null; onClose: () => void}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [content, setContent] = useState('')
  const [error, setError] = useState('')
  useEffect(() => {
    dialog.current?.showModal()
    const controller = new AbortController()
    void integrationApi<{content: string}>('/skills/' + encodeURIComponent(skill.id) + projectQuery(projectId), {signal: controller.signal})
      .then(value => setContent(value.content)).catch(e => {if (!controller.signal.aborted) setError(String(e.message || e))})
    return () => controller.abort()
  }, [skill.id, projectId])
  return <dialog ref={dialog} className="integration-dialog integration-import" aria-labelledby="skill-dialog-title" onCancel={e => {e.preventDefault(); onClose()}}><header><div><h2 id="skill-dialog-title">{skill.name}</h2><p className="integration-card-meta">{sourceLabel(skill)}</p></div><button className="icon-button" aria-label="关闭技能详情" onClick={onClose}><X size={18} /></button></header>{error ? <p className="error-box" role="alert">{error}</p> : <pre className="skill-content">{content || '正在读取技能…'}</pre>}<footer><button className="integration-button" onClick={onClose}>完成</button></footer></dialog>
}
