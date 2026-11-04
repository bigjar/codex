// Explicitly authorized live QQ test. Run from installed NEXUS's terminal.
// Only the QQ search box and blank title bar receive input. Never presses Return,
// clicks Send, opens a recipient, or persists chat text/screenshots.
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict')
const {spawn,execFileSync}=require('node:child_process'),{createInterface}=require('node:readline'),{createHash}=require('node:crypto')
const mode=process.argv[2];assert.ok(['inspect','run'].includes(mode),'Explicit inspect/run mode required')
const app_id='com.tencent.qq',root=path.resolve(__dirname,'../..')
const helper=path.join(os.homedir(),'Applications/NEXUS Workbench.app/Contents/Resources/workbench/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use')
const out=path.resolve(__dirname,'../../../analysis/qq-input-20261015'),file=path.join(out,mode==='inspect'?'preflight.json':'results.json')
const delay=ms=>new Promise(r=>setTimeout(r,ms)),checks=[],pending=[]
const probe=()=>JSON.parse(execFileSync(path.join(__dirname,'observe-qq'),[],{encoding:'utf8',timeout:5000}))
const pointer=()=>JSON.parse(execFileSync(path.join(root,'tests/fixture/bin/virtual-pointer-probe'),['read'],{encoding:'utf8',timeout:5000}))
const counters=()=>JSON.parse(execFileSync(path.join(root,'tests/fixture/bin/interaction-observer'),[],{encoding:'utf8',timeout:5000}))
const metadata={app_id,helper,helper_sha256:createHash('sha256').update(fs.readFileSync(helper)).digest('hex'),
  no_message_sent:true,no_paid_model:true,chat_text_or_screenshots_persisted:false,
  scope:'QQ search field and blank title bar only; pointer sampled without moving it'}
