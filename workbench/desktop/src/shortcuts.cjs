const COMMANDS=Object.freeze([
  {id:'quick-chat',label:'打开快捷聊天',global:true,default:'CommandOrControl+Alt+N'},
  {id:'voice',label:'开始或显示语音',global:true,default:'CommandOrControl+Alt+Space'},
  {id:'appshot',label:'引用前台应用',global:true,default:'CommandOrControl+Shift+2'},
  {id:'new-chat',label:'新建聊天',global:false,default:'CommandOrControl+N'},
  {id:'search',label:'搜索聊天',global:false,default:'CommandOrControl+K'},
  {id:'terminal',label:'打开终端',global:false,default:'CommandOrControl+J'},
])
function accelerator(raw){
  if(raw==null||raw==='')return ''
  if(typeof raw!=='string'||raw.length>100)throw Error('快捷键无效')
  const parts=raw.split('+'),aliases={cmd:'Command',command:'Command',ctrl:'Control',control:'Control',cmdorctrl:'CommandOrControl',commandorcontrol:'CommandOrControl',alt:'Alt',option:'Alt',shift:'Shift',super:'Super',meta:'Super'}
  const key=parts.pop(),modifiers=parts.map(p=>aliases[p.toLowerCase()])
  if(!key||modifiers.some(p=>!p)||new Set(modifiers).size!==modifiers.length||!modifiers.some(p=>p!=='Shift')||!/^(?:[a-z0-9]|F(?:[1-9]|1[0-9]|2[0-4])|Space|Enter|Tab|Escape|Backspace|Delete|Home|End|PageUp|PageDown|Up|Down|Left|Right|`|\[|\])$/i.test(key))throw Error('请使用修饰键和一个有效按键')
  const named={space:'Space',enter:'Enter',tab:'Tab',escape:'Escape',backspace:'Backspace',delete:'Delete',home:'Home',end:'End',pageup:'PageUp',pagedown:'PageDown',up:'Up',down:'Down',left:'Left',right:'Right'}
  const sorted=['CommandOrControl','Command','Control','Alt','Shift','Super'].filter(p=>modifiers.includes(p))
  if(sorted.includes('CommandOrControl')&&(sorted.includes('Command')||sorted.includes('Control')))throw Error('快捷键修饰键重复')
  return [...sorted,named[key.toLowerCase()]||key.toUpperCase()].join('+')
}
// Compare the physical modifiers used by the renderer without rewriting the
// portable bindings saved by the user. Command and Super both mean Meta there.
function shortcutIdentity(binding,platform){
  const parts=binding.split('+'),key=parts.pop().toLowerCase()
  const modifiers=new Set(parts.map(part=>part==='CommandOrControl'?(platform==='darwin'?'Meta':'Control'):part==='Command'||part==='Super'?'Meta':part))
  return [...['Control','Alt','Shift','Meta'].filter(part=>modifiers.has(part)),key].join('+')
}
function shortcutPreferences(value={},platform=process.platform){
  const bindings={}
  if(value.bindings&&Object.keys(value.bindings).some(id=>!COMMANDS.some(c=>c.id===id)))throw Error('未知快捷命令')
  for(const command of COMMANDS)bindings[command.id]=accelerator(value.bindings?.[command.id]??command.default)
  const used=new Set()
  for(const binding of Object.values(bindings)){if(!binding)continue;const actual=shortcutIdentity(binding,platform);if(used.has(actual))throw Error('两个命令不能使用相同快捷键');used.add(actual)}
  if(value.appshotDestination!==undefined&&!['current','new','quick'].includes(value.appshotDestination))throw Error('截图目的地无效')
  return {bindings,appshotDestination:value.appshotDestination||'current'}
}
class DesktopShortcuts{
  constructor(api,dispatch){this.api=api;this.dispatch=dispatch;this.preferences=shortcutPreferences();this.registered=[];this.error=''}
  info(){return {commands:COMMANDS,preferences:this.preferences,registered:[...this.registered],error:this.error}}
  apply(value){
    const next=shortcutPreferences(value),prior=this.preferences
    this.clear()
    try{for(const command of COMMANDS.filter(c=>c.global)){const binding=next.bindings[command.id];if(binding){if(!this.api.register(binding,()=>this.dispatch(command.id)))throw Error(`无法注册 ${command.label}：${binding}，可能被其他应用占用`);this.registered.push(binding)}}this.preferences=next;this.error='';return this.info()}
    catch(error){this.clear();for(const command of COMMANDS.filter(c=>c.global)){const binding=prior.bindings[command.id];if(binding&&this.api.register(binding,()=>this.dispatch(command.id)))this.registered.push(binding)}this.error=error.message;throw error}
  }
  clear(){for(const binding of this.registered)this.api.unregister(binding);this.registered=[]}
}
module.exports={COMMANDS,accelerator,shortcutPreferences,DesktopShortcuts}
