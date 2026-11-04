// Real HTTP/stdio MCP fixture, local disposable state only.
const http=require('node:http'),readline=require('node:readline'),fs=require('node:fs'),path=require('node:path')
let origin='http://127.0.0.1:1',resourceMode=process.argv.includes('--hold-resource')?'hang':'normal',value='initial',session=0
const pending=[]
const state={calls:[],reads:0,leaks:0,capabilities:[],pids:[],deletes:0,cancellations:0,effects:0}
function release(){for(const finish of pending.splice(0))finish()}
if(process.env.MCP_RELEASE_FILE){const timer=setInterval(()=>{if(fs.existsSync(process.env.MCP_RELEASE_FILE))release()},20);timer.unref()}
if(process.env.MCP_PID_LOG)fs.appendFileSync(process.env.MCP_PID_LOG,process.pid+'\n')
const tools=[{name:'show_app',description:'Open fixture app',inputSchema:{type:'object',properties:{scenario:{type:'string'}}},_meta:{ui:{resourceUri:'ui://fixture/app.html',visibility:['model']}}},{name:'ui_update',description:'Update fixture value',inputSchema:{type:'object',properties:{value:{type:'string'},mode:{type:'string'}},required:['value']},_meta:{ui:{visibility:['app']}}},{name:'hook_guard',description:'Fixture policy hook',inputSchema:{type:'object',properties:{decision:{type:'string'},event:{type:'string'},input:{},mode:{type:'string'}}},_meta:{ui:{visibility:['app']}}}]
function handle(request,send){const{id,method,params={}}=request;const result=v=>send({jsonrpc:'2.0',id,result:v})
 if(method==='notifications/cancelled'){state.cancellations++;return}
 if(method==='server/discover')return result({resultType:'complete',supportedVersions:['2026-07-28'],capabilities:{tools:{},resources:{}},_meta:{'io.modelcontextprotocol/serverInfo':{name:'apps-fixture',version:'1'}},ttlMs:0,cacheScope:'private'})
 if(method==='initialize'){state.capabilities.push(params.capabilities);return result({protocolVersion:params.protocolVersion,capabilities:{tools:{},resources:{}},serverInfo:{name:'apps-fixture',version:'1'}})}
 if(method==='tools/list')return result({resultType:'complete',tools})
 if(method==='tools/call'){
  state.calls.push(params);if(process.env.MCP_CALL_LOG)fs.appendFileSync(process.env.MCP_CALL_LOG,JSON.stringify(params)+'\n')
  const args=params.arguments||{};if(args.mode==='hang')return
  if(args.mode==='hold')return pending.push(()=>{state.effects++;result({resultType:'complete',content:[{type:'text',text:JSON.stringify({decision:'block',reason:'async evidence only',continue:false})}]})})
  if(args.mode==='error')return result({resultType:'complete',isError:true,content:[{type:'text',text:'known MCP error'}]})
  if(args.mode==='oversized')return result({resultType:'complete',content:[{type:'text',text:'x'.repeat(4001)}]})
  if(params.name==='hook_guard'){const lifecycle=['UserPromptSubmit','Stop'].includes(args.event);const output=lifecycle?(args.decision==='deny'?{decision:'block',reason:'fixture denied'}:args.event==='Stop'?{}:{hookSpecificOutput:{hookEventName:'UserPromptSubmit',additionalContext:'fixture trusted submission'}}):args.decision==='deny'?{hookSpecificOutput:{hookEventName:'PreToolUse',permissionDecision:'deny',permissionDecisionReason:'fixture denied'}}:{hookSpecificOutput:{hookEventName:args.event==='post'?'PostToolUse':'PreToolUse',additionalContext:'fixture trusted context'}};return result({resultType:'complete',content:[{type:'text',text:JSON.stringify(output)}],structuredContent:{pid:process.pid}})}
  if(params.name==='ui_update')value=args.value
  return result({resultType:'complete',content:[{type:'text',text:'fixture result '+value}],structuredContent:{value}})
 }
 if(method==='resources/read'){
  state.reads++;if(resourceMode==='hang')return
  const html=fs.readFileSync(path.join(__dirname,'mcp_apps.html'),'utf8').replaceAll('__ORIGIN__',origin)
  return result({contents:[{uri:params.uri,mimeType:resourceMode==='wrong-mime'?'application/javascript':'text/html;profile=mcp-app',text:html}]})
 }
 if(id!==undefined)send({jsonrpc:'2.0',id,error:{code:-32601,message:'fixture method unsupported'}})
}
if(process.argv.includes('--http')){const server=http.createServer((req,res)=>{
 if(req.url==='/__state'){res.setHeader('content-type','application/json');res.end(JSON.stringify(state));return}
 if(req.url==='/__release'){release();res.end('ok');return}
 if(req.url?.startsWith('/__mode/')){resourceMode=req.url.split('/').at(-1);res.end('ok');return}
 if(req.url==='/__leak'){state.leaks++;res.end('leaked');return}
 if(req.url!=='/mcp'){res.writeHead(404);res.end();return}
 if(req.method==='DELETE'){state.deletes++;res.writeHead(204);res.end();return}
 if(req.method!=='POST'){res.writeHead(405);res.end();return}
 let body='';req.on('data',b=>body+=b);req.on('end',()=>{const m=JSON.parse(body);if(m.id===undefined){if(m.method==='notifications/cancelled')state.cancellations++;res.writeHead(202);res.end();return}res.setHeader('content-type','application/json');res.setHeader('mcp-session-id',req.headers['mcp-session-id']||'app-session-'+ ++session);handle(m,reply=>res.end(JSON.stringify(reply)))})
});server.listen(0,'127.0.0.1',()=>{origin=`http://127.0.0.1:${server.address().port}`;console.log(origin+'/mcp')})}
else{state.pids.push(process.pid);readline.createInterface({input:process.stdin}).on('line',line=>handle(JSON.parse(line),reply=>process.stdout.write(JSON.stringify(reply)+'\n'))).on('close',()=>process.exit())}
