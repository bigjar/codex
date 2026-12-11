import { useEffect, useMemo, useRef, useState } from 'react'
import { Check, PlugZap, Plus, RefreshCw, SlidersHorizontal, Star, Trash2, X } from 'lucide-react'
import type { ModelInfo, ModelProviderInfo, ModelVariantInfo } from '../types'
import { createProviderFromPreset, PROVIDER_PRESETS, REASONING_EFFORTS } from '../lib/model-presets'
import { ModelCapabilities } from './ModelCapabilities'
import '../model-capabilities.css'
import '../model-settings.css'

type StoredSettings = ModelInfo & {
  base_url: string | null
  has_api_key: boolean
  protocol: 'chat' | 'responses'
  streaming: boolean
  stream_usage: boolean
  context_tokens: number
  output_tokens: number
}

type DraftProvider = ModelProviderInfo & {
  api_key_input: string
  original_base_url: string
}

type DiscoveredModel = { id: string; owned_by: string }

function toDraftProviders(data: StoredSettings): {
  providers: DraftProvider[]
  defaultProviderId: string
  defaultModel: string
} {
  const source =
    data.providers && data.providers.length > 0
      ? data.providers
      : [
          {
            id: data.default_provider_id || 'default',
            name: data.provider || '自定义模型',
            preset: data.provider === 'OpenAI' ? 'openai' : 'custom',
            base_url: data.base_url ?? '',
            has_api_key: data.has_api_key,
            protocol: data.protocol ?? 'chat',
            streaming: data.streaming ?? true,
            stream_usage: data.stream_usage ?? false,
            supports_images: data.supports_images === true,
            reasoning_effort: data.reasoning_effort ?? null,
            chat_output_tokens_field: data.chat_output_tokens_field || 'max_tokens',
            context_tokens: data.context_tokens ?? 32000,
            output_tokens: data.output_tokens ?? 8192,
            models: [
              ...(data.model
                ? [
                    {
                      model: data.model,
                      reasoning_effort: data.reasoning_effort ?? null,
                      context_tokens: data.context_tokens,
                      output_tokens: data.output_tokens,
                      supports_images: data.supports_images,
                    },
                  ]
                : []),
              ...(data.variants || []),
            ],
          },
        ]

  const providers: DraftProvider[] = source.map((p) => ({
    ...p,
    models: p.models.map((m) => ({ ...m })),
    api_key_input: '',
    original_base_url: p.base_url,
  }))
  const defaultProviderId =
    providers.find((p) => p.id === (data.default_provider_id || 'default'))?.id ||
    providers[0]?.id ||
    'default'
  const defProvider = providers.find((p) => p.id === defaultProviderId) || providers[0]
  const defaultModel =
    defProvider?.models.find((m) => m.model === data.model)?.model ||
    defProvider?.models[0]?.model ||
    ''
  return { providers, defaultProviderId, defaultModel }
}

export interface ModelProvidersManagerProps {
  mode: 'embedded' | 'dialog'
  running: boolean
  visible?: boolean
  onSaved: (model: ModelInfo) => void
  onClose?: () => void
}

