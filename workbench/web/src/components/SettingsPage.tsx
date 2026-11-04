import {Activity, ArrowLeft, Check, ChevronDown, Cpu, FileCode, History, Keyboard, Mic, Monitor, Palette, RefreshCw, Search, Server, Settings, SlidersHorizontal, Sparkles, X} from 'lucide-react'
import {useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent} from 'react'
import {announceMemoryChanged, fetchMemoryView, memoryApi, type LocalMemorySettings, type LocalMemoryView} from '../lib/local-memory'
import {useGeneralPreferences, type GeneralPreferences} from '../lib/general-preferences'
import {MemoryModal, MemorySwitch, SettingsRow} from './LocalMemory'
import '../settings.css'
import {DesktopSettings} from './DesktopSettings'
import {ExternalEditorSettings} from './ExternalEditor'
import {MediaSettings} from './MediaSettings'
import {UpdateSettings} from './UpdateSettings'
import {RemoteHosts} from './RemoteHosts'
import {KeyboardShortcutsSettings} from './KeyboardShortcutsSettings'
import {ComposerPredictionSettings} from './ComposerPredictions'
import {AppearanceSettings,LocalActivity} from './AppearanceSettings'
import {ComputerHistory} from './ComputerHistory'
import type {DevScope} from '../lib/developer'
import type {ModelInfo} from '../types'

export type SettingsSection = 'general-settings' | 'personalization' | 'appearance' | 'models' | 'computer-history' | 'editors' | 'keyboard' | 'media' | 'remote-hosts' | 'desktop' | 'updates' | 'activity' | 'prediction'
export const settingsSections: {id: SettingsSection; label: string; terms: string[]; Icon: typeof Settings}[] = [
  {id:'general-settings',label:'常规',terms:['默认终端位置','发送快捷键','跟进处理方式','自动预览'],Icon:Settings},
  {id:'appearance',label:'外观',terms:['主题','字体','明亮','深色'],Icon:Palette},
  {id:'models',label:'模型',terms:['提供商','API','模型目录','推理强度'],Icon:Cpu},
  {id:'personalization',label:'个性化',terms:['记忆','memories','删除记忆'],Icon:SlidersHorizontal},
  {id:'computer-history',label:'计算机历史',terms:['Computer History','AX','48小时','应用','网站'],Icon:History},
  {id:'editors',label:'外部编辑器',terms:['文件处理器','打开文件','SSH编辑器'],Icon:FileCode},
  {id:'keyboard',label:'键盘快捷键',terms:['全局按键','截图快捷键'],Icon:Keyboard},
  {id:'media',label:'语音与图片',terms:['麦克风','转写','STT','TTS','Realtime','图像生成'],Icon:Mic},
  {id:'remote-hosts',label:'远程主机',terms:['SSH','连接','主机身份'],Icon:Server},
  {id:'desktop',label:'桌面与窗口',terms:['桌面伴侣','权限','通知','定位','相机'],Icon:Monitor},
  {id:'prediction',label:'输入预测',terms:['Tab','草稿预测'],Icon:Sparkles},
  {id:'activity',label:'本地用量',terms:['活动','token','模型调用'],Icon:Activity},
  {id:'updates',label:'更新',terms:['版本','安装包','签名','回退'],Icon:RefreshCw},
]
export function settingsRoute(): SettingsSection | null {
  if(!window.location.pathname.startsWith('/settings'))return null
  if(window.location.pathname.endsWith('/personalization'))return 'personalization'
  const requested=new URLSearchParams(window.location.search).get('section')
  return settingsSections.find(section=>section.id===requested)?.id || 'general-settings'
}
export function settingsLocation(section:SettingsSection){return section==='personalization'?'/settings/personalization':section==='general-settings'?'/settings/general-settings':'/settings/general-settings?section='+encodeURIComponent(section)}

