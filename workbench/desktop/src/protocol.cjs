const fs=require('node:fs/promises')
const path=require('node:path')
const {APP_ORIGIN,SHELL_PATHS}=require('./config.cjs')
const CSP="default-src 'self'; script-src 'self'; worker-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; font-src 'self' data:; connect-src 'self'; object-src 'none'; frame-src 'self' http://127.0.0.1:* http://*.localhost:*; base-uri 'none'; form-action 'self'"
const APP_PROXY_CSP="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-src blob:; connect-src 'none'; form-action 'none'; base-uri 'none'"
const PDF_WORKER_CSP=CSP.replace("script-src 'self'","script-src 'self' 'wasm-unsafe-eval'")
const types={'.html':'text/html; charset=utf-8','.js':'text/javascript; charset=utf-8','.mjs':'text/javascript; charset=utf-8','.css':'text/css; charset=utf-8','.svg':'image/svg+xml','.png':'image/png','.jpg':'image/jpeg','.ico':'image/x-icon','.woff2':'font/woff2','.wasm':'application/wasm','.json':'application/json'}
function createProtocol({web,assets,getBackend}) {
  return async request=>{
    try {
      const url=new URL(request.url)
      if(url.protocol!=='app:' || url.host!=='workbench' || url.username || url.password)return new Response('Forbidden',{status:403})
      if(request.initiatorOrigin && request.initiatorOrigin!==APP_ORIGIN)return new Response('Forbidden',{status:403})
      const decoded=decodeURIComponent(url.pathname)
      if(decoded.includes('\\') || decoded.includes('\0'))return new Response('Invalid path',{status:400})
      if(decoded.startsWith('/api/')) {
        if(request.initiatorOrigin!==APP_ORIGIN)return new Response('Forbidden',{status:403})
        const headers=new Headers()
        for(const name of ['content-type','accept'])if(request.headers.get(name))headers.set(name,request.headers.get(name))
        const body=['GET','HEAD'].includes(request.method)?undefined:await request.arrayBuffer()
        if(body?.byteLength>(decoded.endsWith('/dev/media/transcribe')?14_000_000:8_000_000))return new Response('Request too large',{status:413})
        const response=await getBackend().fetch(decoded+url.search,{method:request.method,headers,body,signal:request.signal})
        const outputHeaders=new Headers(response.headers);outputHeaders.set('cache-control','no-store')
        return new Response(response.body,{status:response.status,headers:outputHeaders})
      }
      if(!['GET','HEAD'].includes(request.method))return new Response('Method not allowed',{status:405})
      const root=decoded.startsWith('/desktop/')?assets:web
      const relative=decoded.startsWith('/desktop/')?decoded.slice('/desktop/'.length):SHELL_PATHS.includes(decoded)?'index.html':decoded.slice(1)
      const file=path.resolve(root,relative), resolvedRoot=await fs.realpath(root)
      const real=await fs.realpath(file)
      const inside=path.relative(resolvedRoot,real)
      if(!inside || inside.startsWith('..') || path.isAbsolute(inside))return new Response('Forbidden',{status:403})
      const bytes=request.method==='HEAD'?null:await fs.readFile(real)
      const policy=relative==='mcp-app-proxy.html'?APP_PROXY_CSP:/^assets\/pdf\.worker\.min-[A-Za-z0-9_-]+\.mjs$/.test(relative)?PDF_WORKER_CSP:CSP
      return new Response(bytes,{headers:{'content-type':types[path.extname(real)] || 'application/octet-stream','content-security-policy':policy,'x-content-type-options':'nosniff'}})
    } catch(error) {
      return new Response(JSON.stringify({detail:error.code==='ENOENT'?'文件不存在':'桌面后端暂时离线，请从菜单重启后端。'}),{status:error.code==='ENOENT'?404:503,headers:{'content-type':'application/json','cache-control':'no-store'}})
    }
  }
}
module.exports={createProtocol,CSP}
