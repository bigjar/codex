import type {VoiceScope} from './voice-session'
// Read both durable draft lanes. A missing/unreadable newer artifact endpoint
// fails closed rather than treating an older host as an empty clean target.
export async function assertVoiceDraftsClean(scope:Pick<VoiceScope,'projectId'|'threadId'>&{root?:string},read:(path:string,signal?:AbortSignal)=>Promise<any>,signal?:AbortSignal){
 const prefix=`/api/runtime/projects/${encodeURIComponent(scope.projectId)}/dev/drafts/`,query='?thread_id='+encodeURIComponent(scope.threadId)
 const [editor,artifact]=await Promise.all([read(prefix+'editor'+query,signal),read(prefix+'artifact'+query,signal)])
 if(signal?.aborted)throw new DOMException('语音会话已停止','AbortError')
 if(editor.data!==null&&!Array.isArray(editor.data)||!Array.isArray(artifact.drafts)||artifact.drafts.some((draft:any)=>!draft||typeof draft.dirty!=='boolean'))throw Error('无法确认目标聊天的文件与富产物草稿状态')
 if(scope.root&&(editor.root!==scope.root||artifact.root!==scope.root))throw Error('目标聊天的草稿工作目录已变化')
 if((Array.isArray(editor.data)&&editor.data.some((draft:any)=>draft.create||draft.content!==draft.saved))||artifact.drafts.some((draft:any)=>draft.dirty===true))throw Error('目标聊天有未保存文件或富产物草稿，请先保存或明确丢弃')
}
