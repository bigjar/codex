import type { ConversationMessage, RunOptions, Thread } from '../types'

export const isCompactViewport = () =>
  typeof window !== 'undefined' &&
  !window.workbenchDesktop &&
  window.matchMedia('(max-width: 820px)').matches

export function formatThread(raw: {
  id: string
  title: string
  created_at?: string
  updated_at?: string
  workspace_id?: string
}): Thread {
  const updated = raw.updated_at ? new Date(raw.updated_at) : new Date()
  const now = new Date()
  const today = updated.toDateString() === now.toDateString()
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)
  const isYesterday = updated.toDateString() === yesterday.toDateString()
  const elapsedMinutes = Math.max(0, Math.floor((now.getTime() - updated.getTime()) / 60_000))
  const time =
    elapsedMinutes < 1
      ? '刚刚'
      : elapsedMinutes < 60
        ? `${elapsedMinutes} 分钟`
        : today
          ? `${Math.floor(elapsedMinutes / 60)} 小时`
          : isYesterday
            ? '昨天'
            : updated.toLocaleDateString('zh-CN')
  return {
    ...raw,
    group: today ? '今天' : isYesterday ? '昨天' : '更早',
    time,
  }
}

export function localMessage(
  role: ConversationMessage['role'],
  content: string,
): ConversationMessage {
  return { id: `local-${role}-${Date.now()}-${Math.random()}`, role, content }
}

export const chatStorage = () =>
  new URLSearchParams(window.location.search).has('window') ? sessionStorage : localStorage

export const defaultOptions: RunOptions = {
  workspace_id: 'default',
  isolation: 'shared',
  review: false,
  acceptance: [],
}
