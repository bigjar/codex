// Only recognized desktop build outputs directly inside workbench/dist belong here.
const fs=require('node:fs/promises'),path=require('node:path')
const packageName=/^desktop(?:-\d+\.\d+\.\d+(?:-[a-z0-9-]+)?)?$/
async function packageIdentity(directory){
 const app=path.join(directory,'NEXUS Workbench-darwin-arm64/NEXUS Workbench.app')
 const manifest=path.join(app,'Contents/Resources/workbench/build-manifest.json')
 for(const part of ['NEXUS Workbench-darwin-arm64','NEXUS Workbench-darwin-arm64/NEXUS Workbench.app','NEXUS Workbench-darwin-arm64/NEXUS Workbench.app/Contents','NEXUS Workbench-darwin-arm64/NEXUS Workbench.app/Contents/Resources','NEXUS Workbench-darwin-arm64/NEXUS Workbench.app/Contents/Resources/workbench'])if(!(await fs.lstat(path.join(directory,part))).isDirectory())throw Error('Not a desktop package directory')
 if(!(await fs.lstat(manifest)).isFile())throw Error('Not a package manifest')
 const identity=JSON.parse(await fs.readFile(manifest,'utf8'))
 if(identity.schemaVersion!==1||!/^[a-f0-9]{64}$/.test(identity.buildId)||!/^\d+\.\d+\.\d+$/.test(identity.version))throw Error('Unrecognized desktop manifest')
 return identity
}
async function pruneDesktopPackages(dist,latest){
 dist=path.resolve(dist);latest=path.resolve(latest)
 if(path.dirname(latest)!==dist||!packageName.test(path.basename(latest))||!(await fs.lstat(latest)).isDirectory())throw Error('Latest package must be a direct desktop output in dist')
 await packageIdentity(latest)
 if(!(await fs.lstat(path.join(latest,'NEXUS-Workbench-darwin-arm64.zip'))).isFile())throw Error('Latest package archive is missing')
 const removed=[],skipped=[]
 for(const entry of await fs.readdir(dist,{withFileTypes:true})){
  const candidate=path.join(dist,entry.name)
  if(candidate===latest||!entry.isDirectory()||!packageName.test(entry.name))continue
  try{await packageIdentity(candidate)}catch{skipped.push(entry.name);continue}
  await fs.rm(candidate,{recursive:true});removed.push(entry.name)
 }
 return {latest,removed,skipped}
}
module.exports={pruneDesktopPackages}
