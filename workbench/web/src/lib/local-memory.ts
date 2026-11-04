export type ChatMemoryPreferences = {use_memories?: boolean; generate_memories?: boolean}
export type LocalMemorySettings = {
  enabled: boolean
  use_memories: boolean
  generate_memories: boolean
  version: 'v1' | 'v2'
  dedicated_tools: boolean
  disable_on_external_context: boolean
  extract_model: string | null
  consolidation_model: string | null
  budget_tokens: number
  budget_seconds: number
}
export type LocalMemoryView = {
  settings: LocalMemorySettings
  effective: {enabled: boolean; use_memories: boolean; generate_memories: boolean; version: 'v1' | 'v2'}
  chat: null | {id: string; use_memories: boolean; generate_memories: boolean; locked: boolean; version: 'v1' | 'v2'}
}
export const LOCAL_MEMORY_CHANGED_EVENT = 'nexus:local-memory-changed'

export async function memoryApi<T = Record<string, unknown>>(path: string, init?: RequestInit): Promise<T> {
  if (!path.startsWith('/') || path.startsWith('//')) throw new Error('记忆请求地址无效')
  const headers = new Headers(init?.headers)
  if (init?.body != null && !headers.has('Content-Type')) headers.set('Content-Type', 'application/json')
  const response = await fetch('/api' + path, {...init, headers})
  let value: unknown
  try { value = await response.json() } catch { throw new Error(response.ok ? '记忆服务返回了无效数据' : `记忆请求失败（${response.status}）`) }
  if (!response.ok) {
    const detail = value && typeof value === 'object' && 'detail' in value ? (value as {detail: unknown}).detail : null
    throw new Error(typeof detail === 'string' && detail ? detail : `记忆请求失败（${response.status}）`)
  }
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('记忆服务返回了无效数据')
  return value as T
}

function object(value: unknown): value is Record<string, unknown> { return !!value && typeof value === 'object' && !Array.isArray(value) }
function version(value: unknown): value is 'v1' | 'v2' { return value === 'v1' || value === 'v2' }
export function parseMemoryView(value: unknown): LocalMemoryView {
  if (!object(value) || !object(value.settings) || !object(value.effective)) throw new Error('记忆设置数据不完整')
  const settings = value.settings, effective = value.effective
  for (const key of ['enabled', 'use_memories', 'generate_memories', 'dedicated_tools', 'disable_on_external_context']) {
    if (typeof settings[key] !== 'boolean') throw new Error('记忆设置数据不完整')
  }
  for (const key of ['enabled', 'use_memories', 'generate_memories']) if (typeof effective[key] !== 'boolean') throw new Error('记忆状态数据不完整')
  if (!version(settings.version) || !version(effective.version)) throw new Error('记忆版本无效')
  for (const key of ['extract_model', 'consolidation_model']) if (settings[key] !== null && typeof settings[key] !== 'string') throw new Error('记忆模型设置无效')
  for (const key of ['budget_tokens', 'budget_seconds']) if (typeof settings[key] !== 'number' || !Number.isFinite(settings[key])) throw new Error('记忆预算设置无效')
  if (value.chat !== null) {
    if (!object(value.chat) || typeof value.chat.id !== 'string' || !version(value.chat.version)
      || ['use_memories', 'generate_memories', 'locked'].some(key => typeof (value.chat as Record<string, unknown>)[key] !== 'boolean')) throw new Error('聊天记忆状态无效')
  }
  return value as LocalMemoryView
}
export async function fetchMemoryView(path: string, init?: RequestInit): Promise<LocalMemoryView> {
  return parseMemoryView(await memoryApi(path, init))
}
export function announceMemoryChanged(threadId?: string) {
  window.dispatchEvent(new CustomEvent(LOCAL_MEMORY_CHANGED_EVENT, {detail: {threadId}}))
}
