// Electron's patched fs treats app.asar as a virtual directory. Hash the actual
// archive bytes through original-fs; plain Node packaging/tests use native fs.
const fs=process.versions.electron?require('original-fs'):require('node:fs')
const path=require('node:path')
const crypto=require('node:crypto')
const {execFileSync}=require('node:child_process')

const MANIFEST='build-manifest.json'
const digest=value=>crypto.createHash('sha256').update(value).digest('hex')
function hashFile(file) {
  const hash=crypto.createHash('sha256'),buffer=Buffer.alloc(1024*1024),fd=fs.openSync(file,'r')
  try {let size;while((size=fs.readSync(fd,buffer,0,buffer.length,null)))hash.update(buffer.subarray(0,size))}finally{fs.closeSync(fd)}
  return hash.digest('hex')
}
function hashTree(root,{internalLinks=false,exclude=[]}={}) {
  const files=[]
  function walk(dir) {
    for(const name of fs.readdirSync(dir).sort()) {
      const file=path.join(dir,name),stat=fs.lstatSync(file)
      const relative=path.relative(root,file).split(path.sep).join('/')
      if(exclude.includes(relative))continue
      if(stat.isDirectory())walk(file)
      else if(stat.isFile())files.push({path:relative,sha256:hashFile(file)})
      else if(internalLinks&&stat.isSymbolicLink()){
        const resolved=path.relative(fs.realpathSync(root),fs.realpathSync(file))
        if(resolved==='..'||resolved.startsWith('..'+path.sep)||path.isAbsolute(resolved))throw Error('Bundled link escapes the runtime')
        files.push({path:relative,link:fs.readlinkSync(file)})
      }
      else throw Error('Build inputs must be regular files')
    }
  }
  walk(root)
  return {sha256:digest(JSON.stringify(files)),fileCount:files.length,files}
}
function sourceIdentity(repo) {
  // Product build inputs only: never inspect databases, user settings, .env,
  // analysis artifacts, caches or compiled output.
  const roots=['codex-rs','workbench/web/src','workbench/web/public','workbench/web/index.html','workbench/web/package.json','workbench/web/package-lock.json','workbench/web/tsconfig.json','workbench/web/vite.config.ts','workbench/browser/src','workbench/browser/package.json','workbench/browser/package-lock.json','workbench/browser/tsconfig.json','workbench/desktop/src','workbench/desktop/scripts','workbench/desktop/assets','workbench/desktop/package.json','workbench/desktop/package-lock.json','workbench/computer-use/src','workbench/computer-use/build.sh','workbench/scripts','workbench/upstream.lock','workbench/licenses']
  const git=args=>execFileSync('git',args,{cwd:repo,encoding:'utf8',maxBuffer:16*1024*1024})
  const inputs=git(['ls-files','-z','--cached','--others','--exclude-standard','--',...roots]).split('\0').filter(Boolean).filter(file=>!file.split('/').some(part=>part==='.env'||part.startsWith('.env.'))).filter(file=>!file.startsWith('codex-rs/')||/(^|\/)src\//.test(file)||/(^|\/)(Cargo\.(toml|lock)|build\.rs|rust-toolchain\.toml)$/.test(file))
  const files=[...new Set(inputs)].sort().map(file=>({path:file,sha256:fs.existsSync(path.join(repo,file))?hashFile(path.join(repo,file)):null}))
  const revision=git(['rev-parse','HEAD']).trim()
  return {revision,dirty:git(['status','--porcelain','--untracked-files=normal','--',...roots]).length>0,sha256:digest(JSON.stringify(files)),fileCount:files.length}
}
function referenceIdentity(file) {
  if(!file)return null
  const raw=JSON.parse(fs.readFileSync(file,'utf8'))
  if(typeof raw.version!=='string'||!/^\d+[\w.-]*$/.test(raw.version)||typeof raw.asarSha256!=='string'||!/^[a-f0-9]{64}$/.test(raw.asarSha256))throw Error('Invalid reference version/ASAR SHA-256')
  const reference={version:raw.version,asarSha256:raw.asarSha256}
  if(raw.build!==undefined){if(typeof raw.build!=='string'||!/^\d+$/.test(raw.build))throw Error('Invalid reference build');reference.build=raw.build}
  if(raw.nativeHelperSha256!==undefined){if(typeof raw.nativeHelperSha256!=='string'||!/^[a-f0-9]{64}$/.test(raw.nativeHelperSha256))throw Error('Invalid reference native helper SHA-256');reference.nativeHelperSha256=raw.nativeHelperSha256}
  return reference
}
function artifactIdentity(runtime,appAsar) {
  const jsHost=path.join(runtime,'codex-workbench-js-host')
  const browserDist=path.join(runtime,'browser/dist'),browserLock=path.join(runtime,'browser/package-lock.json'),runtimeConfig=path.join(runtime,'runtime.json')
  return {web:hashTree(path.join(runtime,'web')),webIndexSha256:hashFile(path.join(runtime,'web/index.html')),kernelSha256:hashFile(path.join(runtime,'codex-workbench')),...(fs.existsSync(jsHost)?{jsHostSha256:hashFile(jsHost)}:{}),...(fs.existsSync(browserDist)?{browser:hashTree(browserDist)}:{}),...(fs.existsSync(browserLock)?{browserLockSha256:hashFile(browserLock)}:{}),...(fs.existsSync(runtimeConfig)?{runtimeConfigSha256:hashFile(runtimeConfig),runtime:hashTree(runtime,{internalLinks:true,exclude:[MANIFEST]})}:{}),helperSha256:hashFile(path.join(runtime,'computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use')),desktopAsarSha256:hashFile(appAsar)}
}
function createBuildManifest({runtime,appAsar,source,reference=null,version,profile,builtAt=new Date().toISOString(),signing,compilation}) {
  const identity={schemaVersion:1,version,profile,builtAt,source,reference,...(signing?{signing}:{}),...(compilation?{compilation}:{}),artifacts:artifactIdentity(runtime,appAsar)}
  return {...identity,buildId:digest(JSON.stringify(identity))}
}
function readBuildIdentity(runtime,appAsar,packaged) {
  if(!packaged)return {verification:'development'}
  try {
    const manifest=JSON.parse(fs.readFileSync(path.join(runtime,MANIFEST),'utf8'))
    const {buildId,...identity}=manifest
    if(manifest.schemaVersion!==1||buildId!==digest(JSON.stringify(identity)))return {verification:'mismatch',reason:'manifest'}
    const actual=artifactIdentity(runtime,appAsar)
    const mismatches=[...new Set([...Object.keys(actual),...Object.keys(manifest.artifacts||{})])].filter(key=>JSON.stringify(actual[key])!==JSON.stringify(manifest.artifacts?.[key]))
    if(mismatches.length)return {verification:'mismatch',reason:mismatches.join(',')}
    return {...manifest,verification:'verified'}
  }catch{return {verification:'unavailable',reason:'build manifest or packaged artifact missing/unreadable'}}
}
module.exports={MANIFEST,hashFile,hashTree,sourceIdentity,referenceIdentity,createBuildManifest,readBuildIdentity}
