import { useEffect, useRef, useState } from 'react'
import { X } from 'lucide-react'
import type { ModelInfo } from '../types'

type Settings = ModelInfo & { base_url: string | null; has_api_key: boolean; protocol: 'chat' | 'responses'; streaming: boolean; stream_usage: boolean; context_tokens: number; output_tokens: number }

export function ModelSettings({ running, onClose, onSaved }: { running: boolean; onClose: () => void; onSaved: (model: ModelInfo) => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [settings, setSettings] = useState<Settings | null>(null)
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
        body: JSON.stringify({ protocol: settings.protocol ?? 'chat', streaming: settings.streaming, stream_usage: settings.stream_usage, context_tokens: settings.context_tokens, output_tokens: settings.output_tokens, provider, model: model.trim(), base_url: provider === 'OpenAI' ? null : baseUrl.trim(), ...(apiKey.trim() ? { api_key: apiKey.trim() } : {}) }),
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
        {provider !== 'OpenAI' ? <label>API Base URL<input type="url" required value={baseUrl} onChange={(event) => { setBaseUrl(event.target.value); setApiKey('') }} placeholder="填写提供商的 API 根地址（通常以 /v1 结尾）" /></label> : null}
        <label>模型名称<input required maxLength={200} value={model} onChange={(event) => setModel(event.target.value)} placeholder="填写提供商支持的模型 ID" /></label>
        <label>API Key<input type="password" autoComplete="new-password" value={apiKey} onChange={(event) => setApiKey(event.target.value)} placeholder={settings?.has_api_key && !changedDestination ? '已配置，留空保留现有 Key' : '无认证的本地模型可留空'} /></label>
        <label>模型接口<select value={settings?.protocol ?? 'chat'} onChange={e => setSettings(s => s ? { ...s, protocol: e.target.value as Settings['protocol'] } : s)}><option value="chat">Chat Completions</option><option value="responses">Responses</option></select></label>
        <label>流式输出<select value={settings?.streaming ? 'on' : 'off'} onChange={e => setSettings(s => s ? { ...s, streaming: e.target.value === 'on' } : s)}><option value="off">关闭（兼容优先）</option><option value="on">开启</option></select></label>
        <label>流式用量报告<select value={settings?.stream_usage ? 'on' : 'off'} onChange={e => setSettings(s => s ? { ...s, stream_usage: e.target.value === 'on' } : s)}><option value="off">关闭</option><option value="on">提供商支持 include_usage</option></select></label>
        <label>上下文窗口 tokens<input type="number" min={8000} value={settings?.context_tokens ?? 32000} onChange={e => setSettings(s => s ? { ...s, context_tokens: Number(e.target.value) } : s)} /></label>
        <label>输出上限 tokens<input type="number" min={512} value={settings?.output_tokens ?? 8192} onChange={e => setSettings(s => s ? { ...s, output_tokens: Number(e.target.value) } : s)} /></label>
        <small>Key 仅保存在本机服务端，不回显到网页。保存后新任务立即生效，无需重启。</small>
      </fieldset>
      {running ? <p className="model-settings-notice">任务正在运行，结束后可以修改。</p> : null}
      {error ? <p className="error-box" role="alert">{error}</p> : null}
      <footer><button type="button" disabled={busy} onClick={onClose}>取消</button><button className="model-settings-save" type="submit" disabled={!settings || busy || running}>{busy ? '正在保存…' : '保存并使用'}</button></footer>
    </form>
  </dialog>
}