function moveMenuFocus(event: ReactKeyboardEvent<HTMLElement>) {
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return
  const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')]
  if (!items.length) return
  event.preventDefault()
  const index = items.indexOf(document.activeElement as HTMLButtonElement)
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : (index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length
  items[next].focus()
}
function sidebarWidth() {
  let requested = 340
  try {requested = Number(window.localStorage.getItem('sidebar-width') || 340)} catch { /* Match the shell's default width without requiring browser storage. */ }
  return Math.max(290, Math.min(Number.isFinite(requested) ? requested : 340, 520, window.innerWidth - 240))
}
export function SettingsSidebar({section, onSection, onBack}: {section: SettingsSection; onSection: (section: SettingsSection) => void; onBack?:()=>void}) {
  const [query, setQuery] = useState(''), [width, setWidth] = useState(sidebarWidth), input = useRef<HTMLInputElement>(null)
  const drag = useRef<{pointer: number; start: number; width: number} | null>(null)
  useEffect(() => {
    const refresh = () => setWidth(sidebarWidth())
    const key = (event: KeyboardEvent) => {if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'f') {event.preventDefault(); input.current?.focus(); input.current?.select()}}
    window.addEventListener('resize', refresh); window.addEventListener('storage', refresh); window.addEventListener('nexus:sidebar-width-changed', refresh); window.addEventListener('keydown', key)
    return () => {window.removeEventListener('resize', refresh); window.removeEventListener('storage', refresh); window.removeEventListener('nexus:sidebar-width-changed', refresh); window.removeEventListener('keydown', key)}
  }, [])
  const found = settingsSections.filter(item => !query.trim() || [item.label,item.id,...item.terms].some(term=>term.toLowerCase().includes(query.trim().toLowerCase())))
  const saveWidth = (value: number) => {
    const next = Math.max(290, Math.min(value, 520, window.innerWidth - 240))
    try {window.localStorage.setItem('sidebar-width', String(next)); setWidth(next); window.dispatchEvent(new Event('nexus:sidebar-width-changed'))} catch { /* Keep the measured current width when persistence is unavailable. */ }
  }
  return <aside className="settings-sidebar" id="settings-sidebar" style={{width: width - 52, flexBasis: width - 52}}>
    <div className="settings-sidebar-header">{onBack?<button type="button" className="settings-back" onClick={onBack}><ArrowLeft size={14}/>返回聊天</button>:null}<h1>设置</h1></div>
    <div className="settings-search"><Search size={14}/><input ref={input} autoFocus type="search" aria-label="搜索设置" placeholder="搜索" value={query} onChange={event => setQuery(event.target.value)} onKeyDown={event => {
      if (event.key === 'Escape') {event.preventDefault(); setQuery('')}
      if (event.key === 'Enter' && found.length === 1 && !event.nativeEvent.isComposing) {event.preventDefault(); onSection(found[0].id)}
    }}/>{query ? <button type="button" aria-label="清除设置搜索" onClick={() => {setQuery(''); input.current?.focus()}}><X size={12}/></button> : null}</div>
    <nav aria-label="设置" onKeyDown={event => {
      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
      const active = event.target instanceof Element ? event.target.closest<HTMLButtonElement>('[data-settings-panel-slug]') : null
      if (!active) return
      const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('[data-settings-panel-slug]')]
      const next = buttons[buttons.indexOf(active) + (event.key === 'ArrowDown' ? 1 : -1)]
      if (next) {event.preventDefault(); next.focus(); next.click()}
    }}>
      {!query.trim() ? <h2>个人</h2> : null}
      {found.map(({id, label, Icon}) => <button type="button" key={id} className={section === id ? 'selected' : ''} data-settings-panel-slug={id} aria-current={section === id ? 'page' : undefined} onClick={() => onSection(id)}><Icon size={14}/><span>{label}</span></button>)}
      {!found.length ? <p className="settings-no-results">未找到结果</p> : null}
    </nav>
    <div className="settings-sidebar-resizer" role="separator" aria-label="调整侧边栏宽度" aria-orientation="vertical" aria-valuemin={290} aria-valuemax={Math.max(290, Math.min(520, window.innerWidth - 240))} aria-valuenow={width} tabIndex={0} onDoubleClick={() => saveWidth(340)} onKeyDown={event => {
      const next = event.key === 'Home' ? 290 : event.key === 'End' ? Math.min(520, window.innerWidth - 240) : event.key === 'ArrowLeft' ? width - 10 : event.key === 'ArrowRight' ? width + 10 : null
      if (next !== null) {event.preventDefault(); saveWidth(next)}
    }} onPointerDown={event => {if (event.button !== 0) return; event.preventDefault(); event.currentTarget.setPointerCapture(event.pointerId); drag.current = {pointer: event.pointerId, start: event.clientX, width}}} onPointerMove={event => {const current = drag.current; if (current?.pointer === event.pointerId) saveWidth(current.width + event.clientX - current.start)}} onPointerUp={() => {drag.current = null}} onPointerCancel={() => {drag.current = null}} onLostPointerCapture={() => {drag.current = null}} />
  </aside>
}

