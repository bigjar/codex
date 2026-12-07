import Markdown, { defaultUrlTransform,type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { Children, isValidElement, memo,useContext,useState,type ReactNode } from 'react'
import { MermaidDiagram } from './MermaidDiagram'
import {FileDeliveryContext} from './FileDelivery'
import {fileReference} from '../lib/file-reference'
import {Check,CodeXml,Copy,File,WrapText} from 'lucide-react'

const FileAnchor:NonNullable<Components['a']>=({href,children})=>{
  const context=useContext(FileDeliveryContext),reference=href?fileReference(href):null
  // A code-formatted link label belongs to the link action, not a nested button.
  const label=<FileDeliveryContext.Provider value={null}>{children}</FileDeliveryContext.Provider>
  if(reference&&context){
    const exact=context.files.find(file=>file.path===reference.path)
    const matches=reference.path.includes('/')?[]:context.files.filter(file=>file.name===reference.path)
    const resolved={...reference,path:exact?.path??(matches.length===1?matches[0].path:reference.path)}
    const ambiguous=!exact&&matches.length>1
    return <button type="button" className="inline-file-reference" disabled={context.disabled||ambiguous} onClick={()=>context.open(resolved)} title={ambiguous?'多个交付文件同名，请从交付文件列表打开':`打开 ${resolved.path}`}><File aria-hidden="true" size={14}/>{label}</button>
  }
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

const codeLanguageNames=new Map(Object.entries({bash:'Bash',sh:'Shell',zsh:'Zsh',javascript:'JavaScript',js:'JavaScript',typescript:'TypeScript',ts:'TypeScript',python:'Python',py:'Python',yaml:'YAML',yml:'YAML',json:'JSON',xml:'XML',html:'HTML',text:'纯文本'}))

function ChatCodeBlock({children,language,source}:{children:ReactNode;language:string;source:string}){
  const [wrap,setWrap]=useState(false),[copy,setCopy]=useState<'done'|'failed'|null>(null)
  async function copyCode(){
    try{await navigator.clipboard.writeText(source);setCopy('done')}
    catch{setCopy('failed')}
  }
  return <div className="chat-code-block" data-wrap={wrap}>
    <header><CodeXml size={16}/><span>{codeLanguageNames.get(language.toLowerCase())??language}</span>
      <button type="button" aria-label="代码自动换行" title="代码自动换行" aria-pressed={wrap} onClick={()=>setWrap(value=>!value)}><WrapText size={16}/></button>
      <button type="button" aria-label="复制代码" title={copy==='done'?'已复制':'复制代码'} onClick={()=>void copyCode()}>{copy==='done'?<Check size={16}/>:<Copy size={16}/>}</button>
    </header>
    <pre>{children}</pre>
    {copy==='failed'?<small role="status">无法复制代码</small>:null}
  </div>
}

function renderFence(children:ReactNode,document:boolean){
  const code=Children.toArray(children)[0]
  const element=isValidElement<{className?:string;children?:ReactNode}>(code)?code:null
  const language=element?.props.className?.match(/(?:^|\s)language-([\w.+#-]+)/)?.[1]
  if(language==='mermaid')return <MermaidDiagram source={String(element?.props.children??'').replace(/\n$/,'')}/>
  if(!document)return language
    ? <ChatCodeBlock language={language} source={String(element?.props.children??'').replace(/\n$/,'')}>{children}</ChatCodeBlock>
    : <pre>{children}</pre>
  return <div className="markdown-document-code">
    {language?<span className="markdown-code-language">{language}</span>:null}
    <pre>{children}</pre>
  </div>
}

// Stable component identities preserve diagrams while the live timer rerenders.
const components: Components = {
  pre: ({children}) => renderFence(children,false),
  a: FileAnchor,
  code:FileCode,
  table: ({children}) => <div className="markdown-table"><table>{children}</table></div>,
}

const documentComponents: Components = {
  ...components,
  pre: ({children})=>renderFence(children,true),
  table: ({children})=><div className="markdown-table" role="region" aria-label="表格" tabIndex={0}><table>{children}</table></div>,
}

export const MarkdownMessage = memo(function MarkdownMessage({content,document=false}: {content: string;document?:boolean}) {
  const fileContext=useContext(FileDeliveryContext)
  return <div className={document?'markdown-document':'result-text markdown-message'}>
    <Markdown remarkPlugins={document?[[remarkGfm,{singleTilde:false}]]:[remarkGfm]} skipHtml components={document?documentComponents:components} urlTransform={(href,key)=>key==='href'&&fileContext&&fileReference(href)?href:defaultUrlTransform(href)}>{content}</Markdown>
  </div>
})
