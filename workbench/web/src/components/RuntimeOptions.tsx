import { WorktreeManager } from './WorktreeManager'
import { useEffect, useState } from 'react'
import type { RunOptions } from '../types'

type Settings = { workspaces: { id: string; path: string }[]; profiles: Record<string, Record<string, unknown>>; models: { catalog?:{model:string}[]; roles: Record<string, { model: string }> } }
const roles: Record<string, string> = {main: '主任务', review: '审查'}
const kinds: Record<string, string> = {file_exists: '文件存在', file_contains: '文件包含', file_equals: '文件完全一致', check_passed: '检查通过', manual: '人工验收'}
async function request(url: string, init?: RequestInit) {
  const response = await fetch(url, init)
  const data = await response.json()
  if (!response.ok) throw new Error(data.detail ?? '操作失败')
  return data
}
export function RuntimeOptions({value, onChange, running, bound,projectless,embedded=false}: {value: RunOptions; onChange: (value: RunOptions) => void; running: boolean; bound: boolean;projectless?:boolean;embedded?:boolean}) {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [profiles, setProfiles] = useState<Record<string, Record<string, unknown>>>({})
  const [memories, setMemories] = useState<{id: string; content: string; expires_at: string}[]>([])
  const [content, setContent] = useState('')
  const [reference, setReference] = useState('')
  const [status, setStatus] = useState('')
  const [busy, setBusy] = useState(false)
  const refreshMemory = async () => setMemories((await request(`/api/runtime/memories?workspace_id=${encodeURIComponent(value.workspace_id)}`)).memories)
  useEffect(() => { request('/api/runtime/options').then(data => {setSettings(data); setProfiles(Object.fromEntries(Object.entries(data.profiles ?? {}).filter(([role]) => role in roles)) as Record<string, Record<string, unknown>>)}).catch(error => setStatus(String(error))) }, [])
  useEffect(() => { void refreshMemory().catch(error => setStatus(String(error))) }, [value.workspace_id])
  const act = async (fn: () => Promise<void>) => {setBusy(true); setStatus(''); try {await fn(); setStatus('已保存')} catch (error) {setStatus(String(error))} finally {setBusy(false)}}
  return <details open={embedded || undefined} className="runtime-options"><summary>任务设置{value.review ? ' · 启用审查' : ''}</summary>
    <fieldset disabled={running || busy}>
      {settings?.models.catalog?.length?<label>本次任务模型<select aria-label="本次任务模型" value={value.model||''} onChange={e=>onChange({...value,model:e.target.value||null})}><option value="">默认模型／角色配置</option>{settings.models.catalog.map(model=><option value={model.model} key={model.model}>{model.model}</option>)}</select></label>:null}
      <label>工作区 <select disabled={bound} value={value.workspace_id} onChange={e => onChange({...value, workspace_id: e.target.value})}>{settings?.workspaces.map(item => <option key={item.id} value={item.id}>{item.id} · {item.path}</option>)}</select></label>
      <label>执行位置 <select disabled={bound||projectless} value={value.isolation} onChange={e => onChange({...value, isolation: e.target.value as RunOptions['isolation']})}><option value="shared">{projectless?'聊天私有目录':'当前项目'}</option>{!projectless?<option value="worktree">独立 Git 工作目录</option>:null}</select></label>
      <small>{bound ? '此对话已绑定工作区；切换项目请新建任务。' : '独立目录从已提交版本开始，完成后保留供检查。'}</small>
      <label><input type="checkbox" checked={value.review} onChange={e => onChange({...value, review: e.target.checked})} />完成前审查（会增加模型用量）</label>
      <label>任务累计 token 预算<select aria-label="任务累计 token 预算" value={value.budget_tokens == null ? 'unlimited' : 'limited'} onChange={e => onChange({...value, budget_tokens: e.target.value === 'unlimited' ? null : 120000})}><option value="unlimited">不限额</option><option value="limited">自定义上限</option></select></label>
      {value.budget_tokens != null ? <label>累计 token 上限<input type="number" min={1000} step={1000} value={value.budget_tokens} onChange={e => onChange({...value, budget_tokens: Math.max(1000, Math.floor(Number(e.target.value)) || 1000)})} /></label> : null}
      <small>累计本次运行所有模型请求的输入和输出，包含子智能体、摘要、重试与缓存输入；压缩不会清零用量。设置应用于下一次发送或恢复运行。不限制总轮数，可随时停止；模型上下文窗口和服务限流仍生效。</small>
      <strong>验收项</strong>
      {value.acceptance.map((item, index) => {
        const update = (patch: Partial<typeof item>) => onChange({...value, acceptance: value.acceptance.map((old, i) => i === index ? {...old, ...patch} : old)})
        return <div className="criterion-editor" key={index}>
          <input aria-label={`验收说明 ${index + 1}`} placeholder="验收说明" value={item.description} onChange={e => update({description: e.target.value})} />
          <select aria-label={`验收方式 ${index + 1}`} value={item.kind} onChange={e => update({kind: e.target.value})}>{Object.entries(kinds).map(([key, label]) => <option key={key} value={key}>{label}</option>)}</select>
          {item.kind.startsWith('file_') ? <input aria-label={`文件路径 ${index + 1}`} placeholder="项目内文件路径" value={item.path} onChange={e => update({path: e.target.value})} /> : null}
          {['file_contains', 'file_equals'].includes(item.kind) ? <textarea aria-label={`预期内容 ${index + 1}`} placeholder="预期内容（保留换行）" value={item.expected} onChange={e => update({expected: e.target.value})} /> : null}
          {item.kind === 'check_passed' ? <input aria-label={`检查目标 ${index + 1}`} value={item.target} onChange={e => update({target: e.target.value})} /> : null}
          <button onClick={() => onChange({...value, acceptance: value.acceptance.filter((_, i) => i !== index)})}>移除</button>
        </div>
      })}
      <button disabled={value.acceptance.length >= 30} onClick={() => onChange({...value, acceptance: [...value.acceptance, {description: '确认文件存在', kind: 'file_exists', path: '', expected: '', target: 'all'}]})}>添加验收项</button>
      <details><summary>角色模型</summary><small>沿用当前服务商及密钥；留空使用默认模型。保存后仅影响新运行。模型设置中可显式开启子智能体的目录内选择。</small>
        {Object.entries(roles).map(([role, label]) => <label key={role}>{label}<input aria-label={`${label}模型`} placeholder={settings?.models.roles[role]?.model} value={String(profiles[role]?.model ?? '')} onChange={e => {const next = {...profiles, [role]: {...profiles[role]}}; if (e.target.value.trim()) next[role].model = e.target.value; else delete next[role].model; setProfiles(next)}} /></label>)}
        <button onClick={() => void act(async () => {await request('/api/runtime/profiles', {method: 'PUT', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(profiles)})})}>保存角色模型</button>
      </details>
      <details><summary>项目记忆</summary><small>显示最近 10 条有效记忆。你保存的内容可供此项目后续任务读取；独立目录的记忆需在该目录另行管理。</small>
        {memories.map(item => <div key={item.id}><p>{item.content}</p><small>到期：{item.expires_at.slice(0, 10)}</small><button onClick={() => void act(async () => {await request(`/api/runtime/memories/${item.id}?workspace_id=${encodeURIComponent(value.workspace_id)}`, {method: 'DELETE'}); await refreshMemory()})}>忘记</button></div>)}
        <textarea aria-label="记忆内容" placeholder="需要后续任务记住的项目事实" value={content} onChange={e => setContent(e.target.value)} />
        <input aria-label="记忆来源" placeholder="来源说明" value={reference} onChange={e => setReference(e.target.value)} />
        <button disabled={!content.trim() || !reference.trim()} onClick={() => void act(async () => {await request('/api/runtime/memories', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({workspace_id: value.workspace_id, content, reference})}); setContent(''); setReference(''); await refreshMemory()})}>保存记忆（30 天）</button>
      </details>
      <WorktreeManager />
    </fieldset><p role="status">{status}</p>
  </details>
}