function save(extra={}){fs.mkdirSync(out,{recursive:true});fs.writeFileSync(file,JSON.stringify({...metadata,updated_at:new Date().toISOString(),checks,...extra},null,2))}
function record(name,details={}){checks.push({name,passed:true,...details});save();console.log('PASS '+name)}
let child,initial,ownText=false
function request(args){return new Promise((resolve,reject)=>{const next={resolve,reject,timer:setTimeout(()=>{child.kill('SIGTERM');reject(Error('QQ helper request timed out'))},15000)};pending.push(next);child.stdin.write(JSON.stringify(args)+'\n')})}
async function success(args){const r=await request(args);assert.equal(r.ok,true,JSON.stringify(r));return r.result}
async function snapshot(){
  for(let i=0;i<3;i++){
    const r=await request({action:'snapshot',app_id})
    if(r.ok){assert.ok(r.result.screenshot.data.length>100);return r.result}
    if(i===2||!/changed during snapshot/.test(r.error))throw Error(r.error)
    await delay(150) // Fresh read only; never replay input after a failed action.
  }
}
function stable(before,after){
  for(const key of ['pointer','appkit_pointer'])assert.ok(Math.abs(before[key].x-after[key].x)<=1&&Math.abs(before[key].y-after[key].y)<=1,'System mouse moved during QQ input')
  for(const key of ['hid_buttons','combined_buttons','hid_flags','combined_flags'])assert.deepEqual(after[key],before[key],key+' changed')
}
function safeObservation(p){return {pid:p.pid,window_frame:p.window_frame,search_frame:p.search_frame,search_focused:p.search_focused,selection_utf16:p.selection_utf16}}
async function action(name,args,verify){
  const view=await snapshot(),before=probe(),baseline=pointer(),samples=[baseline]
  assert.equal(before.pid,initial.pid,'QQ process changed')
  const fields=typeof args==='function'?args(view,before):args
  if(name==='type'||name==='key')assert.equal(before.search_focused,true,'QQ search must still own keyboard focus before test input')
  const countsBefore=counters()
  const timer=setInterval(()=>{try{samples.push(pointer())}catch{}},60)
  let result
  try{result=await success({action:name,app_id,window_id:view.window_id,revision:view.revision,...fields})}finally{clearInterval(timer)}
  assert.equal(result.sent,true);await delay(180);samples.push(pointer())
  metadata.last_action={name,pointer_before:baseline,pointer_after:samples.at(-1),samples,counters_before:countsBefore,counters_after:counters()}
  save()
  for(const p of samples)stable(baseline,p)
  let after=probe();
  if(verify)verify(after,before)
  await snapshot()
  return {before:safeObservation(before),after:safeObservation(after),pointer_before:baseline,pointer_after:samples.at(-1),pointer_samples:samples.length}
}
function searchElement(view,p){
  const line=view.ax_text.split('\n').find(l=>/AXTextField/.test(l)&&/搜索/.test(l))
  if(!line){
    // The bounded helper AX projection does not identify QQ's search by label.
    // Exercise the product's coordinate input using independent native AX bounds.
    assert.equal(view.point_width,p.window_frame.width);assert.equal(view.point_height,p.window_frame.height)
    const x=p.search_frame.x-p.window_frame.x+p.search_frame.width/2,y=p.search_frame.y-p.window_frame.y+p.search_frame.height/2
    assert.ok(x>0&&y>0&&x<view.point_width&&y<view.point_height)
    metadata.search_target='window coordinates independently located through native AX; no labeled search field in bounded helper AX projection (depth versus label coverage not established)'
    return {x,y}
  }
  const index=Number(line.match(/\[(\d+)\]/)[1]),target=view.elements.find(e=>e.element_index===index)
  assert.ok(target,'Search index has geometry')
  assert.ok(Math.abs(target.x-(p.search_frame.x-p.window_frame.x))<3,'Search geometry independently matches AX')
  return {element_index:index}
}
;(async()=>{
  try{
    save({stage:'settling launcher input'});await delay(1500)
    child=spawn(helper,[],{stdio:['pipe','pipe','inherit']})
    createInterface({input:child.stdout}).on('line',line=>{const next=pending.shift();if(next){clearTimeout(next.timer);next.resolve(JSON.parse(line))}})
    child.on('exit',(code,signal)=>{for(const next of pending.splice(0)){clearTimeout(next.timer);next.reject(Error(`helper exited ${code}/${signal}`))}})
    metadata.helper_status=await success({action:'status'});assert.equal(metadata.helper_status.accessibility,true);assert.equal(metadata.helper_status.screen_capture,true)
    await success({action:'focus',app_id});await delay(150)
    const view=await snapshot();initial=probe();assert.ok(initial.search_value==='','Existing QQ search must be empty; preserve user query')
    searchElement(view,initial)
    if(mode==='inspect'){save({passed:true,observation:safeObservation(initial),selection_supported:initial.selection_utf16!==undefined});console.log('QQ preflight passed');return}
    assert.ok(initial.selection_utf16,'QQ must expose native text selection for independent acceptance')
    record('installed helper captures QQ and independently identifies its search field',{helper_status:metadata.helper_status,initial:safeObservation(initial)})
    record('PID click focuses QQ search without moving system mouse',await action('click',searchElement,p=>assert.equal(p.search_focused,true)))
    ownText=true
    const text='NEXUS测试_20261015'
    record('PID Unicode input is actually accepted by QQ search',await action('type',{text},p=>assert.equal(p.search_value,text)))
    record('Command+A selects the actual QQ search text',await action('key',{key:'super+a'},p=>{assert.equal(p.selection_utf16.location,0);assert.equal(p.selection_utf16.length,text.length)}))
    const replacement='NEXUS_QQ_drag_test_20261015'
    record('selected QQ search text is replaced',await action('type',{text:replacement},p=>assert.equal(p.search_value,replacement)))
    record('Command+Left moves QQ search caret to beginning',await action('key',{key:'super+Left'},p=>{assert.equal(p.selection_utf16.location,0);assert.equal(p.selection_utf16.length,0)}))
    record('Command+Shift+Right selects QQ search line',await action('key',{key:'super+shift+Right'},p=>assert.equal(p.selection_utf16.length,replacement.length)))
    const dragText='NEXUS_QQ_POINTER_20261015'
    await action('type',{text:dragText},p=>assert.equal(p.search_value,dragText))
    record('PID drag selects real QQ search text without system mouse movement',await action('drag',(_v,p)=>{
      const x=p.search_frame.x-p.window_frame.x,y=p.search_frame.y-p.window_frame.y,h=p.search_frame.height,w=p.search_frame.width
      return {from:[x+10,y+h/2],to:[x+w-10,y+h/2],duration_ms:700}
    },p=>{assert.equal(p.search_value,dragText);assert.ok(p.selection_utf16.length>0,'QQ actually accepted drag selection')}))
    await action('key',{key:'super+a'})
    record('QQ test query is cleared without submitting or sending',await action('key',{key:'BackSpace'},p=>assert.equal(p.search_value,'')));ownText=false
    const oldFrame=probe().window_frame
    record('PID title-bar drag moves actual QQ window without system mouse movement',await action('drag',(_v,p)=>({from:[p.window_frame.width/2,20],to:[p.window_frame.width/2+24,32],duration_ms:700}),p=>{
      assert.ok(Math.abs(p.window_frame.x-oldFrame.x)>5||Math.abs(p.window_frame.y-oldFrame.y)>5,'QQ window must actually move')
      assert.equal(p.window_frame.width,oldFrame.width);assert.equal(p.window_frame.height,oldFrame.height)
    }))
    record('QQ window is dragged back to original position',await action('drag',(_v,p)=>{
      const dx=p.window_frame.x-oldFrame.x,dy=p.window_frame.y-oldFrame.y
      return {from:[p.window_frame.width/2,20],to:[p.window_frame.width/2-dx,20-dy],duration_ms:700}
    },p=>{for(const key of ['x','y','width','height'])assert.ok(Math.abs(p.window_frame[key]-oldFrame[key])<2,'QQ geometry restored: '+key)}))
    assert.equal(probe().search_value,'');save({passed:true,final:safeObservation(probe())});console.log('QQ ACCEPTANCE PASSED '+checks.length)
  }catch(error){
    save({passed:false,error:String(error.stack||error),test_query_may_remain:ownText});console.error(error);process.exitCode=1
  }finally{child?.stdin.end()}
})()
