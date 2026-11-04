/// <reference types="vite/client" />
interface Window {
  nexusFlushDrafts?:()=>Promise<void>
  workbenchDesktop?: {
    getInfo:()=>Promise<{version:string;platform:string;dataDir:string;state:string;message:string;initialThread?:string;windowMode?:'main'|'quick'|'chat';build:{verification:'development'|'verified'|'mismatch'|'unavailable';buildId?:string;builtAt?:string;source?:{revision:string;dirty:boolean;sha256:string;fileCount:number};reference?:{version:string;build?:string;asarSha256:string}|null;reason?:string}}>
    pickDirectory:(intent?:'data')=>Promise<string|null>
    editors?:(request?:{action:string;[key:string]:unknown})=>Promise<any>
    retryBackend:()=>Promise<void>
    onStatus:(callback:(state:{state:string;message:string})=>void)=>()=>void
    onBeforeQuit:(callback:()=>Promise<boolean>)=>()=>void
    onOpenProject:(callback:()=>void)=>()=>void
    onOpenThread?:(callback:(threadId:string)=>void)=>()=>void
    notifications?:(value?:{mode:'never'|'background'|'always';approvals:boolean;questions:boolean})=>Promise<{mode:'never'|'background'|'always';approvals:boolean;questions:boolean}>
    updates?:(request?:{action:string;feed?:string})=>Promise<{phase:string;available:boolean;feed?:string;name?:string;message?:string}>
    openRemoteWindow?:(connection:import('./lib/remote-host').RemoteConnection&{url:string;name:string})=>Promise<void>
    shortcuts?:(value?:import('./lib/desktop-commands').ShortcutPreferences)=>Promise<import('./lib/desktop-commands').ShortcutConfiguration>
    onShortcutsChanged?:(callback:(value:import('./lib/desktop-commands').ShortcutConfiguration)=>void)=>()=>void
    onCommand?:(callback:(value:import('./lib/desktop-commands').DesktopCommand)=>void)=>()=>void
    openChatWindow?:(request:{mode?:'quick'|'chat';threadId?:string;alwaysOnTop?:boolean})=>Promise<void>
    showThreadMenu?:(request:{items:import('./components/ThreadMenuSurface').NativeThreadMenuItem[];x?:number;y?:number})=>Promise<string|null>
    cancelThreadMenu?:()=>Promise<void>
    openThreadWorkspace?:(request:{project_id:string;thread_id:string;expected_root:string;expected_project_fingerprint:string;target:'finder'|'terminal';operation_id:string})=>Promise<{status:string}>
    threadWorkspaceOperation?:(request:{action:'inspect'|'resolve';operation_id:string;reviewed?:boolean})=>Promise<{status:string}>
    windowState?:(request?:{alwaysOnTop:boolean})=>Promise<{alwaysOnTop:boolean;mode:'main'|'quick'|'chat'}>
    showWindow?:()=>Promise<void>
    registerMcpDeviceView?:(value:{id:string;projectId:string;threadId:string;viewId:string;policyDigest:string;generation:string})=>Promise<{id:string;view_id:string;project_id:string;thread_id:string;policy_digest:string;generation:string;origin:string;url:string;permissions:string[];expires_at:string}>
    unregisterMcpDeviceView?:(value:{id:string;generation:string})=>Promise<void>
    voiceLease?:(value:{action:'register'|'unregister'|'stop';instance_id:string;generation?:string;lease_token?:string})=>Promise<{requested?:boolean;thread_id?:string}|void>
    onVoiceStop?:(callback:(value:{instance_id:string;generation:string})=>void)=>()=>void
    companion?:(value?:{mode:'off'|'mini'|'cat'})=>Promise<{mode:'off'|'mini'|'cat';position?:{x:number;y:number};running:number;waiting:number;failed:number}>
    onCompanionChanged?:(callback:(value:{mode:'off'|'mini'|'cat';position?:{x:number;y:number};running:number;waiting:number;failed:number})=>void)=>()=>void
  }
}
