// Exact local PDF dependencies and an external symlink boundary in dev/production.
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict'),{randomUUID}=require('node:crypto')
;(async()=>{
 const root=path.resolve(__dirname,'..'),{createServer,preview}=await import('vite'),temporary=fs.mkdtempSync(path.join(os.tmpdir(),'pdf-resource-boundary-'))
 const marker='SYNTHETIC_PDF_EXTERNAL_'+randomUUID(),outside=path.join(temporary,'outside.txt'),name='external-fixture-'+randomUUID()+'.pfb',link=path.join(root,'node_modules/pdfjs-dist/standard_fonts',name)
 let dev,production,linked=false
 try{
  fs.writeFileSync(outside,marker);fs.symlinkSync(outside,link);linked=true
  dev=await createServer({root,server:{host:'127.0.0.1',port:0},logLevel:'error'});await dev.listen()
  production=await preview({root,preview:{host:'127.0.0.1',port:0},logLevel:'error'})
  const samples=['cmaps/Adobe-GB1-UCS2.bcmap','standard_fonts/LiberationSans-Regular.ttf','wasm/openjpeg.wasm']
  for(const server of [dev,production]){
   const port=server.httpServer.address().port
   for(const name of samples){const response=await fetch(`http://127.0.0.1:${port}/pdf-assets/${name}`);assert.equal(response.status,200);assert.deepEqual(Buffer.from(await response.arrayBuffer()),fs.readFileSync(path.join(root,'node_modules/pdfjs-dist',name)));if(name.endsWith('.wasm'))assert.match(response.headers.get('content-type'),/application\/wasm/)}
   const denied=await fetch(`http://127.0.0.1:${port}/pdf-assets/standard_fonts/${name}`,{headers:{accept:'application/octet-stream'}})
   assert.equal(denied.status,server===dev?403:404);assert.equal((await denied.text()).includes(marker),false)
  }
  console.log('PASS: dev/production serve exact CMap/font/WASM bytes; external marker symlink gets dev403/prod404 without leaking bytes')
 }finally{await dev?.close();await new Promise(r=>production?production.httpServer.close(r):r());if(linked)fs.unlinkSync(link);fs.rmSync(temporary,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
