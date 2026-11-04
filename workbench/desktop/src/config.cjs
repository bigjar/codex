const path=require('node:path')
const fs=require('node:fs')

const APP_ORIGIN='app://workbench'
const APP_URL=APP_ORIGIN+'/index.html'
function parseArgs(args) {
  const result={}
  for(let index=0;index<args.length;index++) {
    const arg=args[index]
    if(arg.startsWith('nexus://')){const thread=parseDeepLink(arg);if(!thread)throw Error('无效工作台链接');result.thread=thread;continue}
    if(arg.startsWith('--inspect') || arg.startsWith('--remote-debugging-'))continue
    if(!['--data','--workspace','--user-data','--thread'].includes(arg))throw Error(`未知桌面参数：${arg}`)
    const value=args[++index]
    if(!value || value.startsWith('--'))throw Error(`${arg} 缺少参数`)
    result[arg.slice(2).replace('-','_')]=arg==='--thread'?value:path.resolve(value)
  }
  return result
}
function readSettings(file) {try{return JSON.parse(fs.readFileSync(file,'utf8'))}catch{return {}}}
function saveSettings(file,value) {
  fs.mkdirSync(path.dirname(file),{recursive:true,mode:0o700})
  const temporary=file+'.tmp'
  fs.writeFileSync(temporary,JSON.stringify(value,null,2),{mode:0o600})
  fs.renameSync(temporary,file)
}
function runtimePaths(appPath,resourcesPath,packaged) {
  const root=packaged?path.join(resourcesPath,'workbench'):path.resolve(appPath,'..')
  const manifest=packaged?readSettings(path.join(root,'runtime.json')):{}
  return {binary:packaged?path.join(root,'codex-workbench'+(process.platform==='win32'?'.exe':'')):process.env.WORKBENCH_BIN || path.join(root,'bin/debug/codex-workbench'),web:path.join(root,packaged?'web':'web/dist'),browser:path.join(root,'browser/dist/server.js'),computerHelper:path.join(root,'computer-use',...(packaged?[]:['bin']),'NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use'),browserExecutable:manifest.browserExecutable?path.join(root,manifest.browserExecutable):process.env.WORKBENCH_BROWSER_EXECUTABLE_PATH}
}
function externalUrl(raw) {
  try{const url=new URL(raw);return ['http:','https:'].includes(url.protocol)&&!url.username&&!url.password?url.href:undefined}catch{return undefined}
}
const SHELL_PATHS=['/','/index.html','/settings/general-settings','/settings/personalization']
function trustedPage(raw) {
  try{const url=new URL(raw);return url.protocol==='app:'&&url.host==='workbench'&&[...SHELL_PATHS,'/desktop/startup.html'].includes(url.pathname)&&!url.username&&!url.password}catch{return false}
}
function parseDeepLink(raw) {
  return typeof raw==='string'?raw.match(/^nexus:\/\/threads\/([A-Za-z0-9_-]{1,160})$/)?.[1]:undefined
}
function trustedDownload(url,source,trustedContents) {
  return source===trustedContents&&Boolean(source)&&trustedPage(source.getURL())&&url.startsWith('blob:'+APP_ORIGIN+'/')
}
module.exports={APP_ORIGIN,APP_URL,SHELL_PATHS,parseArgs,readSettings,saveSettings,runtimePaths,externalUrl,trustedPage,parseDeepLink,trustedDownload}
