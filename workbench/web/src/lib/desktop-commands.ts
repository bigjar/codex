import {useEffect,useRef} from 'react'
export type CommandId='quick-chat'|'new-chat'|'voice'|'appshot'|'search'|'terminal'
export type DesktopCommand={command:CommandId;nonce:string;appshotDestination?:'current'|'new'|'quick'}
export type ShortcutPreferences={bindings:Partial<Record<CommandId,string>>;appshotDestination:'current'|'new'|'quick'}
export type ShortcutConfiguration={commands:{id:CommandId;label:string;global:boolean;default:string}[];preferences:ShortcutPreferences;registered:string[];error?:string}
export function matchesShortcut(event:KeyboardEvent,binding:string){
 if(!binding||event.isComposing||event.repeat)return false
 const parts=binding.split('+'),key=parts.pop()!,mac=/Mac|iPhone|iPad/.test(navigator.platform)
 const modifiers={ctrl:false,meta:false,alt:false,shift:false}
 for(const part of parts){if(part==='CommandOrControl')modifiers[mac?'meta':'ctrl']=true;else if(part==='Command'||part==='Super')modifiers.meta=true;else if(part==='Control')modifiers.ctrl=true;else if(part==='Alt')modifiers.alt=true;else if(part==='Shift')modifiers.shift=true;else return false}
 const aliases:Record<string,string>={Space:' ',Up:'ArrowUp',Down:'ArrowDown',Left:'ArrowLeft',Right:'ArrowRight'}
 return event.ctrlKey===modifiers.ctrl&&event.metaKey===modifiers.meta&&event.altKey===modifiers.alt&&event.shiftKey===modifiers.shift&&event.key.toLowerCase()===(aliases[key]||key).toLowerCase()
}
export function useDesktopCommands(handler:(command:DesktopCommand)=>void){
 const latest=useRef(handler);latest.current=handler
 useEffect(()=>{let config:ShortcutConfiguration|undefined,alive=true;const seen=new Set<string>()
 const receive=(command:DesktopCommand)=>{if(seen.has(command.nonce))return;seen.add(command.nonce);if(seen.size>100)seen.delete(seen.values().next().value!);latest.current(command)}
 const removeCommand=window.workbenchDesktop?.onCommand?.(receive),removeChanged=window.workbenchDesktop?.onShortcutsChanged?.(value=>{config=value})
 void window.workbenchDesktop?.shortcuts?.().then(value=>{if(alive)config=value}).catch(()=>{})
 const key=(event:KeyboardEvent)=>{const command=config?.commands.find(command=>!command.global&&matchesShortcut(event,config!.preferences.bindings[command.id]||''));if(command){event.preventDefault();receive({command:command.id,nonce:crypto.randomUUID()})}}
 window.addEventListener('keydown',key);return()=>{alive=false;removeCommand?.();removeChanged?.();window.removeEventListener('keydown',key)}
 },[])
}
