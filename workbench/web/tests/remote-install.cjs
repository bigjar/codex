// UI contract fixture. Actual archive/stdin/remote shell/lease recovery and
// secret transfer are exercised by remote_hosts::bootstrap Rust tests.
const {chromium}=require('playwright'),assert=require('node:assert/strict')
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use tests/run.cjs remote-install')
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const p=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[],writes=[],host='aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',profile={id:'remote-install-fixture',name:'Synthetic SSH',transport:'ssh',url:'',expected_host_id:host,has_token:true,ssh_host:'synthetic.invalid',ssh_user:'fixture',ssh_port:22,remote_port:8774,identity_file:'',use_ssh_config:false,proxy_jump:''};let operation=null;p.on('pageerror',e=>errors.push(String(e)))
  await p.route('**/api/remote-hosts**',async route=>{const req=route.request(),suffix=new URL(req.url()).pathname.replace('/api/remote-hosts',''),body=req.method()==='GET'?null:req.postDataJSON();let value
   if(!suffix)value={profiles:[profile],revision:'fixture-revision'}
   else if(req.method()==='GET'&&suffix.endsWith('/bootstrap'))value={operation,version:'0.3.0'}
   else{writes.push({suffix,body});assert.equal(body.revision,'fixture-revision');if(suffix.endsWith('/review')){assert.equal(body.package_path,'/synthetic/runtime.tar.gz');operation={id:'bootstrap-fixture',status:'review',package_path:body.package_path,package_sha256:'a'.repeat(64),manifest:{version:'0.3.0',platform:'darwin',arch:'arm64',files:{'codex-workbench':{}}},probe:{platform:'darwin',arch:'arm64',node:'v22.0.0'}}}
    else{assert.equal(body.operation_id,operation.id);if(suffix.endsWith('/install')){assert.equal(body.reviewed,true);operation={...operation,status:'started',remote:{state:'started',identity:{host_id:host}}}}
     else if(suffix.endsWith('/model-preview'))operation={...operation,model_copy:{id:'model-copy-fixture',status:'review',target_host_id:host,summary:{provider:'existing provider',model:'existing-model',base_url:'https://provider.invalid/v1',has_api_key:true}}}
     else if(suffix.endsWith('/copy-model')){assert.equal(body.reviewed,true);assert.equal(body.copy_id,operation.model_copy.id);operation={...operation,model_copy:{...operation.model_copy,status:'copied'}}}
     else if(suffix.endsWith('/inspect'))operation={...operation,status:'started'}
     else if(suffix.endsWith('/stop')){assert.equal(body.reviewed,true);operation={...operation,status:'stopped',remote:{...operation.remote,state:'stopped'}}}
     else throw Error('Unexpected install route '+suffix)}value={operation}}
   await route.fulfill({json:value})
  })
  await p.goto(process.env.TEST_BASE_URL+'/settings/general-settings?section=remote-hosts',{waitUntil:'networkidle'});await p.getByLabel('远程主机配置',{exact:true}).selectOption(profile.id);const details=p.locator('.remote-bootstrap');await details.locator('summary').click();const panel=p.getByRole('region',{name:'SSH运行环境安装',exact:true});await panel.getByLabel('SSH运行包绝对路径').fill('/synthetic/runtime.tar.gz');await panel.getByRole('button',{name:'审核运行包并探测SSH环境',exact:true}).click();await panel.getByRole('button',{name:'上传并安装启动',exact:true}).waitFor();assert.equal(writes.filter(w=>w.suffix.endsWith('/install')).length,0);assert.equal(await panel.getByRole('button',{name:'上传并安装启动',exact:true}).isDisabled(),true)
  await panel.getByLabel(/已核对 fixture@synthetic.invalid:22/).check();await panel.getByRole('button',{name:'上传并安装启动',exact:true}).click();await panel.getByText('已确认远端 UUID：',{exact:false}).waitFor();assert.equal(await panel.getByRole('button',{name:'停止这条收据的远端服务',exact:true}).isDisabled(),true);assert.equal(writes.filter(w=>w.suffix.endsWith('/copy-model')).length,0)
  await panel.getByRole('button',{name:'预览当前模型配置复制',exact:true}).click();const copy=panel.getByRole('button',{name:'复制当前模型配置及密钥',exact:true});await copy.waitFor();assert.equal(await copy.isDisabled(),true);await panel.getByText(/供应商 existing provider · 模型 existing-model/).waitFor();await panel.getByLabel(/已核对目标 UUID/).check();await copy.click();await panel.getByText(/已配置密钥：是 · copied/).waitFor();assert(!JSON.stringify(writes).includes('api_key'));assert.equal(await panel.getByRole('checkbox',{name:/已核对这条安装收据/}).isChecked(),false)
  await panel.getByRole('checkbox',{name:/已核对这条安装收据/}).check();await panel.getByRole('button',{name:'停止这条收据的远端服务',exact:true}).click();await panel.getByRole('status').getByText('· stopped',{exact:false}).waitFor();assert.deepEqual(errors,[]);assert.equal(writes.filter(w=>w.suffix.endsWith('/install')).length,1);console.log('PASS: SSH package review/install/owned stop and separate default-off pinned model copy require explicit review (UI contract fixture)')
 }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
