import {useCallback, useEffect, useState} from 'react'

export type GeneralPreferences = {
  terminalPosition: 'bottom' | 'right'
  sendShortcut: 'enter' | 'cmdIfMultiline' | 'cmdAlways'
  followUp: 'queue' | 'steer'
  autoPreview:boolean
}
const KEY = 'NEXUS:general-preferences:v1'
export const GENERAL_PREFERENCES_CHANGED_EVENT = 'nexus:general-preferences-changed'
const defaults: GeneralPreferences = {terminalPosition: 'bottom', sendShortcut: 'enter', followUp: 'queue',autoPreview:true}
function parse(value: unknown): GeneralPreferences {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('常规设置数据无效')
  const v = value as Record<string, unknown>
  if (!['bottom', 'right'].includes(String(v.terminalPosition)) || !['enter', 'cmdIfMultiline', 'cmdAlways'].includes(String(v.sendShortcut)) || !['queue', 'steer'].includes(String(v.followUp))) throw new Error('常规设置数据无效')
  return {terminalPosition: v.terminalPosition as GeneralPreferences['terminalPosition'], sendShortcut: v.sendShortcut as GeneralPreferences['sendShortcut'], followUp: v.followUp as GeneralPreferences['followUp'],autoPreview:v.autoPreview!==false}
}
function readStored(): {preferences: GeneralPreferences; error: string} {
  try {
    const raw = window.localStorage.getItem(KEY)
    return {preferences: raw === null ? {...defaults} : parse(JSON.parse(raw)), error: ''}
  } catch (error) {
    return {preferences: {...defaults}, error: `无法读取常规设置：${error instanceof Error ? error.message : '本地存储不可用'}`}
  }
}
export function readGeneralPreferences(): GeneralPreferences {return readStored().preferences}
export function useGeneralPreferences(): {preferences: GeneralPreferences; save: (patch: Partial<GeneralPreferences>) => void; error: string} {
  const [state, setState] = useState(readStored)
  useEffect(() => {
    const update = (event: Event) => {
      if (event instanceof StorageEvent && event.key !== KEY && event.key !== null) return
      setState(readStored())
    }
    window.addEventListener('storage', update)
    window.addEventListener(GENERAL_PREFERENCES_CHANGED_EVENT, update)
    return () => {window.removeEventListener('storage', update); window.removeEventListener(GENERAL_PREFERENCES_CHANGED_EVENT, update)}
  }, [])
  const save = useCallback((patch: Partial<GeneralPreferences>) => {
    const next = parse({...readGeneralPreferences(), ...patch})
    try {window.localStorage.setItem(KEY, JSON.stringify(next))} catch (error) {
      setState(previous => ({...previous, error: `无法保存常规设置：${error instanceof Error ? error.message : '本地存储不可用'}`}))
      throw error
    }
    setState({preferences: next, error: ''})
    window.dispatchEvent(new Event(GENERAL_PREFERENCES_CHANGED_EVENT))
  }, [])
  return {preferences: state.preferences, save, error: state.error}
}
