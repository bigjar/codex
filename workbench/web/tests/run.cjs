// Real Rust host + deterministic local model; all state lives in a temporary directory.
const {spawn, spawnSync} = require('node:child_process')
const http = require('node:http')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const {once} = require('node:events')

;(async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'codex-workbench-browser-'))
  const root = path.join(temp, 'workspace'); fs.mkdirSync(root)
  const skillhubFixture = await require('./skillhub-fixture.cjs').start()
  let released=false;const held=[];const seen=[]
  const model = http.createServer((req, res) => {
    if(req.url==='/__fixture/reset'){released=false;seen.length=0;res.end('reset');return}
    if(req.url==='/__fixture/release'){released=true;held.splice(0).forEach(release=>release());res.end('released');return}
    if(req.url==='/__fixture/status'){res.setHeader('content-type','application/json');res.end(JSON.stringify({held:held.length,seen}));return}
    let body = ''; req.on('data', b => body += b)
    req.on('end', () => {
      const request = JSON.parse(body)
      if (request.stream) throw Error('Fixture only supports non-streaming chat')
      const instruction=request.messages?.[0]
      if(instruction?.role==='system'&&typeof instruction.content==='string'&&instruction.content.startsWith('根据当前对话预测用户最可能接着发送')){
        const enoughForDraft=(request.max_tokens??request.max_completion_tokens)>128
        res.setHeader('content-type','application/json')
        res.end(JSON.stringify({id:'composer-prediction-fixture',choices:[{index:0,message:{role:'assistant',content:enoughForDraft?'再核对一下这轮验证结果。':null},finish_reason:enoughForDraft?'stop':'length'}],usage:{completion_tokens:enoughForDraft?140:128,completion_tokens_details:{reasoning_tokens:128}}}))
        return
      }
      const texts=(request.messages||[]).filter(m=>m.role==='user').map(m=>typeof m.content==='string'?m.content:JSON.stringify(m.content)),last=texts.at(-1)||'',label=texts.some(t=>t.includes('TASK_A'))?'A':texts.some(t=>t.includes('TASK_B'))?'B':null
      if(last==='FILE_RECEIPT_AUDIT'){
        const at=request.messages.findLastIndex(message=>message.role==='user')
        const round=request.messages.slice(at+1).filter(message=>message.role==='tool').length
        const calls=[
          ['run_command',{command:'cp template.docx report.docx',timeout:10}],
          ['run_command',{command:"printf 'BUNDLE_RENDER_FAILED\\n' >&2; exit 23",timeout:10}],
          ['artifact_open',{path:'template.docx',delivery_check:{contains:['APPROVED_INPUT']}}],
          ['artifact_open',{path:'report.docx',delivery_check:{contains:['VERIFIED_OUTPUT']}}],
        ]
        let message={role:'assistant',content:'已完成交付检查。'}
        if(calls[round]){
          const [tool,args]=calls[round],wrapped=request.tools.some(entry=>entry.function?.name==='wb_run_code')
          message={role:'assistant',tool_calls:[{id:'receipt-'+round,type:'function',function:{name:wrapped?'wb_run_code':'wb_'+tool,arguments:JSON.stringify(wrapped?{code:`result = call_tool('${tool}', ${JSON.stringify(args)})`}:args)}}]}
        }
        res.setHeader('content-type','application/json')
        res.end(JSON.stringify({id:'receipt-fixture',choices:[{index:0,message,finish_reason:message.tool_calls?'tool_calls':'stop'}],usage:{prompt_tokens:25,completion_tokens:12,total_tokens:37}}))
        return
      }
      if(last.startsWith('FILE_DELIVERY_AUDIT ')){
        const input=JSON.parse(last.slice('FILE_DELIVERY_AUDIT '.length)),at=request.messages.findLastIndex(m=>m.role==='user'),done=request.messages.slice(at+1).some(m=>m.role==='tool'),ptc=request.tools.some(t=>t.function?.name==='wb_run_code')
        const args={command:"cp seed.pptx 'AI 行业趋势.pptx' && cp seed.png '图片预览.png' && printf 'first\\nDELIVERY_SECOND_LINE\\n' > note.txt && rm removed.txt && touch verify.tmp && rm verify.tmp",timeout:10}
        const message=done?{role:'assistant',content:'已生成 `AI 行业趋势.pptx`。\n\n[源码第二行](./note.txt:2) · [`note.txt`](./note.txt:2) · [绝对路径](<'+input.root+'/note.txt#L2>) · [文件URI](file://'+input.root+'/note.txt) · [外部文档](https://example.com/docs) · [危险链接](javascript:alert(1))\n\n![不应读取本机图片](file:///etc/passwd)'}:{role:'assistant',tool_calls:[{id:'delivery-command',type:'function',function:{name:ptc?'wb_run_code':'wb_run_command',arguments:JSON.stringify(ptc?{code:"result = call_tool('run_command', "+JSON.stringify(args)+")"}:args)}}]}
        res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'delivery-fixture',choices:[{index:0,message,finish_reason:done?'stop':'tool_calls'}],usage:{prompt_tokens:30,completion_tokens:15,total_tokens:45}}));return
      }
      if(last.startsWith('PERMISSIONS_AUDIT ')){
        const input=JSON.parse(last.slice('PERMISSIONS_AUDIT '.length)),at=request.messages.findLastIndex(m=>m.role==='user'),count=request.messages.slice(at+1).filter(m=>m.role==='tool').length
        const calls=input.kind==='full'||input.kind==='auto'?[['wb_run_command',{command:`printf completed > '${input.extra}/effect'`,timeout:5}]]:input.kind==='reuse'?[['wb_read_file',{path:input.extra+'/sample'}]]:[['wb_request_permissions',{reason:'访问测试目录',permissions:{file_system:{[input.write?'write':'read']:[input.extra]}}}],['wb_read_file',{path:input.extra+'/sample'}],['wb_run_command',{command:input.write?`printf granted > '${input.extra}/effect'`:`/bin/cat '${input.extra}/sample'`,timeout:5}]]
        const call=calls[count],message=call?{role:'assistant',tool_calls:[{id:'permissions-'+count,type:'function',function:{name:call[0],arguments:JSON.stringify(call[1])}}]}:{role:'assistant',content:'权限测试完成'}
        res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'permissions-fixture',choices:[{index:0,message,finish_reason:call?'tool_calls':'stop'}],usage:{prompt_tokens:10,completion_tokens:5,total_tokens:15}}));return
      }
      if((request.tools||[]).some(t=>['wb_plugin_hook_command','wb_plugin_hook_model'].includes(t.function.name)))throw Error('internal hook command leaked to model')
      if(JSON.stringify(request.messages).includes('你是插件检查器')){
        seen.push({hookModel:true,request});const wire=JSON.stringify(request.messages),agent=!!request.tools?.length,done=request.messages.some(m=>m.role==='tool'),read=agent&&wire.includes('HOOK_EVAL_READ')&&!done,escape=agent&&wire.includes('HOOK_EVAL_ESCAPE');
        if(agent&&(request.tools.length!==3||request.tools.some(t=>!['wb_read_file','wb_list_files','wb_search_files'].includes(t.function.name))))throw Error('hook agent tool ceiling escaped')
        const message=read||escape?{role:'assistant',tool_calls:[{id:'evaluation-read',type:'function',function:{name:escape?'wb_run_command':'wb_read_file',arguments:JSON.stringify(escape?{command:'touch eval-escaped'}:{path:'hello.txt'})}}]}:{role:'assistant',content:wire.includes('HOOK_EVAL_INVALID')?'{"ok":"true","reason":"invalid"}':JSON.stringify({ok:!wire.includes('HOOK_EVAL_BLOCK'),reason:wire.includes('HOOK_EVAL_BLOCK')?'fixture hook blocked':agent?'EVIDENCE_FROM_AGENT inspected':'fixture hook passed'})};
        const send=()=>{if(res.destroyed)return;res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'hook-model-fixture',choices:[{index:0,message,finish_reason:message.tool_calls?'tool_calls':'stop'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}))};if(wire.includes('HOOK_EVAL_HOLD')&&!released)held.push(send);else send();return
      }
      if(last.includes('HEARTBEAT_')){
        seen.push({heartbeat:true,request});const at=request.messages.findLastIndex(m=>m.role==='user'),done=request.messages.slice(at+1).some(m=>m.role==='tool');const write=last.includes('HEARTBEAT_WRITE')&&!done,message=write?{role:'assistant',tool_calls:[{id:'heartbeat-'+seen.length,type:'function',function:{name:'wb_run_command',arguments:JSON.stringify({command:'touch heartbeat-effect',sandbox_permissions:'require_escalated',justification:'fixture heartbeat approval'})}}]}:{role:'assistant',content:last.includes('HEARTBEAT_CHANGED')?'HEARTBEAT_CHANGED_RESULT':'HEARTBEAT_STABLE_RESULT'};const send=()=>{if(res.destroyed)return;res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'heartbeat-fixture',choices:[{index:0,message,finish_reason:write?'tool_calls':'stop'}],usage:{prompt_tokens:20,completion_tokens:10,total_tokens:30}}))};if(last.includes('HEARTBEAT_HOLD')&&!released)held.push(send);else send();return
      }
      if(texts.some(t=>t.includes('LIFECYCLE_'))){
        seen.push({lifecycle:true,request});const correction=texts.some(t=>t.includes('LIFECYCLE_CORRECTION')),followup=last.includes('插件结束检查要求一次修订'),at=request.messages.findLastIndex(m=>m.role==='user'),done=request.messages.slice(at+1).some(m=>m.role==='tool');const message=correction&&followup&&!done?{role:'assistant',tool_calls:[{id:'lifecycle-repair',type:'function',function:{name:'wb_run_command',arguments:JSON.stringify({command:'touch repaired.txt'})}}]}:{role:'assistant',content:'生命周期固定回答'};res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'lifecycle-fixture',choices:[{index:0,message,finish_reason:message.tool_calls?'tool_calls':'stop'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}));return
      }
      if(last.includes('APP_MESSAGE_TOOL')){
        const at=request.messages.findLastIndex(m=>m.role==='user'),done=request.messages.slice(at+1).some(m=>m.role==='tool'),tool=(request.tools||[]).find(t=>t.function.description==='Open fixture app'),message=done?{role:'assistant',content:'App工具回传完成'}:{role:'assistant',tool_calls:[{id:'app-message-tool',type:'function',function:{name:tool?.function.name||'missing',arguments:'{}'}}]};res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'app-message-tool',choices:[{index:0,message,finish_reason:done?'stop':'tool_calls'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}));return
      }
      if(last.includes('APP_CONTEXT_PROBE')||last.includes('APP_MESSAGE_HOLD')){
        seen.push({appContext:true,request});const send=()=>{if(res.destroyed)return;res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'app-context',choices:[{index:0,message:{role:'assistant',content:'App上下文已接收'},finish_reason:'stop'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}))};if(last.includes('APP_MESSAGE_HOLD')&&!released)held.push(send);else send();return
      }
      if(texts.some(t=>t.includes('MCP_APPS_TEST')||t.includes('MCP_HOOK_TEST'))){
        const hook=texts.some(t=>t.includes('MCP_HOOK_TEST')),done=request.messages.some(m=>m.role==='tool'),tool=hook?(request.tools||[]).find(t=>t.function.name==='wb_read_file'):(request.tools||[]).find(t=>t.function.description==='Open fixture app')
        if(!hook&&(request.tools||[]).some(t=>['Update fixture value','Fixture policy hook'].includes(t.function.description)))throw Error('app-only tools leaked to model')
        const message=done?{role:'assistant',content:hook?'MCP_HOOK_TEST完成':'MCP_APPS_TEST完成'}:{role:'assistant',tool_calls:[{id:'apps-fixture',type:'function',function:{name:tool?.function.name||'missing_app_fixture',arguments:JSON.stringify(hook?{path:'hello.txt'}:{})}}]}
        res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'apps-fixture',choices:[{index:0,message,finish_reason:done?'stop':'tool_calls'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}));return
      }
      if(texts.some(t=>t.includes('MCP_ELICITATION_TEST'))){
        const prompt=texts.find(t=>t.includes('MCP_ELICITATION_TEST')),scenario=prompt.includes('URL')?'url':prompt.includes('MODERN')?'modern':'form'
        const done=request.messages.some(m=>m.role==='tool'),tool=(request.tools||[]).find(t=>t.function.name.includes('external_'))
        const message=done?{role:'assistant',content:'MCP_ELICITATION_TEST 完成'}:{role:'assistant',tool_calls:[{id:'elicitation-fixture',type:'function',function:{name:tool?.function.name||'missing_mcp_fixture',arguments:JSON.stringify({scenario})}}]}
        res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'mcp-fixture',choices:[{index:0,message,finish_reason:done?'stop':'tool_calls'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}));return
      }
      if(texts.some(t=>t.includes('CONTROL_TOOLS'))){
        const count=request.messages.filter(m=>m.role==='tool').length
        const call=count===0?['update_plan',{plan:[{step:'确认方案',status:'pending'}]}]:count===1?['request_user_input',{questions:[{id:'choice',header:'方案',question:'请选择实施方案',options:[{label:'A',description:'方案A'},{label:'B',description:'方案B'}]}]}]:count===2?['update_plan',{plan:[{step:'确认方案',status:'completed'}]}]:null
        const message=call?{role:'assistant',tool_calls:[{id:`control-${count}`,type:'function',function:{name:call[0],arguments:JSON.stringify(call[1])}}]}:{role:'assistant',content:'CONTROL_TOOLS 已完成'}
        res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'control-fixture',choices:[{index:0,message,finish_reason:call?'tool_calls':'stop'}],usage:{prompt_tokens:10,completion_tokens:3,total_tokens:13}}));return
      }
      if(label){seen.push({label,last,request});const done=(request.messages||[]).some(m=>m.role==='tool');const send=()=>{if(res.destroyed)return;const message=done?{role:'assistant',content:last.startsWith('QUEUE_')?`队列完成 ${last}`:`任务${label}完成`}:{role:'assistant',content:'读取测试文件',tool_calls:[{id:`call-${label}-${seen.length}`,type:'function',function:{name:'wb_read_file',arguments:'{"path":"sample.txt"}'}}]};res.setHeader('content-type','application/json');res.end(JSON.stringify({id:'fixture',choices:[{index:0,message,finish_reason:done?'stop':'tool_calls'}],usage:{prompt_tokens:10,completion_tokens:10,total_tokens:20}}))};if(label==='A'&&!done&&!released)held.push(send);else send();return}

      res.writeHead(200, {'content-type':'application/json'})
      res.end(JSON.stringify({id:'fixture', choices:[{index:0, message:{role:'assistant', content:'固定模型：任务已处理。'}, finish_reason:'stop'}],usage:{prompt_tokens:10,completion_tokens:10,total_tokens:20}}))
    })
  })
  model.listen(0, '127.0.0.1'); await once(model, 'listening')
  const binary = process.env.WORKBENCH_BIN || path.resolve(__dirname, '../../../codex-rs/target/debug/codex-workbench')
    const host = spawn(binary, ['--port','0','--workspace',root,'--data',path.join(temp,'data'),'--web',path.resolve(__dirname,'../dist')],{stdio:['ignore','pipe','inherit'],env:{...process.env,WORKBENCH_BROWSER_HEADLESS:'1',WORKBENCH_SKILLHUB_ORIGIN:skillhubFixture.origin}})
  try {
    const url = await new Promise((resolve, reject) => {
      let output='';const timer=setTimeout(()=>reject(Error('Rust host startup timed out')),15000)
      host.once('exit', code=>{clearTimeout(timer);reject(Error('Rust host exited: '+code))})
      host.stdout.on('data', b=>{output+=b;const match=output.match(/http:\/\/127\.0\.0\.1:\d+/);if(match){clearTimeout(timer);resolve(match[0])}})
    })
    const response = await fetch(url+'/api/model-settings',{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify({provider:'fixture',model:'fixture',base_url:`http://127.0.0.1:${model.address().port}/v1`,protocol:'chat',context_tokens:32000,output_tokens:8192})})
    if(!response.ok)throw Error(await response.text())
    const env={...process.env,TEST_BASE_URL:url,TEST_MODEL_URL:`http://127.0.0.1:${model.address().port}`,TEST_SKILLHUB_ORIGIN:skillhubFixture.origin}
    const macChrome='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
    if(!env.CHROME_PATH && fs.existsSync(macChrome))env.CHROME_PATH=macChrome
    const tests=process.argv.slice(2)
    for(const test of tests.length?tests:['command-search','project-dialog','thread-menu','spacing-alignment','theme-alignment','conversation-replay','conversation-fidelity','file-delivery','delivery-checks','project-permissions','permissions','file-panel','terminal-appearance','header-context','ui-unification','dictation','local-memory','computer-history-ui','computer-history-host','history-fork-isolation','shell-lifecycle','shell-split','shell-regions','interactive-tasks','attachments','artifacts','artifact-viewer','artifact-rich-viewer','artifact-objects','artifact-groups','artifact-drafts','project-environments','local-completion','artifact-shared-session','pdf-assets','control-tools','mcp-elicitation','plugin-apps-hooks','plugin-lifecycle','plugin-async-hooks','plugin-async-mcp-hooks','plugin-model-hooks','plugin-async-model-hooks','plugin-native-events','plugin-packages','plugin-sources','native-plugin-recovery','mcp-network','mcp-devices','schedules','developer-panels','git-review-context','review-parity','forge-platform','runtime-options','task-budget','run-details','run-failure-details','conversation-segments','browser-panel','browser-media','computer-panel','media','voice-flow','voice-realtime-browser','imagegen-tool','navigation','sidebar-layout','ux-alignment','remote-hosts','remote-bootstrap','remote-install','remote-handoff-stream','plugin-picker','integrations','skillhub','markdown','mermaid','project-menu','thread-actions','session-workflows','capability-lifecycle','model-capabilities','multi-provider-models','image-search']){
      const child=spawn(process.execPath,[path.join(__dirname,test+'.cjs')],{env,stdio:'inherit'})
      const [code]=await once(child,'exit');if(code!==0)throw Error(test+' failed: '+code)
    }
  } finally {
    host.kill('SIGINT'); await Promise.race([once(host,'exit'),new Promise(resolve=>setTimeout(resolve,6000))]);if(host.exitCode===null)host.kill('SIGKILL')
    model.close(); await skillhubFixture.close(); fs.rmSync(temp,{recursive:true,force:true})
  }
})().catch(error=>{console.error(error);process.exitCode=1})
