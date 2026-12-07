import { ArrowUp, Check, ChevronDown, CornerDownLeft, Eye, Folder, ListPlus, Package, ShieldAlert, ShieldCheck, Square, X } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { LocalMemoryDialog, MemoryCommandIcon } from './LocalMemory'
import { LOCAL_MEMORY_CHANGED_EVENT, fetchMemoryView, type ChatMemoryPreferences } from '../lib/local-memory'
import type { GeneralPreferences } from '../lib/general-preferences'
import type { ModelInfo, PermissionMode } from '../types'
import type { Plugin } from '../lib/integrations'
import { pluginPrompt, type PluginReference } from './PluginMention'
import { PluginPicker } from './PluginPicker'
import '../plugin-picker.css'
import '../composer-memory.css'
import { useDurableDraft } from '../lib/drafts'
import type { DevScope } from '../lib/developer'
import {AttachmentEditor,type AttachmentEditorHandle} from './Attachments'
import {ComposerModelPicker} from './ComposerModelPicker'
import {ActionMenu} from './InteractionSurface'
import {attachmentRefs,type AttachmentRef} from '../lib/attachments'
import {ContinuousVoicePanel} from './ContinuousVoicePanel'
import {DictationControl} from './DictationControl'
import type {VoiceTurn,VoiceScope,VoiceRecovery} from '../lib/voice-session'
import {useComposerPrediction} from './ComposerPredictions'

type ComposerProps = {
  draftScope: DevScope
  onSteer?: (text:string,attachments?:AttachmentRef[])=>Promise<boolean>
  projectName: string
  plugins: Plugin[]
  pluginsLoading: boolean
  pluginsError: string
  onRefreshPlugins: () => void
  onManagePlugins: () => void
  reference?: {path?: string; text?: string; nonce: number;attachments?:AttachmentRef[];replace?:boolean}
  running: boolean
  disabled?: boolean
  onSubmit: (value: string, preferences?: ChatMemoryPreferences,attachments?:AttachmentRef[]) => void | Promise<boolean>
  onVoiceTurn:(request:VoiceTurn)=>Promise<{runId:string}>
  onCancelVoiceTurn:(scope:VoiceScope,id:string)=>Promise<void>
  onOpenVoiceScreen:()=>void
  onEnsureVoiceThread?:()=>Promise<string>
  onOpenThread?:(threadId:string)=>void
  projectless?:boolean
  supportsImages:boolean
  generalPreferences: GeneralPreferences
  onStop: () => void
  compact?: boolean
  onModelSettings: () => void
  predictionSourceRunId?: string
  permissionMode: PermissionMode
  fullAccessApproved: boolean
  onPermissionChange: (mode: PermissionMode, approved: boolean) => void
  modelInfo: ModelInfo
  selectedModel?: string | null
  onModelChange: (model:string|null) => void
  onConfigureSpeech:()=>void
  globalVoiceTarget?:HTMLElement|null
  onRevealVoiceControls?:()=>void
  onOpenUtility: (utility: 'project'|'task'|'media') => void
}

const permissionOptions: Array<{
  mode: PermissionMode
  label: string
  detail: string
  icon: typeof Eye
}> = [
  { mode: 'read-only', label: '只读', detail: '可读取工作区，不修改或运行脚本', icon: Eye },
  { mode: 'workspace-write', label: '请求批准', detail: '项目内自动执行，额外目录和网络按需批准', icon: ShieldCheck },
  { mode: 'full-access', label: '完全访问', detail: '可访问本机文件并运行任意命令，批准后保存为当前项目默认权限', icon: ShieldAlert },
]

function fitTextarea(textarea: HTMLTextAreaElement) {
  if (!textarea.clientWidth) return
  textarea.style.height = '0px'
  textarea.style.height = `${textarea.scrollHeight}px`
}

