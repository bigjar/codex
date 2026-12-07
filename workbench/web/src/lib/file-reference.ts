export type FileReference = {path:string;line?:number;column?:number;runId?:string;download?:boolean;verifiedSha256?:string}

/** Parse syntax only. The host must resolve and authorize the resulting path. */
export function fileReference(href:string):FileReference|null {
  let path=href.trim()
  if(!path||path.length>4096||/[\u0000-\u001f]/.test(path))return null
  if(/^file:/i.test(path)){
    try{const url=new URL(path);if(url.hostname&&url.hostname!=='localhost'||url.search)return null;path=url.pathname+url.hash}catch{return null}
  }else if(/^[a-z][a-z0-9+.-]*:\/\//i.test(path)||/^(?:javascript|data|vbscript|mailto|tel|sandbox):/i.test(path))return null
  let line:number|undefined,column:number|undefined
  const location=path.match(/(?::(\d+)(?::(\d+))?|#L(\d+)(?:C(\d+))?(?:-L?\d+)?)$/)
  if(location){line=Number(location[1]||location[3]);column=Number(location[2]||location[4])||undefined;path=path.slice(0,location.index)}
  try{path=decodeURIComponent(path)}catch{return null}
  if(!path||/[\u0000-\u001f]/.test(path)||/^[a-z][a-z0-9+.-]*:/i.test(path)||path.startsWith('//'))return null
  if(!path.startsWith('/')&&!path.startsWith('@root/')&&!path.startsWith('./')&&!/[\/]|\.[\w-]+$/u.test(path))return null
  if(line!==undefined&&(!Number.isSafeInteger(line)||line<1)||column!==undefined&&(!Number.isSafeInteger(column)||column<1))return null
  return {path,line,column}
}
