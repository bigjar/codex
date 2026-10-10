import { Fragment } from 'react'
import { Package } from 'lucide-react'

export type PluginReference = {id: string; name: string}

export function pluginPrompt(prompt: string, plugins: PluginReference[]) {
  const mentions = plugins.map(p => `[${p.name.replace(/[\\\[\]]/g, '\\$&').replace(/\s+/g, ' ')}](plugin://${p.id})`)
  return prompt + (mentions.length ? '\n\n使用插件：' + mentions.join(' ') : '')
}

// Only our plugin references become badges. User messages remain plain text otherwise.
export function UserMessageContent({content}: {content: string}) {
  const matches = [...content.matchAll(/\[((?:\\.|[^\]\\\n])+)\]\(plugin:\/\/([a-z][a-z0-9-]{0,59})\)/g)]
  let start = 0
  const parts = matches.map(match => {
    const text = content.slice(start, match.index)
    start = match.index! + match[0].length
    return <Fragment key={match.index}>{text}<span className="plugin-mention" title={`插件：${match[2]}`}><Package size={14}/>{match[1].replace(/\\([\\\[\]])/g, '$1')}</span></Fragment>
  })
  return <>{parts}{content.slice(start)}</>
}
