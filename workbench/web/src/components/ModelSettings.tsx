import { useEffect, useRef, useState } from 'react'
import { X } from 'lucide-react'
import type { ModelInfo } from '../types'
import {ModelCapabilities} from './ModelCapabilities'
import '../model-capabilities.css'

type Settings = ModelInfo & { base_url: string | null; has_api_key: boolean; protocol: 'chat' | 'responses'; streaming: boolean; stream_usage: boolean; context_tokens: number; output_tokens: number }

export function ModelSettings({ running, onClose, onSaved }: { running: boolean; onClose: () => void; onSaved: (model: ModelInfo) => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [settings, setSettings] = useState<Settings | null>(null)
  const saved=useRef<Settings|null>(null)
  const [provider, setProvider] = useState('自定义模型')
  const [model, setModel] = useState('')
  const [baseUrl, setBaseUrl] = useState('')
  const [apiKey, setApiKey] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    const controller = new AbortController()
    dialog.current?.showModal()
    fetch('/api/model-settings', { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) throw new Error('无法读取模型设置')
        const data = await response.json() as Settings
        setSettings(data)
        saved.current=data
        setProvider(data.provider === 'OpenAI' ? 'OpenAI' : '自定义模型')
        setModel(data.model)
        setBaseUrl(data.base_url ?? '')
      })
      .catch((caught) => { if (!controller.signal.aborted) setError(caught instanceof Error ? caught.message : '无法读取模型设置') })
    return () => controller.abort()
  }, [])

  const save = async () => {
    if (!settings || running || busy) return
    setBusy(true)
    setError('')
    try {
      const response = await fetch('/api/model-settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ variants:settings.variants||[],agent_model_selection:settings.agent_model_selection===true, protocol: settings.protocol ?? 'chat', streaming: settings.streaming, stream_usage: settings.stream_usage, supports_images: settings.supports_images === true, reasoning_effort: settings.reasoning_effort || null, chat_output_tokens_field:settings.chat_output_tokens_field||'max_tokens', context_tokens: settings.context_tokens, output_tokens: settings.output_tokens, provider, model: model.trim(), base_url: provider === 'OpenAI' ? null : baseUrl.trim(), ...(apiKey.trim() ? { api_key: apiKey.trim() } : {}) }),
      })
      const data = await response.json()
      if (!response.ok) throw new Error(typeof data.detail === 'string' ? data.detail : '模型设置格式不正确')
      setApiKey('')
      onSaved(data as ModelInfo)
      onClose()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : '保存失败，请检查后端连接')
    } finally {
      setBusy(false)
    }
  }
  const changedDestination = (provider === 'OpenAI' ? 'https://api.openai.com/v1' : baseUrl.trim().replace(/\/+$/, '')) !== (settings?.base_url ?? '').replace(/\/+$/, '')
  return <dialog ref={dialog} className="model-settings" aria-labelledby="model-settings-title" onCancel={(event) => { event.preventDefault(); if (!busy) onClose() }}>
    <form onSubmit={(event) => { event.preventDefault(); void save() }}>
      <header><div><h2 id="model-settings-title">模型提供商</h2><p>设置用于对话、工具调用和定时任务的模型。</p></div><button type="button" className="icon-button" aria-label="关闭模型设置" disabled={busy} onClick={onClose}><X size={18} /></button></header>
      {!settings && !error ? <p>正在读取设置…</p> : null}
      <fieldset disabled={!settings || busy || running}>
        <label>提供商<select value={provider} onChange={(event) => { setProvider(event.target.value); setApiKey('') }}><option value="自定义模型">自有模型 / 兼容网关 / 本地模型</option><option value="OpenAI">OpenAI API</option></select></label>
        {provider !== 'OpenAI' ? <label>API 地址<input type="url" required value={baseUrl} onChange={(event) => { setBaseUrl(event.target.value); setApiKey('') }} placeholder="API 根地址或完整接口地址" /></label> : null}
        <label>模型名称<input required maxLength={200} value={model} onChange={(event) => setModel(event.target.value)} placeholder="填写提供商支持的模型 ID" /></label>
        <label>API Key<input type="password" autoComplete="new-password" value={apiKey} onChange={(event) => setApiKey(event.target.value)} placeholder={settings?.has_api_key && !changedDestination ? '已配置，留空保留现有 Key' : '无认证的本地模型可留空'} /></label>
        <label>模型接口<select value={settings?.protocol ?? 'chat'} onChange={e => setSettings(s => s ? { ...s, protocol: e.target.value as Settings['protocol'] } : s)}><option value="chat">Chat Completions</option><option value="responses">Responses</option></select></label>
        {settings?.protocol==='chat'?<label>Chat 输出预算字段<select aria-label="Chat输出预算字段" value={settings.chat_output_tokens_field||'max_tokens'} onChange={e=>setSettings(s=>s?{...s,chat_output_tokens_field:e.target.value as 'max_tokens'|'max_completion_tokens'}:s)}><option value="max_tokens">max_tokens（兼容默认）</option><option value="max_completion_tokens">max_completion_tokens（推理与输出总和）</option></select></label>:null}
        <label>推理强度<select aria-label="模型推理强度" value={settings?.reasoning_effort || ''} onChange={e=>setSettings(s=>s?{...s,reasoning_effort:e.target.value||null}:s)}><option value="">提供商默认（不覆盖）</option>{['none','minimal','low','medium','high','xhigh','max','ultra','persistent'].map(effort=><option key={effort} value={effort}>{effort}</option>)}</select><small>仅选择当前模型支持的强度；不支持时可恢复提供商默认。</small></label>
        <label>流式输出<select value={settings?.streaming ? 'on' : 'off'} onChange={e => setSettings(s => s ? { ...s, streaming: e.target.value === 'on' } : s)}><option value="off">关闭（兼容优先）</option><option value="on">开启</option></select></label>
        <label>流式用量报告<select value={settings?.stream_usage ? 'on' : 'off'} onChange={e => setSettings(s => s ? { ...s, stream_usage: e.target.value === 'on' } : s)}><option value="off">关闭</option><option value="on">提供商支持 include_usage</option></select></label>
        <label>图片输入<select aria-label="模型图片输入" value={settings?.supports_images ? 'on' : 'off'} onChange={e=>setSettings(s=>s?{...s,supports_images:e.target.value==='on'}:s)}><option value="off">关闭（文本模型）</option><option value="on">模型支持图片附件和截图</option></select></label>
        <label>上下文窗口 tokens<input type="number" min={8000} value={settings?.context_tokens ?? 32000} onChange={e => setSettings(s => s ? { ...s, context_tokens: Number(e.target.value) } : s)} /></label>
        <label>输出上限 tokens<input type="number" min={512} value={settings?.output_tokens ?? 8192} onChange={e => setSettings(s => s ? { ...s, output_tokens: Number(e.target.value) } : s)} /></label>
        <details><summary>同一供应商的模型目录</summary><small>沿用以上接口和密钥；仅填写供应商实际支持的模型，不自动探测或调用。</small>
          {(settings?.variants||[]).map((variant,index)=><div key={index} className="model-variant"><label>附加模型 {index+1}<input aria-label={`附加模型 ${index+1}`} required maxLength={200} value={variant.model} onChange={e=>setSettings(s=>s?{...s,variants:s.variants?.map((v,i)=>i===index?{...v,model:e.target.value}:v)}:s)}/></label><label>推理强度<select aria-label={`附加模型推理强度 ${index+1}`} value={variant.reasoning_effort||''} onChange={e=>setSettings(s=>s?{...s,variants:s.variants?.map((v,i)=>i===index?{...v,reasoning_effort:e.target.value||null}:v)}:s)}><option value="">提供商默认</option>{['none','minimal','low','medium','high','xhigh','max','ultra','persistent'].map(e=><option key={e}>{e}</option>)}</select></label><label>上下文窗口<input aria-label={`附加模型上下文 ${index+1}`} type="number" min={8000} placeholder="沿用主模型" value={variant.context_tokens??''} onChange={e=>setSettings(s=>s?{...s,variants:s.variants?.map((v,i)=>i===index?{...v,context_tokens:e.target.value?Number(e.target.value):null}:v)}:s)}/></label><label>输出上限<input aria-label={`附加模型输出上限 ${index+1}`} type="number" min={512} placeholder="沿用主模型" value={variant.output_tokens??''} onChange={e=>setSettings(s=>s?{...s,variants:s.variants?.map((v,i)=>i===index?{...v,output_tokens:e.target.value?Number(e.target.value):null}:v)}:s)}/></label><label>图片输入<select aria-label={`附加模型图片输入 ${index+1}`} value={variant.supports_images==null?'inherit':variant.supports_images?'on':'off'} onChange={e=>setSettings(s=>s?{...s,variants:s.variants?.map((v,i)=>i===index?{...v,supports_images:e.target.value==='inherit'?null:e.target.value==='on'}:v)}:s)}><option value="inherit">沿用主模型</option><option value="on">支持图片</option><option value="off">仅文本</option></select></label><button type="button" onClick={()=>setSettings(s=>s?{...s,variants:s.variants?.filter((_,i)=>i!==index)}:s)}>移除模型 {index+1}</button></div>)}
          <button type="button" disabled={(settings?.variants?.length||0)>=16} onClick={()=>setSettings(s=>s?{...s,variants:[...(s.variants||[]),{model:'',reasoning_effort:null}]}:s)}>添加模型</button>
          <label><input type="checkbox" checked={settings?.agent_model_selection===true} onChange={e=>setSettings(s=>s?{...s,agent_model_selection:e.target.checked}:s)}/>允许子智能体选择目录中的模型及推理强度</label>
        </details>
        <small>Key 仅保存在本机服务端，不回显到网页。保存后新任务立即生效，无需重启。</small>
      </fieldset>
      {settings?<ModelCapabilities disabled={busy||running||!!apiKey||model.trim()!==saved.current?.model||changedDestination||settings.protocol!==saved.current?.protocol||settings.reasoning_effort!==saved.current?.reasoning_effort||settings.chat_output_tokens_field!==saved.current?.chat_output_tokens_field||JSON.stringify(settings.variants)!==JSON.stringify(saved.current?.variants)||settings.agent_model_selection!==saved.current?.agent_model_selection}/>:null}
      {running ? <p className="model-settings-notice">任务正在运行，结束后可以修改。</p> : null}
      {error ? <p className="error-box" role="alert">{error}</p> : null}
      <footer><button type="button" disabled={busy} onClick={onClose}>取消</button><button className="model-settings-save" type="submit" disabled={!settings || busy || running}>{busy ? '正在保存…' : '保存并使用'}</button></footer>
    </form>
  </dialog>
}
