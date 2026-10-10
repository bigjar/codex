import { ArrowUp, Check, ChevronDown, Eye, Folder, Package, ShieldAlert, ShieldCheck, Sparkles, Square, X } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { ExecutionMode, PermissionMode } from '../types'
import type { Plugin } from '../lib/integrations'
import { pluginPrompt, type PluginReference } from './PluginMention'
import { PluginPicker } from './PluginPicker'
import '../plugin-picker.css'

type ComposerProps = {
  projectName: string
  plugins: Plugin[]
  pluginsLoading: boolean
  pluginsError: string
  onRefreshPlugins: () => void
  onManagePlugins: () => void
  reference?: {path: string; nonce: number}
  running: boolean
  onSubmit: (value: string) => void
  onStop: () => void
  compact?: boolean
  onModelSettings: () => void
  modelName: string
  permissionMode: PermissionMode
  fullAccessApproved: boolean
  onPermissionChange: (mode: PermissionMode, approved: boolean) => void
  executionMode: ExecutionMode
  onExecutionModeChange: (mode: ExecutionMode) => void
}

const permissionOptions: Array<{
  mode: PermissionMode
  label: string
  detail: string
  icon: typeof Eye
}> = [
  { mode: 'read-only', label: '只读', detail: '可读取工作区，不修改或运行脚本', icon: Eye },
  { mode: 'workspace-write', label: '工作区写入', detail: '限制在当前项目，危险操作逐次批准', icon: ShieldCheck },
  { mode: 'full-access', label: '完全访问', detail: '可访问本机文件并运行任意命令，启用前需要批准', icon: ShieldAlert },
]

function fitTextarea(textarea: HTMLTextAreaElement) {
  if (!textarea.clientWidth) return
  textarea.style.height = '0px'
  textarea.style.height = `${textarea.scrollHeight}px`
}

