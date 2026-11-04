export type DevScope = {projectId: string; threadId: string | null}
export async function devApi(scope: DevScope, path: string, init?: RequestInit, query: Record<string,string> = {}) {
  const params = new URLSearchParams({...query,...(scope.threadId ? {thread_id:scope.threadId} : {})})
  const response = await fetch(`/api/runtime/projects/${encodeURIComponent(scope.projectId)}/dev/${path}?${params}`,init)
  const result = await response.json()
  if(!response.ok) throw new Error(result.detail || '开发面板操作失败')
  return result
}
export function devBody(scope: DevScope, body: Record<string,unknown>): RequestInit {
  return {method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({...body,thread_id:scope.threadId || ''})}
}
export type DiffLine = {text:string; kind:'add'|'delete'|'context'|'header'; old?:number; next?:number}
export function diffLines(diff: string): DiffLine[] {
  let old=0,next=0,inHunk=false
  return diff.split('\n').map(text=>{
    const hunk=text.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/)
    if(hunk){old=Number(hunk[1]);next=Number(hunk[2]);inHunk=true;return {text,kind:'header'}}
    if(text.startsWith('diff ')||text.startsWith('--- ')||text.startsWith('+++ ')){inHunk=false;return {text,kind:'header'}}
    if(!inHunk||text.startsWith('\\')||!text)return {text,kind:'header'}
    if(text.startsWith('+'))return {text,kind:'add',next:next++}
    if(text.startsWith('-'))return {text,kind:'delete',old:old++}
    if(text.startsWith(' '))return {text,kind:'context',old:old++,next:next++}
    return {text,kind:'header'}
  })
}