export function ModelProvidersManager({
  mode,
  running,
  visible = true,
  onSaved,
  onClose,
}: ModelProvidersManagerProps) {
  const [loaded, setLoaded] = useState(false)
  const [providers, setProviders] = useState<DraftProvider[]>([])
  const [selectedId, setSelectedId] = useState('')
  const [defaultProviderId, setDefaultProviderId] = useState('')
  const [defaultModel, setDefaultModel] = useState('')
  const [agentModelSelection, setAgentModelSelection] = useState(false)
  const [showPresets, setShowPresets] = useState(false)
  const [newModelInput, setNewModelInput] = useState('')
  const [expandedModelKey, setExpandedModelKey] = useState<string | null>(null)
  const [discoverBusy, setDiscoverBusy] = useState(false)
  const [discovered, setDiscovered] = useState<DiscoveredModel[] | null>(null)
  const [discoverFilter, setDiscoverFilter] = useState('')
  const [discoverError, setDiscoverError] = useState('')
  const [testBusy, setTestBusy] = useState(false)
  const [testResult, setTestResult] = useState<{ ok: boolean; message: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [savedNotice, setSavedNotice] = useState('')
  const savedSnapshot = useRef('')

  const serializeState = (
    list: DraftProvider[],
    defPid: string,
    defModel: string,
    agentSel: boolean,
  ) =>
    JSON.stringify({
      defPid,
      defModel,
      agentSel,
      providers: list.map((p) => ({
        id: p.id,
        name: p.name.trim(),
        preset: p.preset || null,
        base_url: p.base_url.trim().replace(/\/+$/, ''),
        has_new_key: p.api_key_input.trim().length > 0,
        protocol: p.protocol,
        streaming: p.streaming,
        stream_usage: p.stream_usage,
        supports_images: p.supports_images,
        reasoning_effort: p.reasoning_effort || null,
        chat_output_tokens_field: p.chat_output_tokens_field,
        context_tokens: p.context_tokens,
        output_tokens: p.output_tokens,
        models: p.models,
      })),
    })

  const dirtyRef = useRef(false)

  useEffect(() => {
    if (!visible || dirtyRef.current) return
    const controller = new AbortController()
    fetch('/api/model-settings', { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) throw new Error('无法读取模型设置')
        const data = (await response.json()) as StoredSettings
        const next = toDraftProviders(data)
        setProviders(next.providers)
        setSelectedId((prev) =>
          next.providers.some((p) => p.id === prev) ? prev : next.defaultProviderId,
        )
        setDefaultProviderId(next.defaultProviderId)
        setDefaultModel(next.defaultModel)
        setAgentModelSelection(data.agent_model_selection === true)
        savedSnapshot.current = serializeState(
          next.providers,
          next.defaultProviderId,
          next.defaultModel,
          data.agent_model_selection === true,
        )
        setLoaded(true)
      })
      .catch((caught) => {
        if (!controller.signal.aborted) {
          setError(caught instanceof Error ? caught.message : '无法读取模型设置')
          setLoaded(true)
        }
      })
    return () => controller.abort()
  }, [visible])

  const activeProvider = useMemo(
    () => providers.find((p) => p.id === selectedId) || providers[0],
    [providers, selectedId],
  )

  const dirty = useMemo(() => {
    if (!loaded) return false
    return (
      serializeState(providers, defaultProviderId, defaultModel, agentModelSelection) !==
      savedSnapshot.current
    )
  }, [loaded, providers, defaultProviderId, defaultModel, agentModelSelection])
  dirtyRef.current = dirty

  const updateProvider = (id: string, updater: (prev: DraftProvider) => DraftProvider) => {
    setSavedNotice('')
    setProviders((current) => current.map((p) => (p.id === id ? updater(p) : p)))
  }

  const selectProvider = (id: string) => {
    setSelectedId(id)
    setDiscovered(null)
    setDiscoverError('')
    setDiscoverFilter('')
    setTestResult(null)
    setNewModelInput('')
    setExpandedModelKey(null)
  }

  const addProvider = (presetId: string) => {
    const preset = PROVIDER_PRESETS.find((p) => p.id === presetId) || PROVIDER_PRESETS[0]
    const created = createProviderFromPreset(preset, new Set(providers.map((p) => p.id)))
    const draft: DraftProvider = {
      ...created,
      api_key_input: '',
      original_base_url: '',
    }
    setProviders((current) => [...current, draft])
    selectProvider(draft.id)
    setShowPresets(false)
    setSavedNotice('')
  }

  const removeProvider = (id: string) => {
    if (providers.length <= 1) return
    const next = providers.filter((p) => p.id !== id)
    setProviders(next)
    if (selectedId === id) {
      selectProvider(next[0].id)
    }
    if (defaultProviderId === id) {
      setDefaultProviderId(next[0].id)
      setDefaultModel(next[0].models[0]?.model || '')
    }
    setSavedNotice('')
  }

  const addModelToActive = (rawName: string) => {
    if (!activeProvider) return
    const name = rawName.trim()
    if (!name) return
    if (activeProvider.models.some((m) => m.model === name)) {
      setNewModelInput('')
      return
    }
    updateProvider(activeProvider.id, (p) => ({
      ...p,
      models: [...p.models, { model: name, reasoning_effort: null }],
    }))
    if (!defaultModel || (activeProvider.id === defaultProviderId && !activeProvider.models.length)) {
      setDefaultProviderId(activeProvider.id)
      setDefaultModel(name)
    }
    setNewModelInput('')
  }

  const removeModelFromActive = (modelName: string) => {
    if (!activeProvider) return
    const remaining = activeProvider.models.filter((m) => m.model !== modelName)
    updateProvider(activeProvider.id, (p) => ({ ...p, models: remaining }))
    if (defaultProviderId === activeProvider.id && defaultModel === modelName) {
      if (remaining[0]) {
        setDefaultModel(remaining[0].model)
      } else {
        const fallback = providers.find((p) => p.id !== activeProvider.id && p.models.length > 0)
        if (fallback) {
          setDefaultProviderId(fallback.id)
          setDefaultModel(fallback.models[0].model)
        } else {
          setDefaultModel('')
        }
      }
    }
  }

  const updateModelVariant = (
    providerId: string,
    modelName: string,
    patch: Partial<ModelVariantInfo>,
  ) => {
    updateProvider(providerId, (p) => ({
      ...p,
      models: p.models.map((m) => (m.model === modelName ? { ...m, ...patch } : m)),
    }))
  }

  const discoverModels = async () => {
    if (!activeProvider || discoverBusy) return
    setDiscoverBusy(true)
    setDiscoverError('')
    try {
      const response = await fetch('/api/model-settings/discover', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          provider_id: activeProvider.id,
          base_url: activeProvider.base_url.trim(),
          ...(activeProvider.api_key_input.trim()
            ? { api_key: activeProvider.api_key_input.trim() }
            : {}),
        }),
      })
      const data = await response.json()
      if (!response.ok) throw new Error(data.detail || '无法获取模型列表')
      setDiscovered(data.models || [])
    } catch (caught) {
      setDiscoverError(caught instanceof Error ? caught.message : '拉取模型列表失败')
    } finally {
      setDiscoverBusy(false)
    }
  }

  const testConnection = async () => {
    if (!activeProvider || testBusy) return
    const targetModel =
      (activeProvider.id === defaultProviderId && defaultModel) ||
      activeProvider.models[0]?.model ||
      newModelInput.trim()
    if (!targetModel) {
      setTestResult({ ok: false, message: '请先添加或输入至少一个模型名称再测试连接。' })
      return
    }
    setTestBusy(true)
    setTestResult(null)
    try {
      const response = await fetch('/api/model-settings/test', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          provider_id: activeProvider.id,
          base_url: activeProvider.base_url.trim(),
          protocol: activeProvider.protocol,
          model: targetModel,
          chat_output_tokens_field: activeProvider.chat_output_tokens_field,
          ...(activeProvider.api_key_input.trim()
            ? { api_key: activeProvider.api_key_input.trim() }
            : {}),
        }),
      })
      const data = await response.json()
      if (!response.ok) throw new Error(data.detail || '测试请求失败')
      setTestResult({ ok: data.ok === true, message: data.message || (data.ok ? '连接成功' : '连接失败') })
    } catch (caught) {
      setTestResult({
        ok: false,
        message: caught instanceof Error ? caught.message : '连接测试失败',
      })
    } finally {
      setTestBusy(false)
    }
  }

  const save = async () => {
    if (!loaded || running || busy || providers.length === 0) return
    setBusy(true)
    setError('')
    setSavedNotice('')
    try {
      const normalizedProviders = providers.map((p) => {
        const models =
          p.id === activeProvider?.id && newModelInput.trim() && !p.models.some((m) => m.model === newModelInput.trim())
            ? [...p.models, { model: newModelInput.trim(), reasoning_effort: null }]
            : p.models
        return {
          id: p.id,
          name: p.name.trim(),
          preset: p.preset || null,
          base_url: p.base_url.trim(),
          ...(p.api_key_input.trim() ? { api_key: p.api_key_input.trim() } : { api_key: '' }),
          protocol: p.protocol,
          streaming: p.streaming,
          stream_usage: p.stream_usage,
          supports_images: p.supports_images,
          reasoning_effort: p.reasoning_effort || null,
          chat_output_tokens_field: p.chat_output_tokens_field || 'max_tokens',
          context_tokens: p.context_tokens,
          output_tokens: p.output_tokens,
          models: models.map((m) => ({
            model: m.model.trim(),
            reasoning_effort: m.reasoning_effort || null,
            context_tokens: m.context_tokens ?? null,
            output_tokens: m.output_tokens ?? null,
            supports_images: m.supports_images ?? null,
          })),
        }
      })

      const resolvedDefProvider =
        normalizedProviders.find((p) => p.id === defaultProviderId) || normalizedProviders[0]
      const resolvedDefModel =
        resolvedDefProvider?.models.find((m) => m.model === defaultModel)?.model ||
        resolvedDefProvider?.models[0]?.model ||
        ''

      const response = await fetch('/api/model-settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          multi_provider: true,
          default_provider_id: resolvedDefProvider?.id,
          default_model: resolvedDefModel,
          agent_model_selection: agentModelSelection,
          providers: normalizedProviders,
        }),
      })
      const data = await response.json()
      if (!response.ok) {
        throw new Error(typeof data.detail === 'string' ? data.detail : '模型设置格式不正确')
      }
      const refreshed = toDraftProviders(data as StoredSettings)
      setProviders(refreshed.providers)
      setDefaultProviderId(refreshed.defaultProviderId)
      setDefaultModel(refreshed.defaultModel)
      setNewModelInput('')
      savedSnapshot.current = serializeState(
        refreshed.providers,
        refreshed.defaultProviderId,
        refreshed.defaultModel,
        (data as StoredSettings).agent_model_selection === true,
      )
      setSavedNotice('模型配置已保存，新任务立即生效。')
      onSaved(data as ModelInfo)
      if (mode === 'dialog') onClose?.()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : '保存失败，请检查后端连接')
    } finally {
      setBusy(false)
    }
  }

  const filteredDiscovered = useMemo(() => {
    if (!discovered) return []
    const q = discoverFilter.trim().toLowerCase()
    return q ? discovered.filter((m) => m.id.toLowerCase().includes(q)) : discovered
  }, [discovered, discoverFilter])

  const changedDestination =
    activeProvider &&
    activeProvider.base_url.trim().replace(/\/+$/, '') !==
      activeProvider.original_base_url.trim().replace(/\/+$/, '')

  return (
    <form
      className={`model-manager model-manager--${mode}`}
      onSubmit={(event) => {
        event.preventDefault()
        void save()
      }}
    >
      {mode === 'dialog' ? (
        <header>
          <div>
            <h2 id="model-settings-title">模型提供商</h2>
            <p>可同时管理多个模型供应商，在聊天输入框一键跨供应商切换。</p>
          </div>
          <button
            type="button"
            className="icon-button"
            aria-label="关闭模型设置"
            disabled={busy}
            onClick={onClose}
          >
            <X size={18} />
          </button>
        </header>
      ) : (
        <header className="settings-section-header">
          <div>
            <h2>模型提供商</h2>
            <p>同时管理多个模型供应商；点击获取模型列表或测试连接，保存后新任务立即生效。</p>
          </div>
        </header>
      )}

      {!loaded && !error ? <p>正在读取模型设置…</p> : null}

      {loaded && activeProvider ? (
        <fieldset disabled={busy || running} style={{ border: 0, padding: 0, margin: 0, minWidth: 0 }}>
          <div className="model-manager-layout">
            <aside className="model-provider-rail" aria-label="供应商列表">
              <div className="model-provider-rail-title">
                <span>已配置供应商（{providers.length}）</span>
              </div>
              <div className="model-provider-list">
                {providers.map((p) => {
                  const isDefault = p.id === defaultProviderId
                  const isSelected = p.id === activeProvider.id
                  return (
                    <button
                      key={p.id}
                      type="button"
                      className={`model-provider-item${isSelected ? ' selected' : ''}`}
                      onClick={() => selectProvider(p.id)}
                    >
                      <span className="model-provider-item-head">
                        <span className="model-provider-item-name">{p.name || '未命名供应商'}</span>
                        {isDefault ? <span className="model-badge model-badge--primary">默认</span> : null}
                      </span>
                      <span className="model-provider-item-meta">
                        <span>{p.protocol === 'responses' ? 'Responses' : 'Chat'}</span>
                        <span>·</span>
                        <span>{p.models.length} 个模型</span>
                      </span>
                    </button>
                  )
                })}
              </div>

              <button
                type="button"
                className="model-add-provider-btn"
                disabled={providers.length >= 16}
                onClick={() => setShowPresets((v) => !v)}
              >
                <Plus size={14} />
                添加供应商
              </button>

              {showPresets ? (
                <div className="model-preset-grid" role="group" aria-label="选择供应商预设">
                  {PROVIDER_PRESETS.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      className="model-preset-item"
                      onClick={() => addProvider(preset.id)}
                    >
                      <strong>{preset.name}</strong>
                      <small>{preset.description}</small>
                    </button>
                  ))}
                </div>
              ) : null}
            </aside>

            <div className="model-provider-detail">
              <section className="model-card" aria-label="连接配置">
                <div className="model-card-header">
                  <h3>{activeProvider.name || '供应商连接'}</h3>
                  {providers.length > 1 ? (
                    <button
                      type="button"
                      className="model-btn model-btn--danger"
                      onClick={() => removeProvider(activeProvider.id)}
                    >
                      <Trash2 size={13} />
                      移除供应商
                    </button>
                  ) : null}
                </div>

                <div className="model-grid-2">
                  <label className="model-field">
                    供应商名称
                    <input
                      aria-label="供应商名称"
                      required
                      maxLength={80}
                      value={activeProvider.name}
                      onChange={(e) =>
                        updateProvider(activeProvider.id, (p) => ({ ...p, name: e.target.value }))
                      }
                      placeholder="例如 OpenAI / OpenRouter / 本地 Ollama"
                    />
                  </label>
                  <label className="model-field">
                    接口协议
                    <select
                      aria-label="模型接口"
                      value={activeProvider.protocol}
                      onChange={(e) =>
                        updateProvider(activeProvider.id, (p) => ({
                          ...p,
                          protocol: e.target.value as 'chat' | 'responses',
                        }))
                      }
                    >
                      <option value="responses">Responses</option>
                      <option value="chat">Chat Completions</option>
                    </select>
                  </label>
                </div>

                <label className="model-field">
                  API 地址
                  <input
                    aria-label="API 地址"
                    type="url"
                    required
                    value={activeProvider.base_url}
                    onChange={(e) =>
                      updateProvider(activeProvider.id, (p) => ({
                        ...p,
                        base_url: e.target.value,
                        api_key_input: '',
                      }))
                    }
                    placeholder="https://api.openai.com/v1 或完整接口地址"
                  />
                </label>

                <div className="model-grid-2">
                  <label className="model-field">
                    API Key
                    <input
                      aria-label="API Key"
                      type="password"
                      autoComplete="new-password"
                      value={activeProvider.api_key_input}
                      onChange={(e) =>
                        updateProvider(activeProvider.id, (p) => ({
                          ...p,
                          api_key_input: e.target.value,
                        }))
                      }
                      placeholder={
                        activeProvider.has_api_key && !changedDestination
                          ? '已配置，留空保留现有 Key'
                          : '无认证的本地模型可留空'
                      }
                    />
                  </label>

                  <label className="model-field">
                    默认推理强度
                    <select
                      aria-label="模型推理强度"
                      value={activeProvider.reasoning_effort || ''}
                      onChange={(e) => {
                        const effort = e.target.value || null
                        updateProvider(activeProvider.id, (p) => ({
                          ...p,
                          reasoning_effort: effort,
                          models: p.models.map((m) =>
                            p.id === defaultProviderId && m.model === defaultModel
                              ? { ...m, reasoning_effort: effort }
                              : m,
                          ),
                        }))
                      }}
                    >
                      <option value="">提供商默认（不覆盖）</option>
                      {REASONING_EFFORTS.map((effort) => (
                        <option key={effort} value={effort}>
                          {effort}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>

                <div className="model-action-bar">
                  <button
                    type="button"
                    className="model-btn"
                    disabled={testBusy || !activeProvider.base_url.trim()}
                    onClick={() => void testConnection()}
                  >
                    <PlugZap size={13} />
                    {testBusy ? '正在测试…' : '测试连接'}
                  </button>
                  <button
                    type="button"
                    className="model-btn"
                    disabled={discoverBusy || !activeProvider.base_url.trim()}
                    onClick={() => void discoverModels()}
                  >
                    <RefreshCw size={13} />
                    {discoverBusy ? '正在拉取…' : '获取模型列表'}
                  </button>
                  {testResult ? (
                    <span
                      className={`model-test-status ${testResult.ok ? 'ok' : 'err'}`}
                      role="status"
                    >
                      {testResult.message}
                    </span>
                  ) : null}
                </div>
                {discoverError ? (
                  <p className="error-box" role="alert">
                    {discoverError}
                  </p>
                ) : null}
              </section>

              <section className="model-card" aria-label="已启用模型">
                <div className="model-card-header">
                  <h3>模型列表（{activeProvider.models.length}）</h3>
                  <small style={{ color: 'var(--muted)' }}>
                    设为默认后作为新对话首选模型；聊天时可随时跨供应商切换。
                  </small>
                </div>

                <div className="model-rows">
                  {activeProvider.models.map((item) => {
                    const rowKey = `${activeProvider.id}::${item.model}`
                    const isDefault =
                      activeProvider.id === defaultProviderId && item.model === defaultModel
                    const isExpanded = expandedModelKey === rowKey
                    const effectiveImages = item.supports_images ?? activeProvider.supports_images
                    const effectiveEffort = item.reasoning_effort ?? activeProvider.reasoning_effort
                    return (
                      <div key={rowKey} className="model-row">
                        <div className="model-row-main">
                          <div className="model-row-title">
                            <span className="model-row-id" title={item.model}>
                              {item.model}
                            </span>
                            {isDefault ? (
                              <span className="model-badge model-badge--primary">默认</span>
                            ) : null}
                            {effectiveEffort ? (
                              <span className="model-badge">{effectiveEffort}</span>
                            ) : null}
                            {effectiveImages ? <span className="model-badge">图片</span> : null}
                          </div>
                          <div className="model-row-actions">
                            {!isDefault ? (
                              <button
                                type="button"
                                className="model-btn"
                                onClick={() => {
                                  setDefaultProviderId(activeProvider.id)
                                  setDefaultModel(item.model)
                                }}
                              >
                                <Star size={12} />
                                设为默认
                              </button>
                            ) : null}
                            <button
                              type="button"
                              className="model-btn"
                              aria-expanded={isExpanded}
                              onClick={() =>
                                setExpandedModelKey(isExpanded ? null : rowKey)
                              }
                            >
                              <SlidersHorizontal size={12} />
                              参数
                            </button>
                            <button
                              type="button"
                              className="model-btn model-btn--danger"
                              aria-label={`移除模型 ${item.model}`}
                              disabled={activeProvider.models.length <= 1}
                              onClick={() => removeModelFromActive(item.model)}
                            >
                              <Trash2 size={12} />
                            </button>
                          </div>
                        </div>

                        {isExpanded ? (
                          <div className="model-row-editor">
                            <label className="model-field">
                              推理强度覆盖
                              <select
                                aria-label={`模型推理强度 ${item.model}`}
                                value={item.reasoning_effort || ''}
                                onChange={(e) =>
                                  updateModelVariant(activeProvider.id, item.model, {
                                    reasoning_effort: e.target.value || null,
                                  })
                                }
                              >
                                <option value="">沿用供应商默认</option>
                                {REASONING_EFFORTS.map((effort) => (
                                  <option key={effort} value={effort}>
                                    {effort}
                                  </option>
                                ))}
                              </select>
                            </label>
                            <label className="model-field">
                              图片输入
                              <select
                                aria-label={`模型图片输入 ${item.model}`}
                                value={
                                  item.supports_images == null
                                    ? 'inherit'
                                    : item.supports_images
                                      ? 'on'
                                      : 'off'
                                }
                                onChange={(e) =>
                                  updateModelVariant(activeProvider.id, item.model, {
                                    supports_images:
                                      e.target.value === 'inherit'
                                        ? null
                                        : e.target.value === 'on',
                                  })
                                }
                              >
                                <option value="inherit">沿用供应商默认</option>
                                <option value="on">支持图片</option>
                                <option value="off">仅文本</option>
                              </select>
                            </label>
                            <label className="model-field">
                              上下文窗口 tokens
                              <input
                                aria-label={`模型上下文 ${item.model}`}
                                type="number"
                                min={8000}
                                placeholder={`沿用 ${activeProvider.context_tokens}`}
                                value={item.context_tokens ?? ''}
                                onChange={(e) =>
                                  updateModelVariant(activeProvider.id, item.model, {
                                    context_tokens: e.target.value
                                      ? Number(e.target.value)
                                      : null,
                                  })
                                }
                              />
                            </label>
                            <label className="model-field">
                              输出上限 tokens
                              <input
                                aria-label={`模型输出上限 ${item.model}`}
                                type="number"
                                min={512}
                                placeholder={`沿用 ${activeProvider.output_tokens}`}
                                value={item.output_tokens ?? ''}
                                onChange={(e) =>
                                  updateModelVariant(activeProvider.id, item.model, {
                                    output_tokens: e.target.value
                                      ? Number(e.target.value)
                                      : null,
                                  })
                                }
                              />
                            </label>
                          </div>
                        ) : null}
                      </div>
                    )
                  })}
                </div>

                <div className="model-add-inline">
                  <input
                    aria-label="新增模型名称"
                    maxLength={200}
                    value={newModelInput}
                    onChange={(e) => setNewModelInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') {
                        e.preventDefault()
                        addModelToActive(newModelInput)
                      }
                    }}
                    placeholder="输入模型 ID（如 gpt-5.4 / deepseek-chat），回车添加"
                  />
                  <button
                    type="button"
                    className="model-btn"
                    disabled={!newModelInput.trim() || activeProvider.models.length >= 32}
                    onClick={() => addModelToActive(newModelInput)}
                  >
                    <Plus size={13} />
                    添加模型
                  </button>
                </div>

                {discovered ? (
                  <div className="model-discover-panel" role="region" aria-label="可用模型列表">
                    <div className="model-card-header">
                      <strong>发现 {discovered.length} 个可用模型</strong>
                      <button
                        type="button"
                        className="model-btn"
                        onClick={() => setDiscovered(null)}
                      >
                        收起
                      </button>
                    </div>
                    <input
                      aria-label="筛选可用模型"
                      value={discoverFilter}
                      onChange={(e) => setDiscoverFilter(e.target.value)}
                      placeholder="按关键字搜索模型…"
                      style={{
                        padding: '6px 9px',
                        borderRadius: 6,
                        border: '1px solid var(--line)',
                        background: 'var(--panel)',
                        color: 'var(--text)',
                        fontSize: 12,
                      }}
                    />
                    <div className="model-discover-list">
                      {filteredDiscovered.length === 0 ? (
                        <small style={{ color: 'var(--muted)' }}>未匹配到模型。</small>
                      ) : (
                        filteredDiscovered.map((candidate) => {
                          const enabled = activeProvider.models.some(
                            (m) => m.model === candidate.id,
                          )
                          return (
                            <div key={candidate.id} className="model-discover-item">
                              <span>{candidate.id}</span>
                              <button
                                type="button"
                                className="model-btn"
                                disabled={!enabled && activeProvider.models.length >= 32}
                                onClick={() =>
                                  enabled
                                    ? removeModelFromActive(candidate.id)
                                    : addModelToActive(candidate.id)
                                }
                              >
                                {enabled ? (
                                  <>
                                    <Check size={12} /> 已添加
                                  </>
                                ) : (
                                  <>
                                    <Plus size={12} /> 添加
                                  </>
                                )}
                              </button>
                            </div>
                          )
                        })
                      )}
                    </div>
                  </div>
                ) : null}

                <label className="model-checkbox-row">
                  <input
                    type="checkbox"
                    checked={agentModelSelection}
                    onChange={(e) => setAgentModelSelection(e.target.checked)}
                  />
                  允许子智能体选择目录中的模型及推理强度
                </label>
              </section>

              <details className="model-advanced">
                <summary>高级协议与默认参数</summary>
                <div className="model-advanced-body">
                  <div className="model-grid-2">
                    <label className="model-field">
                      流式输出
                      <select
                        value={activeProvider.streaming ? 'on' : 'off'}
                        onChange={(e) =>
                          updateProvider(activeProvider.id, (p) => ({
                            ...p,
                            streaming: e.target.value === 'on',
                          }))
                        }
                      >
                        <option value="on">开启</option>
                        <option value="off">关闭（兼容优先）</option>
                      </select>
                    </label>
                    <label className="model-field">
                      流式用量报告
                      <select
                        value={activeProvider.stream_usage ? 'on' : 'off'}
                        onChange={(e) =>
                          updateProvider(activeProvider.id, (p) => ({
                            ...p,
                            stream_usage: e.target.value === 'on',
                          }))
                        }
                      >
                        <option value="off">关闭</option>
                        <option value="on">提供商支持 include_usage</option>
                      </select>
                    </label>
                    <label className="model-field">
                      默认图片输入
                      <select
                        aria-label="模型图片输入"
                        value={activeProvider.supports_images ? 'on' : 'off'}
                        onChange={(e) =>
                          updateProvider(activeProvider.id, (p) => ({
                            ...p,
                            supports_images: e.target.value === 'on',
                          }))
                        }
                      >
                        <option value="off">关闭（文本模型）</option>
                        <option value="on">支持图片附件和截图</option>
                      </select>
                    </label>
                    {activeProvider.protocol === 'chat' ? (
                      <label className="model-field">
                        Chat 输出预算字段
                        <select
                          aria-label="Chat输出预算字段"
                          value={activeProvider.chat_output_tokens_field || 'max_tokens'}
                          onChange={(e) =>
                            updateProvider(activeProvider.id, (p) => ({
                              ...p,
                              chat_output_tokens_field: e.target.value as
                                | 'max_tokens'
                                | 'max_completion_tokens',
                            }))
                          }
                        >
                          <option value="max_tokens">max_tokens（兼容默认）</option>
                          <option value="max_completion_tokens">
                            max_completion_tokens（推理与输出总和）
                          </option>
                        </select>
                      </label>
                    ) : null}
                    <label className="model-field">
                      默认上下文窗口 tokens
                      <input
                        type="number"
                        min={8000}
                        value={activeProvider.context_tokens}
                        onChange={(e) =>
                          updateProvider(activeProvider.id, (p) => ({
                            ...p,
                            context_tokens: Number(e.target.value),
                          }))
                        }
                      />
                    </label>
                    <label className="model-field">
                      默认输出上限 tokens
                      <input
                        type="number"
                        min={512}
                        value={activeProvider.output_tokens}
                        onChange={(e) =>
                          updateProvider(activeProvider.id, (p) => ({
                            ...p,
                            output_tokens: Number(e.target.value),
                          }))
                        }
                      />
                    </label>
                  </div>
                </div>
              </details>

              <ModelCapabilities disabled={busy || running || dirty} />
            </div>
          </div>
        </fieldset>
      ) : null}

      {running ? <p className="model-settings-notice">任务正在运行，结束后可以修改。</p> : null}
      {error ? (
        <p className="error-box" role="alert">
          {error}
        </p>
      ) : null}
      {savedNotice ? (
        <p className="model-test-status ok" role="status">
          {savedNotice}
        </p>
      ) : null}

      <footer className="model-manager-footer">
        <small style={{ color: 'var(--muted)' }}>
          Key 仅保存在本机服务端，不回显到网页。保存后新任务立即生效，无需重启。
        </small>
        <div className="model-manager-footer-actions">
          {mode === 'dialog' ? (
            <button type="button" className="model-btn" disabled={busy} onClick={onClose}>
              取消
            </button>
          ) : null}
          <button
            className="model-btn model-btn--primary model-settings-save"
            type="submit"
            disabled={!loaded || busy || running || providers.length === 0}
          >
            {busy ? '正在保存…' : '保存并使用'}
          </button>
        </div>
      </footer>
    </form>
  )
}

export function ModelSettings({
  running,
  onClose,
  onSaved,
}: {
  running: boolean
  onClose: () => void
  onSaved: (model: ModelInfo) => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    dialog.current?.showModal()
  }, [])
  return (
    <dialog
      ref={dialog}
      className="model-settings model-settings--wide"
      aria-labelledby="model-settings-title"
      onCancel={(event) => {
        event.preventDefault()
        onClose()
      }}
    >
      <ModelProvidersManager mode="dialog" running={running} onClose={onClose} onSaved={onSaved} />
    </dialog>
  )
}
