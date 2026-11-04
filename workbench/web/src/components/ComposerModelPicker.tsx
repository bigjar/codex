import {ChevronDown, Settings2} from 'lucide-react'
import {ActionMenu} from './InteractionSurface'
import type {ModelInfo} from '../types'

export function ComposerModelPicker({info, selected, disabled, onSelect, onSettings}: {info: ModelInfo; selected: string | null | undefined; disabled: boolean; onSelect: (model: string | null) => void; onSettings: () => void}) {
  const models = [...new Set([info.model, ...(info.variants || []).map(model => model.model)])].filter(Boolean)
  return <ActionMenu label={`选择模型：${selected || info.model}`} className="model-button" disabled={disabled} actions={[
    ...models.map(model => ({id: model, label: model, checked: (selected || info.model) === model, onSelect: () => onSelect(model === info.model ? null : model)})),
    {id: 'configure', label: '模型提供商设置…', icon: <Settings2 size={15}/>, separator: true, onSelect: onSettings},
  ]}><span className="model-name">{info.configured ? selected || info.model : '配置模型'}</span><ChevronDown size={12}/></ActionMenu>
}
