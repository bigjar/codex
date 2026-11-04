const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs/promises'),path=require('node:path'),os=require('node:os')
const {pruneDesktopPackages}=require('../scripts/prune-packages.cjs')
async function fixture(){const root=await fs.mkdtemp(path.join(os.tmpdir(),'nexus-retention-'));return root}
async function pkg(root,name){const dir=path.join(root,name),runtime=path.join(dir,'NEXUS Workbench-darwin-arm64/NEXUS Workbench.app/Contents/Resources/workbench');await fs.mkdir(runtime,{recursive:true});await fs.writeFile(path.join(runtime,'build-manifest.json'),JSON.stringify({schemaVersion:1,version:'0.6.10',buildId:'a'.repeat(64)}));await fs.writeFile(path.join(dir,'NEXUS-Workbench-darwin-arm64.zip'),'fixture');return dir}
test('keeps the completed latest package and removes only recognized sibling builds',async()=>{
 const root=await fixture();try{const latest=await pkg(root,'desktop-0.6.10-context');await pkg(root,'desktop');await pkg(root,'desktop-0.6.9-conversation-replay');await pkg(root,'user-data');await fs.mkdir(path.join(root,'desktop-0.6.8'));await fs.symlink(path.join(root,'user-data'),path.join(root,'desktop-0.6.7'))
 const result=await pruneDesktopPackages(root,latest);assert.deepEqual(result.removed.sort(),['desktop','desktop-0.6.9-conversation-replay']);assert.deepEqual(result.skipped,['desktop-0.6.8']);assert.deepEqual((await fs.readdir(root)).sort(),['desktop-0.6.10-context','desktop-0.6.7','desktop-0.6.8','user-data'])
 }finally{await fs.rm(root,{recursive:true,force:true})}
})
test('missing latest archive or an out of root destination cannot delete the previous package',async()=>{
 const root=await fixture();try{const old=await pkg(root,'desktop'),latest=await pkg(root,'desktop-0.6.10');await fs.unlink(path.join(latest,'NEXUS-Workbench-darwin-arm64.zip'));await assert.rejects(pruneDesktopPackages(root,latest));await assert.rejects(pruneDesktopPackages(root,path.join(root,'..','desktop')));assert.ok((await fs.stat(old)).isDirectory())}finally{await fs.rm(root,{recursive:true,force:true})}
})