function LocalHostDropdown() {
  const [open, setOpen] = useState(false), container = useRef<HTMLDivElement>(null), trigger = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (!open) return
    const outside = (event: PointerEvent) => {if (!container.current?.contains(event.target as Node)) setOpen(false)}
    const key = (event: KeyboardEvent) => {if (event.key === 'Escape') {event.stopPropagation(); setOpen(false); trigger.current?.focus()}}
    document.addEventListener('pointerdown', outside); document.addEventListener('keydown', key)
    container.current?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus()
    return () => {document.removeEventListener('pointerdown', outside); document.removeEventListener('keydown', key)}
  }, [open])
  return <div className="settings-host" ref={container}><button type="button" ref={trigger} className="settings-host-trigger" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(value => !value)}><Monitor size={14}/><span>本地主机</span><ChevronDown size={12}/></button>{open ? <div className="settings-host-menu" role="menu" aria-label="主持人" onKeyDown={event => {moveMenuFocus(event); if (event.key === 'Tab') setOpen(false)}}><div>主持人</div><button type="button" role="menuitem" onClick={() => {setOpen(false); trigger.current?.focus()}}><Monitor size={14}/><span>本地主机</span><Check size={14}/></button></div> : null}</div>
}
function MemorySettings({visible}: {visible:boolean}) {
  const [view, setView] = useState<LocalMemoryView | null>(null), [error, setError] = useState(''), [notice, setNotice] = useState(''), [pending, setPending] = useState(false), [loading, setLoading] = useState(true), [resetOpen, setResetOpen] = useState(false), [resetError, setResetError] = useState(''), [resetPending, setResetPending] = useState(false), [revision, setRevision] = useState(0)
  const scope = useRef(0), saving = useRef(false), deleting = useRef(false)
  useEffect(()=>{scope.current++;return()=>{scope.current++}},[])
  useEffect(() => {
    if(!visible || pending || resetPending)return
    const token = scope.current, controller = new AbortController()
    setLoading(true)
    void fetchMemoryView('/runtime/local-memory', {signal: controller.signal}).then(value => {if (scope.current === token && !controller.signal.aborted) {setView(value); setError('')}}).catch(error => {if (scope.current === token && !controller.signal.aborted) setError(error instanceof Error ? error.message : '无法加载 NEXUS 记忆设置')}).finally(() => {if (scope.current === token) setLoading(false)})
    return () => {controller.abort()}
  }, [revision,visible])
  const save = async (patch: Partial<LocalMemorySettings>, failureLabel = '无法保存 NEXUS 记忆设置') => {
    if (!view || saving.current || deleting.current) return
    const token = scope.current
    saving.current = true; setPending(true); setError(''); setNotice('')
    try {
      const next = await fetchMemoryView('/runtime/local-memory', {method: 'PUT', body: JSON.stringify({...view.settings, ...patch})})
      announceMemoryChanged()
      if (scope.current === token) setView(next)
    } catch (error) {if (scope.current === token) setError(`${failureLabel}${error instanceof Error ? `：${error.message}` : ''}`)}
    finally {if (scope.current === token) {saving.current = false; setPending(false)}}
  }
  const reset = async () => {
    if (deleting.current) return
    const token = scope.current
    deleting.current = true; setResetPending(true); setResetError(''); setNotice('')
    try {
      const result = await memoryApi<{deleted: boolean}>('/runtime/local-memory/reset', {method: 'POST', body: JSON.stringify({confirmed: true})})
      if (result.deleted !== true) throw new Error('无法删除 NEXUS 记忆')
      announceMemoryChanged()
      if (scope.current === token) {setResetOpen(false); setNotice('NEXUS 记忆已删除')}
    } catch (error) {console.error('Unable to delete NEXUS memories', error); if (scope.current === token) setResetError('无法删除 NEXUS 记忆')}
    finally {if (scope.current === token) {deleting.current = false; setResetPending(false)}}
  }
  return <section className="settings-section"><header className="settings-section-header"><div><h2>NEXUS 记忆</h2><p>配置 NEXUS 在本地主机上管理记忆的方式。<a href="https://developers.openai.com/codex/memories" target="_blank" rel="noreferrer">了解更多</a></p></div><LocalHostDropdown/></header>
    {!view && !error ? <div className="memory-loading" role="status" aria-label="正在加载 NEXUS 记忆设置"><span/><span/></div> : null}
    {!view && error ? <div className="settings-load-error" role="alert"><span title={error}>无法加载 NEXUS 记忆设置</span><button type="button" className="settings-button" disabled={loading} onClick={() => setRevision(value => value + 1)}>重试</button></div> : null}
    {view ? <div className="settings-row-group">
      <SettingsRow label="启用 NEXUS 记忆功能" description="根据本地主机上的聊天创建记忆，并使用这些记忆为今后在本地主机上的聊天提供个性化体验"><MemorySwitch label="启用 NEXUS 记忆" checked={view.effective.enabled && view.settings.use_memories && view.settings.generate_memories} disabled={pending || resetPending} onChange={enabled => void save({enabled, use_memories: enabled, generate_memories: enabled})}/></SettingsRow>
      <SettingsRow label="允许从使用工具的聊天中生成记忆" description="从使用过 MCP 工具或网页搜索的聊天生成记忆"><MemorySwitch label="允许从使用工具的聊天中生成记忆" checked={!view.settings.disable_on_external_context} disabled={!view.effective.enabled || pending || resetPending} onChange={enabled => void save({disable_on_external_context: !enabled}, '无法保存从使用工具的聊天中创建记忆的偏好设置')}/></SettingsRow>
      <SettingsRow label="删除 NEXUS 记忆" description="删除本地主机上的全部 NEXUS 记忆"><button type="button" className="settings-button settings-button--danger settings-button--toolbar" disabled={resetPending} onClick={() => {setResetError(''); setResetOpen(true)}}>删除</button></SettingsRow>
    </div> : null}
    {view && error ? <p className="settings-error" role="alert">{error}</p> : null}{notice ? <p className="settings-feedback" role="status">{notice}</p> : null}
    {resetOpen ? <MemoryModal compact busy={resetPending} title="要删除全部 NEXUS 记忆吗？" subtitle="此操作将删除本地主机的所有 NEXUS 记忆" onClose={() => setResetOpen(false)} footer={<><button type="button" className="settings-button settings-button--ghost" disabled={resetPending} onClick={() => setResetOpen(false)}>取消</button><button type="button" className="settings-button settings-button--danger" disabled={resetPending} onClick={() => void reset()}>{resetPending ? <span className="settings-spinner" aria-label="正在删除"/> : null}删除</button></>}>{resetError ? <p className="settings-error" role="alert">{resetError}</p> : null}</MemoryModal> : null}
  </section>
}