export function Composer({
  draftScope,onSteer,projectName,onVoiceTurn,onCancelVoiceTurn,onOpenVoiceScreen,onEnsureVoiceThread,onOpenThread,projectless,supportsImages,
  plugins,
  pluginsLoading,
  pluginsError,
  onRefreshPlugins,
  onManagePlugins,
  reference,
  running,
  disabled = false,
  onSubmit,
  generalPreferences,
  onStop,
  compact = false,
  predictionSourceRunId,
  onModelSettings,
  permissionMode,
  fullAccessApproved,
  onPermissionChange,
  modelInfo,selectedModel,onModelChange,onOpenUtility,globalVoiceTarget,onRevealVoiceControls,onConfigureSpeech,
}: ComposerProps) {
  const {value:draft,setValue:setDraft,loading:draftLoading,status:draftStatus,reload:reloadDraft,flush:flushDraft}=useDurableDraft<{text:string;plugins:PluginReference[];memory?:ChatMemoryPreferences;attachments?:AttachmentRef[];voiceRecovery?:VoiceRecovery}>(draftScope,'composer',()=>({text:'',plugins:[],attachments:[]}))
  const [voiceActive,setVoiceActive]=useState(false)
  const [dictationSend,setDictationSend]=useState<string|null>(null)
  const [dictationBusy,setDictationBusy]=useState(false),[dictationTarget,setDictationTarget]=useState<HTMLDivElement|null>(null),dictationAnchor=useRef<{text:string;start:number;end:number}|undefined>(undefined)
  const [attachmentBusy,setAttachmentBusy]=useState(false)
  const [submissionError,setSubmissionError]=useState('')
  const attachments=draft.attachments||[]
  const canSend=!!draft.text.trim()||attachments.length>0
  const value=draft.text,selectedPlugins=draft.plugins
  const setValue=(next:string|((value:string)=>string))=>setDraft(current=>({...current,text:typeof next==='function'?next(current.text):next}))
  const setSelectedPlugins=(next:PluginReference[]|((plugins:PluginReference[])=>PluginReference[]))=>setDraft(current=>({...current,plugins:typeof next==='function'?next(current.plugins):next}))
  const [sending,setSending]=useState(false)
  const [memoryOpen,setMemoryOpen]=useState(false),[memoryEnabled,setMemoryEnabled]=useState(false)
  const [overlayStyle,setOverlayStyle]=useState<CSSProperties>({})
  const [cursor,setCursor]=useState(0),[focused,setFocused]=useState(false),[dismissedSlash,setDismissedSlash]=useState(false)
  const [composing,setComposing]=useState(false)
  const prediction=useComposerPrediction({...draftScope,sourceRunId:predictionSourceRunId,running:running||sending})
  const ghostText=!value&&!draftLoading&&!disabled&&!composing&&!dictationBusy&&!voiceActive?prediction.text:''
  useEffect(()=>{let live=true;const refresh=()=>{void fetchMemoryView('/runtime/local-memory').then(result=>{if(live)setMemoryEnabled(result.settings?.enabled===true)}).catch(()=>{if(live)setMemoryEnabled(false)})};refresh();window.addEventListener(LOCAL_MEMORY_CHANGED_EVENT,refresh);window.addEventListener('focus',refresh);return()=>{live=false;window.removeEventListener(LOCAL_MEMORY_CHANGED_EVENT,refresh);window.removeEventListener('focus',refresh)}},[])
  const slashMatch=focused&&memoryEnabled&&!dismissedSlash?value.slice(0,cursor).match(/(^|\s)\/([^\s/]*)$/u):null
  const slashQuery=slashMatch?.[2].toLowerCase()
  const slashVisible=slashQuery!==undefined&&('memories'.startsWith(slashQuery)||'记忆'.includes(slashQuery))
  const openMemories=()=>{if(!slashMatch)return;const start=cursor-slashMatch[2].length-1;setValue(value.slice(0,start)+value.slice(cursor));setDismissedSlash(true);setMemoryOpen(true)}

  const unavailable = selectedPlugins.some(p => !plugins.some(plugin => plugin.id === p.id && plugin.enabled && plugin.ready))
  const pluginsBlocked = selectedPlugins.length > 0 && (pluginsLoading || !!pluginsError || unavailable)
  const addReference=(text:string,items:AttachmentRef[]=[],replace=false)=>{setDraft(current=>{const next=replace?items:[...(current.attachments||[]),...items.filter(item=>!current.attachments?.some(existing=>existing.id===item.id))];if(next.length>5){setSubmissionError('附件最多5个；请先移除其他附件再添加。');return current}setSubmissionError('');return {...current,text:replace?text:current.text+(current.text&&text?'\n':'')+text,attachments:next}});textareaRef.current?.focus()}
  useEffect(() => {if(reference)addReference(reference.text||(reference.path?`请参考项目文件：${reference.path}`:''),reference.attachments,reference.replace)}, [reference])
  const [confirmFullAccess, setConfirmFullAccess] = useState(false)
  const textareaRef = useRef<HTMLTextAreaElement>(null)
  const attachmentEditor=useRef<AttachmentEditorHandle>(null)
  const [voiceStatusTarget,setVoiceStatusTarget]=useState<HTMLDivElement|null>(null)
  const activePermission = permissionOptions.find((option) => option.mode === permissionMode) ?? permissionOptions[1]
  const PermissionIcon = activePermission.icon

  useLayoutEffect(() => {
    if (textareaRef.current) fitTextarea(textareaRef.current)
  }, [value,ghostText])
  useLayoutEffect(()=>{
    if(!slashVisible)return
    const position=()=>{const anchor=textareaRef.current?.closest('.composer');if(!anchor)return;const rect=anchor.getBoundingClientRect();const bottom=getComputedStyle(anchor).getPropertyValue('--composer-overlay-placement').trim()==='bottom';setOverlayStyle(bottom?{top:'calc(100% + 4px)',bottom:'auto',maxHeight:Math.max(0,Math.min(320,window.innerHeight-rect.bottom-4))}:{bottom:'calc(100% + 8px)',top:'auto',maxHeight:Math.max(0,Math.min(320,rect.top-8))})}
    position();window.addEventListener('resize',position);window.addEventListener('scroll',position,true);return()=>{window.removeEventListener('resize',position);window.removeEventListener('scroll',position,true)}
  },[slashVisible,value])

  useEffect(() => {
    const textarea = textareaRef.current
    if (!textarea) return
    let frame = 0
    const scheduleFit = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const top = textarea.scrollTop
        fitTextarea(textarea)
        textarea.scrollTop = top
      })
    }
    let previousWidth = textarea.clientWidth
    const observer = new ResizeObserver(() => {
      if (textarea.clientWidth === previousWidth) return
      previousWidth = textarea.clientWidth
      fitTextarea(textarea)
    })
    // Font preferences can change wrapping without changing this element's
    // width. Refit after the theme's root styles or font resources settle.
    const fontMetrics = () => {
      const style = getComputedStyle(textarea)
      return [style.fontFamily,style.fontSize,style.fontWeight,style.lineHeight,style.letterSpacing].join('|')
    }
    let previousFont = fontMetrics()
    const appearance = new MutationObserver(() => {
      const font = fontMetrics()
      if (font !== previousFont) {previousFont = font; scheduleFit()}
    })
    appearance.observe(document.documentElement, {attributes:true,attributeFilter:['style','class']})
    document.fonts.addEventListener('loadingdone', scheduleFit)
    observer.observe(textarea)
    return () => {
      observer.disconnect()
      appearance.disconnect()
      document.fonts.removeEventListener('loadingdone', scheduleFit)
      cancelAnimationFrame(frame)
    }
  }, [])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k' && !event.defaultPrevented && !document.querySelector('dialog[open]')) {
        event.preventDefault()
        window.dispatchEvent(new Event('nexus:search-chats'))
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const submit = async (steer=running&&generalPreferences.followUp==='steer') => {
    if(dictationBusy){setSubmissionError('请先完成或取消语音输入，现有草稿已保留。');return}
    if(voiceActive){setSubmissionError('请先停止持续语音，再发送输入框草稿；当前草稿已保留。');return}
    const prompt = value.trim()
    if ((!prompt&&!attachments.length) || sending || attachmentBusy || draftLoading || disabled || pluginsBlocked) return
    if (permissionMode === 'full-access' && !fullAccessApproved) {
      setConfirmFullAccess(true)
      return
    }
    setSending(true)
    setSubmissionError('')
    const submitted=draft
    try{await flushDraft();const accepted=await (steer?onSteer?.(pluginPrompt(prompt,selectedPlugins),attachmentRefs(attachments)):onSubmit(pluginPrompt(prompt,selectedPlugins),draftScope.threadId?undefined:draft.memory,attachmentRefs(attachments)));if(accepted!==false){setDraft(current=>current===submitted?{text:'',plugins:[],attachments:[]}:current);await flushDraft()}}catch(error){setSubmissionError(String(error))}finally{setSending(false)}
  }

  const selectPermission = (mode: PermissionMode) => {
    if (mode === 'full-access') {
      setConfirmFullAccess(true)
      return
    }
    setConfirmFullAccess(false)
    onPermissionChange(mode, false)
  }

  useEffect(()=>{if(dictationSend===null||dictationBusy)return;setDictationSend(null);if(value===dictationSend)void submit();else setSubmissionError('草稿已修改，转写已保留，请确认后发送。')},[dictationSend,dictationBusy,value])

  return (
    <div className={`composer ${compact ? 'composer--compact' : ''}`}>
      <div className="composer-context"><button type="button" aria-label="当前项目" onClick={()=>onOpenUtility('project')}><Folder size={13}/><span>{projectName}</span><ChevronDown size={11}/></button></div>
      <AttachmentEditor ref={attachmentEditor} compact scope={draftScope} items={attachments} onChange={items=>setDraft(current=>({...current,attachments:attachmentRefs(items)}))} disabled={draftLoading||sending||disabled} onBusyChange={setAttachmentBusy}/>
      {submissionError?<p role="alert">{submissionError}</p>:null}
      {slashVisible?<div className="composer-slash-menu" style={overlayStyle} aria-label="命令"><button type="button" aria-current="true" onMouseDown={event=>event.preventDefault()} onClick={openMemories}><MemoryCommandIcon size={16}/><span>记忆</span></button></div>:null}
      <textarea
        ref={textareaRef}
        disabled={draftLoading||sending}
        aria-label="描述你想完成的任务"
        aria-keyshortcuts={ghostText?'Tab':undefined}
        maxLength={60000}
        placeholder={ghostText||'描述你想完成的任务…'}
        value={value}
        onFocus={event=>{setFocused(true);setCursor(event.currentTarget.selectionStart)}}
        onBlur={()=>setFocused(false)}
        onSelect={event=>setCursor(event.currentTarget.selectionStart)}
        onCompositionStart={()=>setComposing(true)}
        onCompositionEnd={()=>setComposing(false)}
        onChange={(event) => {if(event.target.value)prediction.dismiss();setValue(event.target.value);setCursor(event.target.selectionStart);setDismissedSlash(false)}}
        onKeyDown={(event) => {
          if(composing||event.nativeEvent.isComposing||event.keyCode===229)return
          if(event.key==='Tab'&&!event.shiftKey&&!event.ctrlKey&&!event.altKey&&!event.metaKey&&ghostText&&!event.currentTarget.value){
            event.preventDefault()
            setDraft(current=>current.text?current:{...current,text:ghostText})
            prediction.dismiss()
            return
          }
          if(slashVisible){
            if(event.key==='Enter'&&!event.shiftKey){event.preventDefault();openMemories();return}
            if(event.key==='Escape'){event.preventDefault();setDismissedSlash(true);return}
            if(['ArrowUp','ArrowDown'].includes(event.key)||event.ctrlKey&&['n','p'].includes(event.key.toLowerCase())){event.preventDefault();return}
          }
          if(event.key!=='Enter'||event.altKey||event.repeat)return
          const mac=/Mac|iPhone|iPad/.test(navigator.platform)
          if(mac?event.ctrlKey:event.metaKey)return
          const modifier=mac?event.metaKey:event.ctrlKey
          const inverse=running&&(generalPreferences.sendShortcut==='enter'?modifier&&!event.shiftKey:modifier&&event.shiftKey)
          const sends=generalPreferences.sendShortcut==='enter'?!event.shiftKey:modifier&&!event.shiftKey||generalPreferences.sendShortcut==='cmdIfMultiline'&&!value.includes('\n')&&!event.shiftKey
          if(inverse||sends){event.preventDefault();void submit(inverse?generalPreferences.followUp!=='steer':running&&generalPreferences.followUp==='steer')}
        }}
      />
      {selectedPlugins.length ? <div className="composer-plugin-references" aria-label="已选择的插件">
        {selectedPlugins.map(plugin => <span key={plugin.id} className="plugin-mention"><Package size={14}/><span>{plugin.name}</span><button type="button" aria-label={`移除插件：${plugin.name}`} onClick={() => {setSelectedPlugins(current => current.filter(p => p.id !== plugin.id)); textareaRef.current?.focus({preventScroll: true})}}><X size={13}/></button></span>)}
        {pluginsBlocked ? <small role="status">{pluginsLoading ? '正在确认插件状态…' : pluginsError ? '插件状态读取失败，请点 + 重试或移除插件。' : '所选插件已停用、断开或卸载，请移除后发送。'}</small> : null}
      </div> : null}
      <div className="composer-dictation-status" ref={setDictationTarget}/>
      <div className={`composer-toolbar ${dictationBusy?'composer-toolbar--dictating':''}`}>
        <div className="composer-tools">
          <PluginPicker contentDisabled={disabled||sending||attachmentBusy||draftLoading} onAttachLocal={()=>attachmentEditor.current?.local()} onAttachProject={()=>attachmentEditor.current?.project()} onMedia={()=>onOpenUtility('media')} onCleanup={()=>attachmentEditor.current?.cleanup()} plugins={plugins} selected={selectedPlugins} loading={pluginsLoading} error={pluginsError} disabled={running}
            onSelect={plugin => {setSelectedPlugins(current => current.some(p => p.id === plugin.id) ? current : [...current, {id: plugin.id, name: plugin.name}]); textareaRef.current?.focus({preventScroll: true})}}
            onRefresh={onRefreshPlugins} onManage={onManagePlugins}/>
          <div className="permission-control"><ActionMenu label={`权限：${activePermission.label}`} className={`mode-button permission-trigger permission-trigger--${permissionMode}`} disabled={running||disabled} actions={permissionOptions.filter(option=>!projectless||option.mode!=='full-access').map(({mode,label,detail,icon:Icon})=>({id:mode,label,detail,icon:<Icon size={15}/>,checked:permissionMode===mode,onSelect:()=>selectPermission(mode)}))}><PermissionIcon size={15}/><span>{activePermission.label}</span>{permissionMode==='full-access'&&fullAccessApproved?<Check size={12}/>:<ChevronDown size={12}/>}</ActionMenu></div>

        </div>
        <div className="composer-submit-group">
          <ComposerModelPicker info={modelInfo} selected={selectedModel} disabled={running} onSelect={onModelChange} onSettings={onModelSettings}/>
          <DictationControl scope={draftScope} target={dictationTarget} suspended={!!globalVoiceTarget} disabled={disabled||sending||attachmentBusy||draftLoading||voiceActive} onBusyChange={setDictationBusy} onConfigure={onConfigureSpeech} onRecords={()=>onOpenUtility('media')} onBegin={()=>{const input=textareaRef.current;dictationAnchor.current={text:value,start:input?.selectionStart??value.length,end:input?.selectionEnd??value.length}}} onTranscript={async (text,send)=>{
            let caret=0,completeText='';setDraft(current=>{const anchor=dictationAnchor.current,exact=anchor&&current.text===anchor.text,start=exact?anchor.start:current.text.length,end=exact?anchor.end:current.text.length,prefix=current.text.slice(0,start),suffix=current.text.slice(end),separator=prefix&&!/\s$/.test(prefix)?' ':'';const next=prefix+separator+text+suffix;if(next.length>60000)throw Error('转写超过输入框长度，请从语音记录复制内容');caret=prefix.length+separator.length+text.length;completeText=next;return {...current,text:next}});await flushDraft();if(send)setDictationSend(completeText);requestAnimationFrame(()=>{textareaRef.current?.focus({preventScroll:true});textareaRef.current?.setSelectionRange(caret,caret)})
          }}/>
      <ContinuousVoicePanel onConfigure={onConfigureSpeech} microphoneBusy={dictationBusy} onRevealControls={onRevealVoiceControls} statusTarget={globalVoiceTarget||voiceStatusTarget} permission={permissionMode} onEnsureThread={onEnsureVoiceThread} onOpenThread={onOpenThread} projectId={draftScope.projectId} threadId={draftScope.threadId} disabled={disabled||sending||attachmentBusy||draftLoading||pluginsBlocked||permissionMode==='full-access'&&!fullAccessApproved} running={running} supportsImages={supportsImages} onTurn={request=>onVoiceTurn({...request,text:request.projectId===draftScope.projectId&&request.threadId===draftScope.threadId?pluginPrompt(request.text,selectedPlugins):request.text})} onCancelTurn={onCancelVoiceTurn} onRecovery={async value=>{setDraft(current=>({...current,voiceRecovery:value}));await flushDraft()}} recovery={draft.voiceRecovery} onReference={text=>addReference(text)} onOpenScreen={onOpenVoiceScreen} onActiveChange={setVoiceActive}/>
          {running&&onSteer?<button className="composer-followup" aria-label="立即补充" title="立即补充" disabled={disabled||sending||!canSend||attachmentBusy||voiceActive} onClick={()=>void submit(true)}><CornerDownLeft size={15}/><span>立即补充</span></button>:null}
          {running?<button className="composer-followup" disabled={disabled||sending||draftLoading||!canSend||attachmentBusy||voiceActive} onClick={()=>void submit(false)} aria-label="加入消息队列" title="加入消息队列"><ListPlus size={15}/><span>排队</span></button>:null}
          {running ? (
            <button className="submit-button submit-button--stop" onClick={onStop} aria-label="停止任务"><Square size={11} fill="currentColor" /></button>
          ) : (
            <button className="submit-button" onClick={()=>void submit()} disabled={disabled || sending || draftLoading || !canSend||attachmentBusy || pluginsBlocked||voiceActive} aria-label="发送任务"><ArrowUp size={13} strokeWidth={1.7} /></button>
          )}
        </div>
      </div>


      <div className="composer-voice-status" ref={setVoiceStatusTarget}/>
      {memoryOpen?<LocalMemoryDialog threadId={draftScope.threadId} preferences={draft.memory||{}} onPreferences={next=>setDraft(current=>({...current,memory:next}))} onClose={()=>{setMemoryOpen(false);textareaRef.current?.focus({preventScroll:true})}}/>:null}
      <small className={`draft-status${draftStatus==='草稿已保存'||draftStatus==='正在保存草稿…'?' draft-status--quiet':''}`} role="status">{draftStatus}{draftStatus.includes('冲突')?<button onClick={()=>void reloadDraft()}>重新读取已保存草稿</button>:null}</small>
      {confirmFullAccess ? (
        <div className="full-access-confirm" role="dialog" aria-label="批准完全访问">
          <div><ShieldAlert size={17} /><strong>启用完全访问？</strong></div>
          <p>允许模型访问工作区外的本机文件、运行本地命令并访问网络。启用后，普通本地命令和文件修改不再逐次请求批准。此选择会保存为当前项目的默认权限，新聊天及重启后继续生效。</p>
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
