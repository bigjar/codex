#!/usr/bin/env node
// Produce a headless runtime bundle from the package.sh output. Never package
// its data directory, local credentials, repository or Electron application.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto'),os=require('node:os'),{execFileSync}=require('node:child_process')
function packageRuntime(source,output){
 source=fs.realpathSync(source);if(!fs.statSync(source).isDirectory())throw Error('Expected an unpacked package.sh directory')
 const version=JSON.parse(fs.readFileSync(path.resolve(__dirname,'../web/package.json'),'utf8')).version,build=JSON.parse(execFileSync(path.join(source,'codex-workbench'),['--build-info'],{encoding:'utf8',timeout:15000,maxBuffer:16000}))
 if(build.version!==version||build.app_server!==true||build.engine!=='app-server')throw Error('Runtime version or official app-server feature does not match this workspace')
 const platform=process.platform==='darwin'?'darwin':process.platform==='linux'?'linux':null,arch=os.arch()==='x64'?'x86_64':os.arch()==='arm64'?'arm64':null
 if(!platform||!arch)throw Error('A matching POSIX runtime package is required; cross packaging is not supported')
 const temporary=fs.mkdtempSync(path.join(os.tmpdir(),'nexus-remote-package-')),root=path.join(temporary,'runtime'),files={},seen=new Set();let total=0
 const copy=(relative,stack=new Set())=>{
  if(relative.length>1000||/[\x00-\x1f\x7f\\]/.test(relative))throw Error('Unsupported package path')
  const input=path.join(source,relative),real=fs.realpathSync(input);if(real!==source&&!real.startsWith(source+path.sep))throw Error('Package link escapes its source directory')
  const stat=fs.statSync(real),target=path.join(root,relative)
  if(stat.isDirectory()){if(stack.has(real))throw Error('Cyclic package link');const next=new Set(stack).add(real);fs.mkdirSync(target,{recursive:true,mode:0o755});for(const name of fs.readdirSync(real).sort())copy(path.join(relative,name),next)}
  else{if(!stat.isFile()||stat.mode&0o7000||seen.has(relative)||seen.size>=80000)throw Error('Unsupported or excessive package file');seen.add(relative);total+=stat.size;if(total>3*1024**3)throw Error('Package exceeds 3GiB');fs.mkdirSync(path.dirname(target),{recursive:true});fs.copyFileSync(real,target);const executable=!!(stat.mode&0o111);fs.chmodSync(target,executable?0o755:0o644);files[relative.split(path.sep).join('/')]={sha256:crypto.createHash('sha256').update(fs.readFileSync(target)).digest('hex'),size:stat.size,executable}}
 }
 try{
  fs.mkdirSync(root)
  for(const entry of ['codex-workbench','codex-workbench-js-host','web','browser','computer-use','LICENSE','NOTICE','licenses','README.md','upstream.lock'])if(fs.existsSync(path.join(source,entry)))copy(entry)
  if(!files['codex-workbench']?.executable||!files['web/index.html'])throw Error('Runtime binary and web/index.html are required')
  const manifest={schema:1,version,platform,arch,protocol:1,build,files:Object.fromEntries(Object.entries(files).sort(([a],[b])=>a.localeCompare(b)))}
  fs.writeFileSync(path.join(root,'manifest.json'),JSON.stringify(manifest,null,2)+'\n',{mode:0o644})
  output=path.resolve(output||`${source}-remote.tar.gz`);const staged=output+'.'+crypto.randomUUID()+'.tmp';try{execFileSync('/usr/bin/tar',['-czf',staged,'-C',temporary,'runtime'],{stdio:'pipe',timeout:120000,env:{...process.env,COPYFILE_DISABLE:'1'}});if(fs.statSync(staged).size>1024**3)throw Error('Compressed package exceeds 1GiB');fs.renameSync(staged,output)}finally{fs.rmSync(staged,{force:true})}
  return {path:output,sha256:crypto.createHash('sha256').update(fs.readFileSync(output)).digest('hex'),version,platform,arch,files:seen.size}
 }finally{fs.rmSync(temporary,{recursive:true,force:true})}
}
module.exports={packageRuntime}
if(require.main===module){try{if(!process.argv[2])throw Error('Usage: node remote-package.cjs <package.sh directory> [output.tar.gz]');console.log(JSON.stringify(packageRuntime(process.argv[2],process.argv[3]),null,2))}catch(error){console.error(error.message);process.exitCode=1}}
