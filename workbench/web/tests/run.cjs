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
  const model = http.createServer((req, res) => {
    let body = ''; req.on('data', b => body += b)
    req.on('end', () => {
      const request = JSON.parse(body)
      if (request.stream) throw Error('Fixture only supports non-streaming chat')
      res.writeHead(200, {'content-type':'application/json'})
      res.end(JSON.stringify({id:'fixture', choices:[{index:0, message:{role:'assistant', content:'固定模型：任务已处理。'}, finish_reason:'stop'}],usage:{prompt_tokens:10,completion_tokens:10,total_tokens:20}}))
    })
  })
  model.listen(0, '127.0.0.1'); await once(model, 'listening')
  const binary = process.env.WORKBENCH_BIN || path.resolve(__dirname, '../../../codex-rs/target/debug/codex-workbench')
  const host = spawn(binary, ['--port','0','--workspace',root,'--data',path.join(temp,'data'),'--web',path.resolve(__dirname,'../dist')],{stdio:['ignore','pipe','inherit']})
  try {
    const url = await new Promise((resolve, reject) => {
      let output='';const timer=setTimeout(()=>reject(Error('Rust host startup timed out')),15000)
      host.once('exit', code=>{clearTimeout(timer);reject(Error('Rust host exited: '+code))})
      host.stdout.on('data', b=>{output+=b;const match=output.match(/http:\/\/127\.0\.0\.1:\d+/);if(match){clearTimeout(timer);resolve(match[0])}})
    })
    const response = await fetch(url+'/api/model-settings',{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify({provider:'fixture',model:'fixture',base_url:`http://127.0.0.1:${model.address().port}/v1`,protocol:'chat',context_tokens:32000,output_tokens:8192})})
    if(!response.ok)throw Error(await response.text())
    const env={...process.env,TEST_BASE_URL:url}
    const macChrome='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
    if(!env.CHROME_PATH && fs.existsSync(macChrome))env.CHROME_PATH=macChrome
    const tests=process.argv.slice(2)
    for(const test of tests.length?tests:['runtime-options','task-budget','run-details','navigation','plugin-picker','integrations','markdown','mermaid','project-menu','thread-actions']){
      const child=spawn(process.execPath,[path.join(__dirname,test+'.cjs')],{env,stdio:'inherit'})
      const [code]=await once(child,'exit');if(code!==0)throw Error(test+' failed: '+code)
    }
  } finally {
    host.kill('SIGINT'); await Promise.race([once(host,'exit'),new Promise(resolve=>setTimeout(resolve,6000))]);if(host.exitCode===null)host.kill('SIGKILL')
    model.close(); fs.rmSync(temp,{recursive:true,force:true})
  }
})().catch(error=>{console.error(error);process.exitCode=1})
