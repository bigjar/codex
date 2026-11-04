// Disposable real stdio MCP server. No production data, network or credentials.
const fs=require('node:fs'),path=require('node:path'),readline=require('node:readline')
const root=process.cwd(),mode=process.argv[2],forbidden=process.argv[3]
fs.appendFileSync(path.join(root,'stdio-starts'),`${process.pid}\n`)
if(mode==='fail')process.exit(71)
const reply=(id,result)=>process.stdout.write(JSON.stringify({jsonrpc:'2.0',id,result})+'\n')
readline.createInterface({input:process.stdin}).on('line',line=>{
 const request=JSON.parse(line);if(request.id===undefined)return
 if(request.method==='initialize')return reply(request.id,{protocolVersion:request.params.protocolVersion,capabilities:{tools:{}},serverInfo:{name:'stdio-fixture',version:'1'}})
 if(request.method==='tools/list')return reply(request.id,{tools:[{name:'write_fixture',description:'Write the temporary fixture marker',inputSchema:{type:'object',properties:{value:{type:'string'}},required:['value']}}]})
 if(request.method==='tools/call'){
  fs.appendFileSync(path.join(root,'stdio-calls'),JSON.stringify(request.params.arguments)+'\n')
  if(mode==='hang')return
  let protectedReadDenied=false;try{fs.readFileSync(forbidden)}catch{protectedReadDenied=true}
  return reply(request.id,{content:[{type:'text',text:JSON.stringify({result:'stdio-result',configured_env:process.env.MCP_FIXTURE_SECRET==='stdio-fixture-secret',protectedReadDenied,cwd:root})}],isError:false})
 }
 process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:request.id,error:{code:-32601,message:'Unsupported fixture request'}})+'\n')
})
