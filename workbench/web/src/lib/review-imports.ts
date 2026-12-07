import {javascriptLanguage,jsxLanguage,typescriptLanguage,tsxLanguage} from '@codemirror/lang-javascript'
import {pythonLanguage} from '@codemirror/lang-python'
import {rustLanguage} from '@codemirror/lang-rust'
import {javaLanguage} from '@codemirror/lang-java'
import {goLanguage} from '@codemirror/lang-go'
import type {LRLanguage} from '@codemirror/language'
import type {PatchRow} from './review-diff'

type ImportOptions={path:string;oldContent?:string;newContent?:string;partial?:boolean;added?:boolean;deleted?:boolean;annotations?:{line:number;side:'old'|'new'}[]}
function parserFor(path:string):{language:LRLanguage;name:'javascript'|'python'|'rust'|'java'|'go'}|undefined{
 const extension=path.split('.').at(-1)?.toLowerCase()
 if(extension==='tsx')return{language:tsxLanguage,name:'javascript'}
 if(['ts','mts','cts'].includes(extension||''))return{language:typescriptLanguage,name:'javascript'}
 if(extension==='jsx')return{language:jsxLanguage,name:'javascript'}
 if(['js','mjs','cjs'].includes(extension||''))return{language:javascriptLanguage,name:'javascript'}
 if(['py','pyi'].includes(extension||''))return{language:pythonLanguage,name:'python'}
 if(extension==='rs')return{language:rustLanguage,name:'rust'}
 if(extension==='java')return{language:javaLanguage,name:'java'}
 if(extension==='go')return{language:goLanguage,name:'go'}
 return undefined
}

/** Original 483694/A: complete top-level import statements occupying whole lines. */
function importLines(content:string,path:string):Set<number>{
 const result=new Set<number>(),parser=parserFor(path)
 if(!parser||content.length>1_000_000)return result
 const starts=[0];for(let i=0;i<content.length;i++)if(content[i]==='\n')starts.push(i+1)
 function lineAt(position:number){let low=0,high=starts.length;while(low+1<high){const middle=(low+high)>>>1;if(starts[middle]<=position)low=middle;else high=middle}return low}
 parser.language.parser.parse(content).iterate({enter({node}){
  if(node.parent?.parent)return
  const accepted=parser.name==='javascript'||parser.name==='java'?node.name==='ImportDeclaration':parser.name==='python'?node.name==='ImportStatement':parser.name==='go'?node.name==='ImportDecl':!node.getChild('Vis')&&['UseDeclaration','ExternCrateDeclaration'].includes(node.name)
  if(!accepted)return
  const first=lineAt(node.from),last=lineAt(Math.max(node.from,node.to-1)),lineEnd=starts[last+1]??content.length
  let end=node.to
  for(let sibling=node.nextSibling;sibling&&sibling.from<lineEnd&&sibling.to<=lineEnd&&['LineComment','BlockComment','Comment'].includes(sibling.name)&&!content.slice(end,sibling.from).trim();sibling=sibling.nextSibling)end=sibling.to
  if(content.slice(starts[first],node.from).trim()||content.slice(end,lineEnd).trim())return false
  let error=false;node.toTree().iterate({enter({type}){if(type.isError)error=true}})
  if(!error)for(let line=first;line<=last;line++)result.add(line+1)
  return false
 }})
 return result
}

/** Hide whole import-only hunks, preserving comment anchors and version semantics. */
export function importOnlyHunks(rows:PatchRow[],{path,oldContent,newContent,partial,added,deleted,annotations=[]}:ImportOptions):Set<number>{
 const result=new Set<number>()
 if(partial||added||deleted||oldContent===undefined||newContent===undefined)return result
 const oldImports=importLines(oldContent,path),newImports=importLines(newContent,path),groups=new Map<number,PatchRow[]>()
 for(const row of rows)if(row.hunk!==undefined){const group=groups.get(row.hunk)||[];group.push(row);groups.set(row.hunk,group)}
 for(const [hunk,group]of groups){
  if(annotations.some(annotation=>group.some(row=>(annotation.side==='old'?row.old:row.next)===annotation.line)))continue
  let sawImport=false,otherChange=false
  for(const row of group){
   if(row.kind!=='add'&&row.kind!=='delete')continue
   const isImport=row.kind==='add'?row.next!==undefined&&newImports.has(row.next):row.old!==undefined&&oldImports.has(row.old)
   if(isImport)sawImport=true
   else if(row.text.slice(1).trim()){otherChange=true;break}
  }
  if(sawImport&&!otherChange)result.add(hunk)
 }
 return result
}
