import { ChevronDown, Settings2 } from 'lucide-react'
import { ActionMenu, type MenuAction } from './InteractionSurface'
import type { ModelInfo } from '../types'

function displayModelName(info: ModelInfo, selected: string | null | undefined): string {
  const current = selected || info.model
  if (!current) return '配置模型'
  if (current.includes('::')) {
    const [, model] = current.split('::')
    return model || current
  }
  return current
}

export function ComposerModelPicker({
  info,
  selected,
  disabled,
  onSelect,
  onSettings,
}: {
  info: ModelInfo
  selected: string | null | undefined
  disabled: boolean
  onSelect: (model: string | null) => void
  onSettings: () => void
}) {
  const activeKey = selected || info.model
  const actions: MenuAction[] = []
  const multiProvider = (info.providers?.length || 0) > 1

  if (multiProvider && info.providers) {
    const seenPlain = new Set<string>()
    info.providers.forEach((provider, providerIndex) => {
      provider.models.forEach((variant, modelIndex) => {
        const isDefault =
          provider.id === (info.default_provider_id || info.providers?.[0]?.id) &&
          variant.model === info.model
        let key: string
        if (isDefault) {
          seenPlain.add(variant.model)
          key = variant.model
        } else if (!seenPlain.has(variant.model) && variant.model !== info.model) {
          seenPlain.add(variant.model)
          key = variant.model
        } else {
          key = `${provider.id}::${variant.model}`
        }
        actions.push({
          id: `${provider.id}::${variant.model}`,
          label: `${provider.name} · ${variant.model}`,
          checked: activeKey === key || (isDefault && !selected),
          separator: providerIndex > 0 && modelIndex === 0,
          onSelect: () => onSelect(isDefault ? null : key),
        })
      })
    })
  } else {
    const models = [
      ...new Set([info.model, ...(info.variants || []).map((model) => model.model)]),
    ].filter(Boolean)
    for (const model of models) {
      actions.push({
        id: model,
        label: model,
        checked: activeKey === model,
        onSelect: () => onSelect(model === info.model ? null : model),
      })
    }
  }

  actions.push({
    id: 'configure',
    label: '模型提供商设置…',
    icon: <Settings2 size={15} />,
    separator: true,
    onSelect: onSettings,
  })

  return (
    <ActionMenu
      label={`选择模型：${displayModelName(info, selected)}`}
      className="model-button"
      disabled={disabled}
      actions={actions}
    >
      <span className="model-name">
        {info.configured ? displayModelName(info, selected) : '配置模型'}
      </span>
      <ChevronDown size={12} />
    </ActionMenu>
  )
}
