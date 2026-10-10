import { useEffect, useState } from 'react'

let renderer: Promise<typeof import('mermaid')['default']> | undefined
let sequence = 0
function loadRenderer() {
  renderer ??= import('mermaid').then(({default: mermaid}) => {
    mermaid.initialize({startOnLoad: false, theme: 'dark', securityLevel: 'strict',
      suppressErrorRendering: true, maxTextSize: 50000, maxEdges: 500,
      flowchart: {htmlLabels: false}, fontFamily: 'system-ui, sans-serif'})
    return mermaid
  }).catch(error => {renderer = undefined; throw error})
  return renderer
}

export function MermaidDiagram({source}: {source: string}) {
  const [result, setResult] = useState<{source: string; svg?: string; failed?: boolean}>()
  useEffect(() => {
    let cancelled = false
    // Debounce streamed tokens and ignore stale asynchronous results.
    const timer = window.setTimeout(async () => {
      let container: HTMLDivElement | undefined
      try {
        if (source.length > 50000) throw new Error('Diagram too large')
        const mermaid = await loadRenderer()
        if (cancelled) return
        container = document.createElement('div')
        container.style.cssText = 'position:fixed;left:-100000px;top:0;width:1000px;visibility:hidden;pointer-events:none'
        document.body.append(container)
        const {svg} = await mermaid.render(`workspace-mermaid-${++sequence}`, source, container)
        // Mermaid may emit HTML void tags in foreignObject labels. An SVG image
        // needs XML, so serialize the inert parsed DOM rather than raw HTML.
        const template = document.createElement('template')
        template.innerHTML = svg
        const element = template.content.querySelector('svg')
        if (!element) throw new Error('Missing SVG')
        const xml = new XMLSerializer().serializeToString(element)
        if (!cancelled) setResult({source, svg: xml})
      } catch {
        if (!cancelled) setResult({source, failed: true})
      } finally {container?.remove()}
    }, 300)
    return () => {cancelled = true; window.clearTimeout(timer)}
  }, [source])
  const current = result?.source === source ? result : undefined
  return <section className="mermaid-diagram" aria-label="Mermaid 图表">
    {current?.svg ? <>
      <div className="mermaid-preview"><img alt="Mermaid 图表" onError={() => setResult({source, failed: true})} src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(current.svg)}`} /></div>
      <details><summary>查看 Mermaid 源码</summary><pre><code>{source}</code></pre></details>
    </> : <>
      <small>{current?.failed ? '图表暂无法渲染，显示源码（可能尚未输出完整或语法有误）。' : '正在生成图表…'}</small>
      <pre><code>{source}</code></pre>
    </>}
  </section>
}
