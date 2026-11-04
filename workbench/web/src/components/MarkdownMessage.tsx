import Markdown, { defaultUrlTransform,type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { Children, isValidElement, memo,useContext } from 'react'
import { MermaidDiagram } from './MermaidDiagram'
import {FileDeliveryContext} from './FileDelivery'
import {fileReference} from '../lib/file-reference'

const FileAnchor:NonNullable<Components['a']>=({href,children})=>{
  const context=useContext(FileDeliveryContext),reference=href?fileReference(href):null
  // A code-formatted link label belongs to the link action, not a nested button.
  const label=<FileDeliveryContext.Provider value={null}>{children}</FileDeliveryContext.Provider>
  if(reference&&context)return <button type="button" className="inline-file-reference" disabled={context.disabled} onClick={()=>context.open(reference)} title={`打开 ${reference.path}`}>{label}</button>
  if(reference)return <span>{label}</span>
  if(!href)return <span>{label}</span>
  return <a href={href} target="_blank" rel="noopener noreferrer">{label}</a>
}
const FileCode:NonNullable<Components['code']>=({children,className})=>{
  const context=useContext(FileDeliveryContext),text=String(children),matches=!className&&!text.includes('\n')?context?.files.filter(file=>file.path===text||file.name===text):[]
  const file=matches?.find(file=>file.path===text)??(matches?.length===1?matches[0]:null)
  // Legacy messages have no delivery record. Explicit filename-shaped code can
  // still request a scoped lookup on click; its text is never proof of a file.
  const legacy=!className&&!text.includes('\n')&&!matches?.length&&/\.(?:pptx?|docx?|xlsx?|pdf|csv|tsv|ipynb|html?|tex|md|txt|py|rs|tsx?|jsx?|json|ya?ml|toml|sh|go|java|c|cpp|h|css|png|jpe?g|gif|webp)$/i.test(text)?fileReference(text):null
  const reference=file?{path:file.path}:legacy
  return reference&&context?<button type="button" className="inline-file-reference" disabled={context.disabled} title={`打开 ${reference.path}`} onClick={()=>context.open(reference)}><code>{children}</code></button>:<code className={className}>{children}</code>
}

// Stable component identities preserve diagrams while the live timer rerenders.
const components: Components = {
  pre: ({children}) => {
    const code = Children.toArray(children)[0]
    if (isValidElement<{className?: string; children?: unknown}>(code) && code.props.className?.split(/\s+/).includes('language-mermaid')) {
      return <MermaidDiagram source={String(code.props.children ?? '').replace(/\n$/, '')} />
    }
    return <pre>{children}</pre>
  },
  a: FileAnchor,
  code:FileCode,
  table: ({children}) => <div className="markdown-table"><table>{children}</table></div>,
}

export const MarkdownMessage = memo(function MarkdownMessage({content}: {content: string}) {
  const fileContext=useContext(FileDeliveryContext)
  return <div className="result-text markdown-message">
    <Markdown remarkPlugins={[remarkGfm]} skipHtml components={components} urlTransform={(href,key)=>key==='href'&&fileContext&&fileReference(href)?href:defaultUrlTransform(href)}>{content}</Markdown>
  </div>
})