function Segmented<T extends string>({value, options, label, onChange}: {value: T; options: {value: T; label: string}[]; label: string; onChange: (value: T) => void}) {
  return <div className="settings-segmented" role="group" aria-label={label}>{options.map(option => <button type="button" key={option.value} aria-pressed={value === option.value} className={value === option.value ? 'selected' : ''} onClick={() => onChange(option.value)}>{option.label}</button>)}</div>
}
function GeneralSettings() {
  const {preferences, save, error: storageError} = useGeneralPreferences(), [error, setError] = useState(''), [shortcutOpen, setShortcutOpen] = useState(false), shortcut = useRef<HTMLDivElement>(null)
  const modifier = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘' : 'Ctrl'
  const labels: Record<GeneralPreferences['sendShortcut'], string> = {enter: '按 Enter 键', cmdIfMultiline: `${modifier} + Enter 用于多行提示`, cmdAlways: `总是使用 ${modifier} + Enter`}
  const update = (patch: Partial<GeneralPreferences>, failureLabel = '无法保存偏好设置') => {try {save(patch); setError('')} catch (error) {setError(`${failureLabel}${error instanceof Error ? `：${error.message}` : ''}`)}}
  useEffect(() => {
    if (!shortcutOpen) return
    const outside = (event: PointerEvent) => {if (!shortcut.current?.contains(event.target as Node)) setShortcutOpen(false)}
    const key = (event: KeyboardEvent) => {if (event.key === 'Escape') {event.stopPropagation(); setShortcutOpen(false); shortcut.current?.querySelector<HTMLButtonElement>('[aria-haspopup]')?.focus()}}
    document.addEventListener('pointerdown', outside); document.addEventListener('keydown', key)
    shortcut.current?.querySelector<HTMLButtonElement>('[role="menuitem"][data-selected="true"]')?.focus()
    return () => {document.removeEventListener('pointerdown', outside); document.removeEventListener('keydown', key)}
  }, [shortcutOpen])
  return <>
    <section className="settings-section"><header className="settings-section-header"><h2>常规</h2></header><div className="settings-row-group"><SettingsRow label="默认终端位置" description="选择终端快捷键和环境操作在何处打开终端标签页"><Segmented label="默认终端位置" value={preferences.terminalPosition} options={[{value: 'bottom', label: '底部'}, {value: 'right', label: '右侧'}]} onChange={terminalPosition => update({terminalPosition}, '无法保存终端位置偏好设置')}/></SettingsRow></div></section>
    <section className="settings-section"><header className="settings-section-header"><h2>编辑器</h2></header><div className="settings-row-group">
      <SettingsRow label="自动预览生成文件" description="生成或编辑支持的产物后打开内容面板；未保存产物草稿会阻止切换"><input type="checkbox" aria-label="自动预览生成文件" checked={preferences.autoPreview} onChange={e=>update({autoPreview:e.target.checked})}/></SettingsRow>
      <SettingsRow label="发送快捷键" description="选择按 Enter 时是发送提示还是插入新行"><div className="settings-shortcut" ref={shortcut}><button type="button" className="settings-select-trigger" aria-label="发送快捷键" aria-haspopup="menu" aria-expanded={shortcutOpen} onClick={() => setShortcutOpen(value => !value)}>{labels[preferences.sendShortcut]}<ChevronDown size={12}/></button>{shortcutOpen ? <div className="settings-shortcut-menu" role="menu" aria-label="发送快捷键" onKeyDown={event => {moveMenuFocus(event); if (event.key === 'Tab') setShortcutOpen(false)}}>{(['enter', 'cmdIfMultiline', 'cmdAlways'] as const).map(sendShortcut => <button type="button" key={sendShortcut} role="menuitem" data-selected={preferences.sendShortcut === sendShortcut} onClick={() => {update({sendShortcut}); setShortcutOpen(false); shortcut.current?.querySelector<HTMLButtonElement>('[aria-haspopup]')?.focus()}}><span>{labels[sendShortcut]}</span>{preferences.sendShortcut === sendShortcut ? <Check size={14}/> : null}</button>)}</div> : null}</div></SettingsRow>
      <SettingsRow label="跟进处理方式" description={`在 NEXUS 运行时将后续消息加入队列，或引导当前运行。按 ${modifier} + ${preferences.sendShortcut === 'enter' ? '' : 'Shift + '}Enter 可对单条消息执行相反操作`}><Segmented label="跟进处理方式" value={preferences.followUp} options={[{value: 'queue', label: '排队'}, {value: 'steer', label: '引导'}]} onChange={followUp => update({followUp})}/></SettingsRow>
    </div></section>
    {error || storageError ? <p className="settings-error" role="alert">{error || storageError}</p> : null}
  </>
}
export function SettingsPage({section,scope,onHistoryReferenced,onModelSettings,modelInfo,visible=true}: {section: SettingsSection;scope?:DevScope;onHistoryReferenced?:(scope:DevScope)=>void;onModelSettings?:()=>void;modelInfo?:ModelInfo;visible?:boolean}) {
  const [visited,setVisited]=useState<SettingsSection[]>([section])
  useEffect(()=>{setVisited(previous=>previous.includes(section)?previous:[...previous,section])},[section])
  const content=(id:SettingsSection)=>{switch(id){
    case 'general-settings':return <GeneralSettings/>
    case 'personalization':return <MemorySettings visible={visible&&section===id}/>
    case 'computer-history':return <ComputerHistory currentScope={scope} onReferenced={onHistoryReferenced}/>
    case 'appearance':return <AppearanceSettings/>
    case 'models':return <section className="settings-section" aria-label="模型"><header className="settings-section-header"><h2>模型提供商</h2></header><p>{modelInfo?.configured?`${modelInfo.provider} · ${modelInfo.model}`:'配置你使用的模型服务。'}</p><p>聊天输入框直接选择已配置模型；接口、密钥和模型目录在这里管理。</p><button type="button" className="settings-button" onClick={onModelSettings}>配置模型提供商</button></section>
    case 'editors':return <ExternalEditorSettings/>
    case 'keyboard':return <KeyboardShortcutsSettings/>
    case 'media':return <MediaSettings/>
    case 'remote-hosts':return <RemoteHosts/>
    case 'desktop':return <DesktopSettings/>
    case 'prediction':return <ComposerPredictionSettings/>
    case 'activity':return <LocalActivity visible={visible&&section===id}/>
    case 'updates':return <UpdateSettings/>
  }}
  return <main className="nexus-settings-page"><div className="settings-page-content"><h1>{settingsSections.find(item=>item.id===section)?.label}</h1><div className="settings-sections">{visited.map(id=><div hidden={section!==id} key={id}>{content(id)}</div>)}</div></div></main>
}
