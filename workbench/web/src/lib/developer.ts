export type DevScope = {projectId: string; threadId: string | null; repositoryRoot?:string}
export async function devApi(scope: DevScope, path: string, init?: RequestInit, query: Record<string,string> = {}) {
  const params = new URLSearchParams({...query,...(scope.threadId ? {thread_id:scope.threadId} : {}),...(scope.repositoryRoot?{repository_root:scope.repositoryRoot}:{})})
  const response = await fetch(`/api/runtime/projects/${encodeURIComponent(scope.projectId)}/dev/${path}?${params}`,init)
  const result = await response.json()
  if(!response.ok) throw new Error(result.detail || '开发面板操作失败')
  return result
}
export function devBody(scope: DevScope, body: Record<string,unknown>): RequestInit {
  return {method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({...body,thread_id:scope.threadId || '',...(scope.repositoryRoot?{repository_root:scope.repositoryRoot}:{})})}
}
export type DiffLine = {text:string; kind:'add'|'delete'|'context'|'header'; old?:number; next?:number}
export function diffLines(diff: string): DiffLine[] {
  let old=0,next=0,oldRemaining=0,newRemaining=0,inHunk=false
  return diff.split('\n').map(text=>{
    const hunk=text.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/)
    if(hunk){const counts=text.match(/^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@/)!;old=Number(hunk[1]);next=Number(hunk[2]);oldRemaining=counts[1]===undefined?1:Number(counts[1]);newRemaining=counts[2]===undefined?1:Number(counts[2]);inHunk=true;return {text,kind:'header'}}
    if(inHunk&&oldRemaining===0&&newRemaining===0&&!text.startsWith('\\'))inHunk=false
    if(!inHunk&&(text.startsWith('diff ')||text.startsWith('--- ')||text.startsWith('+++ ')))return {text,kind:'header'}
    if(!inHunk||text.startsWith('\\')||!text)return {text,kind:'header'}
    if(text.startsWith('+')){newRemaining--;return {text,kind:'add',next:next++}}
    if(text.startsWith('-')){oldRemaining--;return {text,kind:'delete',old:old++}}
    if(text.startsWith(' ')){oldRemaining--;newRemaining--;return {text,kind:'context',old:old++,next:next++}}
    return {text,kind:'header'}
  })
}
