import Markdown, { type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { Children, isValidElement } from 'react'
import { MermaidDiagram } from './MermaidDiagram'

// Stable component identities preserve diagrams while the live timer rerenders.
const components: Components = {
  pre: ({children}) => {
    const code = Children.toArray(children)[0]
    if (isValidElement<{className?: string; children?: unknown}>(code) && code.props.className?.split(/\s+/).includes('language-mermaid')) {
      return <MermaidDiagram source={String(code.props.children ?? '').replace(/\n$/, '')} />
    }
    return <pre>{children}</pre>
  },
  a: ({href, children}) => <a href={href} target="_blank" rel="noopener noreferrer">{children}</a>,
  table: ({children}) => <div className="markdown-table"><table>{children}</table></div>,
}

export function MarkdownMessage({content}: {content: string}) {
  return <div className="result-text markdown-message">
    <Markdown remarkPlugins={[remarkGfm]} skipHtml components={components}>{content}</Markdown>
  </div>
}
