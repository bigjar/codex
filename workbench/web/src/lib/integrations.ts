import { useEffect, useState } from 'react'

export type ConnectorTool = { name: string; description: string; policy: 'read' | 'approval' | 'disabled' }
export type Connector = { id: string; name: string; url: string; has_token: boolean; connected: boolean; error: string; tools: ConnectorTool[]; transport?:'http'|'stdio';auth_mode?:'token'|'oauth';protocol?:string;command?:string;args?:string[];workspace_id?:string;network?:boolean;env_keys?:string[] }
export type Plugin = { package?:{digest:string;root:string;files:{path:string;size:number}[];notice:string;mcp_servers:Record<string,{command?:string;args?:string[];url?:string;env_keys?:string[]}>};id: string; name: string; description: string; version: string; kind: 'skill' | 'tools' | 'bundle'; connector: boolean; enabled?: boolean; global_enabled?: boolean; overridden?: boolean; override_count?: number; connector_id?: string; connector_ids?:string[]; connections?:Connector[]; connection?: Connector | null; ready?: boolean; local?: boolean; source?: string; skills?: {name: string; description: string; path?: string}[] }
export type PluginList = { installed: Plugin[]; catalog: Plugin[]; errors: {path?: string; error: string}[] }
export type Skill = {id: string; name: string; display_name?:string; description: string; path: string; source: 'local' | 'imported' | 'plugin' | 'skillhub'; coordinate?:string; version?:string; author?:string; plugin_id?: string; plugin_name?: string; enabled: boolean; parent_enabled: boolean; removable: boolean; scope?: 'global' | 'project'; workspace_id?: string; global_enabled?: boolean; overridden?: boolean; skill_overridden?: boolean}
export type SkillList = {skills: Skill[]; errors: {path?: string; error: string}[]}

export async function integrationApi<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch('/api/integrations' + path, {...init, headers: {'Content-Type': 'application/json', ...init?.headers}})
  const value = await response.json()
  if (!response.ok) throw new Error(typeof value.detail === 'string' ? value.detail : '请求格式无效，请检查输入')
  return value as T
}

export function useProjectPlugins(projectId: string, refreshKey: string | null) {
  const [plugins, setPlugins] = useState<Plugin[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [revision, setRevision] = useState(0)
  useEffect(() => {
    const controller = new AbortController()
    setLoading(true)
    setError('')
    void integrationApi<PluginList>('/plugins?workspace_id=' + encodeURIComponent(projectId), {signal: controller.signal})
      .then(value => {if (!controller.signal.aborted) {setPlugins(value.installed || []); setError(value.errors?.map(e => e.error).join('；') || '')}})
      .catch(e => {if (!controller.signal.aborted) setError(e instanceof Error ? e.message : '无法读取插件列表')})
      .finally(() => {if (!controller.signal.aborted) setLoading(false)})
    return () => controller.abort()
  }, [projectId, refreshKey, revision])
  const refresh = () => {setLoading(true); setError(''); setRevision(value => value + 1)}
  return {plugins, loading, error, refresh}
}
