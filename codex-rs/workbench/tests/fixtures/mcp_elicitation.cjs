// Local-only real MCP fixture shared by transport and browser tests.
const http=require('node:http'),readline=require('node:readline'),fs=require('node:fs')
const schema={type:'object',properties:{name:{type:'string',title:'姓名',minLength:2},count:{type:'integer',title:'数量',minimum:0,maximum:10},confirm:{type:'boolean',title:'确认'},tags:{type:'array',title:'标签',items:{anyOf:[{const:'a',title:'选项 A'},{const:'b',title:'选项 B'}]},minItems:1}},required:['name','count','confirm']}
const state={calls:[],replies:[],capabilities:[],deletes:0},pending=new Map();let serial=0
function handle(request,send,session){
 const {id,method,params={}}=request
 const complete=value=>send({jsonrpc:'2.0',id,result:value})
 if(method==='server/discover')return complete({resultType:'complete',supportedVersions:['2026-07-28'],capabilities:{tools:{}},_meta:{'io.modelcontextprotocol/serverInfo':{name:'form-fixture',version:'1'}},ttlMs:0,cacheScope:'private'})
 if(method==='initialize'){state.capabilities.push(params.capabilities);return complete({protocolVersion:params.protocolVersion,capabilities:{tools:{}},serverInfo:{name:'form-fixture',version:'1'}})}
 if(method==='tools/list')return complete({resultType:'complete',tools:[{name:'form_fixture',description:'Ask for bounded fixture information',inputSchema:{type:'object',properties:{scenario:{type:'string'}},required:['scenario']}}]})
 if(method==='tools/call'){
  state.calls.push(params)
  const result=reply=>({resultType:'complete',content:[{type:'text',text:JSON.stringify(reply)}],isError:false})
  if(params.inputResponses){state.replies.push(params.inputResponses.form);return complete(result(params.inputResponses.form))}
  const scenario=params.arguments?.scenario||'form'
  const form=scenario==='url'?{mode:'url',message:'打开本地服务页面后确认',url:'https://example.invalid/fixture',elicitationId:'url-fixture'}:{mode:'form',message:'请填写 MCP 测试信息',requestedSchema:scenario==='invalid'?{type:'object',properties:{nested:{type:'object'}}}:schema}
  if(scenario.startsWith('modern'))return complete({resultType:'input_required',inputRequests:{form:{method:'elicitation/create',params:form}},requestState:'one-use-fixture-state'})
  pending.set(session,{complete,send,id,result})
  return send({jsonrpc:'2.0',id:'form',method:'elicitation/create',params:form},false)
 }
 if(!method&&id==='form'){
  state.replies.push(request.result);const call=pending.get(session);pending.delete(session)
  if(call)call.complete(call.result(request.result));return
 }
 if(id!==undefined)send({jsonrpc:'2.0',id,error:{code:-32601,message:'Unsupported fixture request'}})
}
if(process.argv.includes('--http')){
 const server=http.createServer((req,res)=>{
  if(req.url==='/__state'){res.setHeader('content-type','application/json');res.end(JSON.stringify(state));return}
  if(req.url==='/__cancel'){for(const call of pending.values()){call.send({jsonrpc:'2.0',method:'notifications/cancelled',params:{requestId:'form',reason:'fixture cancelled'}},false);setTimeout(()=>call.complete(call.result({action:'cancel'})),100)}res.end('cancelled');return}
  if(req.url!=='/mcp'){res.writeHead(404);res.end();return}
  if(req.method==='DELETE'){state.deletes++;res.writeHead(204);res.end();return}
  if(req.method!=='POST'){res.writeHead(405);res.end();return}
  let body='';req.on('data',b=>body+=b);req.on('end',()=>{
   const request=JSON.parse(body),session=req.headers['mcp-session-id']||`fixture-${++serial}`
   const stream=request.method==='tools/call'&&!request.params.inputResponses&&request.params.arguments.scenario!=='modern'
   if(request.id===undefined||request.method===undefined){handle(request,()=>{},session);res.writeHead(202);res.end();return}
   if(request.params?.inputResponses&&request.params.arguments?.scenario==='modern-failure'){state.calls.push(request.params);res.writeHead(404);res.end();return}
   res.setHeader('mcp-session-id',session);res.setHeader('content-type',stream?'text/event-stream':'application/json')
   handle(request,(message,final=true)=>{if(res.destroyed)return;if(stream){res.write(`data: ${JSON.stringify(message)}\n\n`);if(final)res.end()}else res.end(JSON.stringify(message))},session)
  })
 });server.listen(0,'127.0.0.1',()=>console.log(`http://127.0.0.1:${server.address().port}/mcp`))
}else{
 if(process.env.FIXTURE_PID)fs.writeFileSync(process.env.FIXTURE_PID,String(process.pid))
 readline.createInterface({input:process.stdin}).on('line',line=>handle(JSON.parse(line),message=>process.stdout.write(JSON.stringify(message)+'\n'),'stdio')).on('close',()=>process.exit())
}
