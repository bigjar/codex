// A successful build binds the selected source inputs to the actual build outputs.
// This prevents packaging an old development binary against a newer source tree.
const fs=require('node:fs'),path=require('node:path')
const {sourceIdentity,hashFile,hashTree}=require('./build-identity.cjs')
function buildInputs(repo,binary){
 const nodeWorker=path.join(repo,'codex-rs/workbench/src/node_repl_worker.cjs')
 const workbench=path.join(repo,'workbench'),js=path.join(path.dirname(binary),'codex-workbench-js-host'),helper=path.join(workbench,'computer-use/bin/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use')
 return {...(fs.existsSync(nodeWorker)?{nodeReplWorkerSha256:hashFile(nodeWorker)}:{}),kernelSha256:hashFile(binary),web:hashTree(path.join(workbench,'web/dist')),browser:hashTree(path.join(workbench,'browser/dist')),...(fs.existsSync(js)?{jsHostSha256:hashFile(js)}:{}),...(fs.existsSync(helper)?{helperSha256:hashFile(helper)}:{})}
}
const receiptPath=binary=>path.join(path.dirname(binary),'build-receipt.json')
function writeBuildReceipt(repo,binary,profile,before,build=null){
 const source=sourceIdentity(repo)
 if(JSON.stringify(source)!==JSON.stringify(before))throw Error('Product sources changed during build; rebuild before packaging')
 const artifacts=buildInputs(repo,binary)
 if(build && Boolean(artifacts.jsHostSha256)!==(build.bundled_js_host===true))throw Error('Bundled JS host artifact does not match kernel build features')
 if(build?.node_repl===true && build.node_repl_worker_sha256!==artifacts.nodeReplWorkerSha256)throw Error('Embedded Node worker does not match successful build source')
 const receipt={schemaVersion:1,profile,build,builtAt:new Date().toISOString(),source,artifacts}
 const target=receiptPath(binary),temporary=target+'.'+require('node:crypto').randomUUID()+'.tmp';try{fs.writeFileSync(temporary,JSON.stringify(receipt,null,2)+'\n',{mode:0o600,flag:'wx'});fs.renameSync(temporary,target)}finally{fs.rmSync(temporary,{force:true})}return receipt
}
function verifyBuildReceipt(repo,binary,profile){
 const receipt=JSON.parse(fs.readFileSync(receiptPath(binary),'utf8'))
 if(receipt.schemaVersion!==1||receipt.profile!==profile||JSON.stringify(receipt.source)!==JSON.stringify(sourceIdentity(repo))||JSON.stringify(receipt.artifacts)!==JSON.stringify(buildInputs(repo,binary)))throw Error('Build outputs or sources do not match the successful build receipt; run build.sh again')
 return receipt
}
module.exports={buildInputs,writeBuildReceipt,verifyBuildReceipt}