export function Composer({
  projectName,
  plugins,
  pluginsLoading,
  pluginsError,
  onRefreshPlugins,
  onManagePlugins,
  reference,
  running,
  onSubmit,
  onStop,
  compact = false,
  modelName,
  onModelSettings,
  permissionMode,
  fullAccessApproved,
  onPermissionChange,
  executionMode,
  onExecutionModeChange,
}: ComposerProps) {
  const [value, setValue] = useState('')
  const [selectedPlugins, setSelectedPlugins] = useState<PluginReference[]>([])
  const unavailable = selectedPlugins.some(p => !plugins.some(plugin => plugin.id === p.id && plugin.enabled && plugin.ready))
  const pluginsBlocked = selectedPlugins.length > 0 && (pluginsLoading || !!pluginsError || unavailable)
  useEffect(() => {if(reference) {setValue(current=>current + (current ? '\n' : '') + `请参考项目文件：${reference.path}`); textareaRef.current?.focus()}}, [reference])
  const [permissionOpen, setPermissionOpen] = useState(false)
  const [confirmFullAccess, setConfirmFullAccess] = useState(false)
  const textareaRef = useRef<HTMLTextAreaElement>(null)
  const activePermission = permissionOptions.find((option) => option.mode === permissionMode) ?? permissionOptions[1]
  const PermissionIcon = activePermission.icon

  useLayoutEffect(() => {
    if (textareaRef.current) fitTextarea(textareaRef.current)
  }, [value])

  useEffect(() => {
    const textarea = textareaRef.current
    if (!textarea) return
    let previousWidth = textarea.clientWidth
    const observer = new ResizeObserver(() => {
      if (textarea.clientWidth === previousWidth) return
      previousWidth = textarea.clientWidth
      fitTextarea(textarea)
    })
    observer.observe(textarea)
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        textareaRef.current?.focus()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const submit = () => {
    const prompt = value.trim()
    if (!prompt || running || pluginsBlocked) return
    if (permissionMode === 'full-access' && !fullAccessApproved) {
      setConfirmFullAccess(true)
      return
    }
    onSubmit(pluginPrompt(prompt, selectedPlugins))
    setValue('')
    setSelectedPlugins([])
  }

  const selectPermission = (mode: PermissionMode) => {
    setPermissionOpen(false)
    if (mode === 'full-access') {
      setConfirmFullAccess(true)
      return
    }
    setConfirmFullAccess(false)
    onPermissionChange(mode, false)
  }

  return (
    <div className={`composer ${compact ? 'composer--compact' : ''}`}>
      <div className="composer-context"><Folder size={14} /><span>{projectName}</span></div>
      <textarea
        ref={textareaRef}
        aria-label="描述你想完成的任务"
        placeholder="描述你想完成的任务…"
        value={value}
        onChange={(event) => setValue(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault()
            submit()
          }
        }}
      />
      {selectedPlugins.length ? <div className="composer-plugin-references" aria-label="已选择的插件">
        {selectedPlugins.map(plugin => <span key={plugin.id} className="plugin-mention"><Package size={14}/><span>{plugin.name}</span><button type="button" aria-label={`移除插件：${plugin.name}`} onClick={() => {setSelectedPlugins(current => current.filter(p => p.id !== plugin.id)); textareaRef.current?.focus({preventScroll: true})}}><X size={13}/></button></span>)}
        {pluginsBlocked ? <small role="status">{pluginsLoading ? '正在确认插件状态…' : pluginsError ? '插件状态读取失败，请点 + 重试或移除插件。' : '所选插件已停用、断开或卸载，请移除后发送。'}</small> : null}
      </div> : null}
      <div className="composer-toolbar">
        <div className="composer-tools">
          <PluginPicker plugins={plugins} selected={selectedPlugins} loading={pluginsLoading} error={pluginsError} disabled={running}
            onSelect={plugin => {setSelectedPlugins(current => current.some(p => p.id === plugin.id) ? current : [...current, {id: plugin.id, name: plugin.name}]); setPermissionOpen(false); textareaRef.current?.focus({preventScroll: true})}}
            onRefresh={onRefreshPlugins} onManage={onManagePlugins}/>
          <div className="permission-control">
            <button
              className={`mode-button permission-trigger permission-trigger--${permissionMode}`}
              onClick={() => setPermissionOpen((open) => !open)}
              disabled={running}
              aria-expanded={permissionOpen}
              aria-haspopup="menu"
              aria-label={`权限：${activePermission.label}`}
            >
              <PermissionIcon size={15} />
              <span>{activePermission.label}</span>
              {permissionMode === 'full-access' && fullAccessApproved ? <Check size={12} /> : <ChevronDown size={13} />}
            </button>
            {permissionOpen ? (
              <div className="permission-menu" role="menu">
                <div className="permission-menu-title">本次任务权限</div>
                {permissionOptions.map(({ mode, label, detail, icon: Icon }) => (
                  <button key={mode} role="menuitem" onClick={() => selectPermission(mode)}>
                    <Icon size={15} />
                    <span><strong>{label}</strong><small>{detail}</small></span>
                    {permissionMode === mode ? <Check size={13} /> : null}
                  </button>
                ))}
              </div>
            ) : null}
          </div>
          <button
            className={`mode-button ${executionMode === 'ptc' ? '' : 'mode-button--muted'}`}
            type="button"
            disabled={running}
            title={executionMode === 'ptc' ? '模型生成受限程序编排工具' : '模型直接发出 JSON 工具调用'}
            onClick={() => onExecutionModeChange(executionMode === 'ptc' ? 'native' : 'ptc')}
          >
            <Sparkles size={15} />
            <span>{executionMode === 'ptc' ? 'PTC 程序调用' : '原生工具调用'}</span>
          </button>
        </div>
        <div className="composer-submit-group">
          <button className="model-button" type="button" title="设置模型提供商" aria-label={`模型设置：${modelName}`} aria-haspopup="dialog" onClick={onModelSettings}><span className="model-name">{modelName}</span><span>流式</span><ChevronDown size={12} /></button>
          {running ? (
            <button className="submit-button submit-button--stop" onClick={onStop} aria-label="停止任务"><Square size={11} fill="currentColor" /></button>
          ) : (
            <button className="submit-button" onClick={submit} disabled={!value.trim() || pluginsBlocked} aria-label="发送任务"><ArrowUp size={13} strokeWidth={1.7} /></button>
          )}
        </div>
      </div>

      {confirmFullAccess ? (
        <div className="full-access-confirm" role="dialog" aria-label="批准完全访问">
          <div><ShieldAlert size={17} /><strong>启用完全访问？</strong></div>
          <p>模型可以访问工作区外的本机文件并提出任意本地命令。命令和文件写入仍会在执行前逐次展示并请求批准。</p>
          <div>
            <button onClick={() => setConfirmFullAccess(false)}>取消</button>
            <button
              className="full-access-approve"
              onClick={() => {
                onPermissionChange('full-access', true)
                setConfirmFullAccess(false)
              }}
            >
              批准并启用
            </button>
          </div>
        </div>
      ) : null}
    </div>
  )
}
