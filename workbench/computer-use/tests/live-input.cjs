// Opt-in live macOS regression. Run from the NEXUS terminal after launching the
// separate fixture; only its fixed bundle ID can receive input. No model/network.
const fs=require('node:fs')
const path=require('node:path')
const os=require('node:os')
const assert=require('node:assert/strict')
const {spawn,execFileSync}=require('node:child_process')
const {createInterface}=require('node:readline')
const {createHash}=require('node:crypto')
const helper=process.env.WORKBENCH_LIVE_HELPER || path.resolve(__dirname,'../bin/nexus-computer-use')
const statePath=path.join(os.tmpdir(),'nexus-input-fixture-state.json')
const reportPath=process.env.WORKBENCH_LIVE_REPORT || path.resolve(__dirname,'../../analysis/computer-input-20261014/live-input-results.json')
const app_id='com.nexus.workbench.input-fixture'
const delay=ms=>new Promise(r=>setTimeout(r,ms))
const read=()=>{const state=JSON.parse(fs.readFileSync(statePath,'utf8'));assert.equal(state.bundle_id,app_id);return state}
const center=rect=>[rect.x+rect.width/2,rect.y+rect.height/2]
const results=[]
let interactionDiagnostics
const observe=()=>JSON.parse(execFileSync(path.join(__dirname,'fixture/bin/interaction-observer'),{encoding:'utf8'}))
const helperSHA256=createHash('sha256').update(fs.readFileSync(helper)).digest('hex')
let child, pending=[]
function start() {
  child=spawn(helper,[],{stdio:['pipe','pipe','inherit']})
  createInterface({input:child.stdout}).on('line',line=>{const next=pending.shift();if(next)next.resolve(JSON.parse(line))})
  child.on('exit',(code,signal)=>{for(const p of pending.splice(0))p.reject(Error(`helper exited ${code}/${signal}`))})
}
async function request(args) {
  const result=await new Promise((resolve,reject)=>{pending.push({resolve,reject});child.stdin.write(JSON.stringify(args)+'\n')})
  return result
}
async function success(args){const v=await request(args);assert.equal(v.ok,true,JSON.stringify(v));return v.result}
async function snapshot(){
  let r=await request({action:'snapshot',app_id})
  // A failed read minted no revision and posted no input. Follow the same single
  // re-observation rule as the product instructions, without replaying an action.
  if(!r.ok&&/changed during snapshot/.test(r.error)){
    await delay(100);r=await request({action:'snapshot',app_id})
  }
  assert.equal(r.ok,true,JSON.stringify(r));const v=r.result
  assert.equal(v.window_id,read().window_id);assert.ok(v.screenshot.data.length>100);return v
}
async function action(name,args={}) {
  const view=await snapshot()
  if(typeof args==='function')args=args(view)
  const result=await success({action:name,app_id,window_id:view.window_id,revision:view.revision,...args})
  assert.equal(result.sent,true)
  await delay(100)
  await snapshot()
  return read()
}
function record(name,details={}) {results.push({name,passed:true,...details});console.log(`PASS ${name}`);save()}
function save(extra={}){fs.mkdirSync(path.dirname(reportPath),{recursive:true});fs.writeFileSync(reportPath,JSON.stringify({helper,helper_sha256:helperSHA256,updated_at:new Date().toISOString(),fixture:app_id,checks:results,interaction_diagnostics:interactionDiagnostics,no_paid_model:true,no_user_app_input:true,...extra},null,2))}
function newEvents(before,after){return after.events.filter(e=>e.sequence>before.event_sequence)}

;(async()=>{
  try {
    save({stage:'settling test launcher input'})
    // CUA's Return/key-up and final observation finish before fixture focus.
    // This is launcher isolation, not a relaxation of the driver's state checks.
    await delay(1500)
    start()
    const status=await success({action:'status'})
    assert.equal(status.accessibility,true);assert.equal(status.screen_capture,true)
    record('actual helper permissions',status)
    await success({action:'focus',app_id})
    await delay(100)
    await snapshot()
    let s=read(), reset=center(s.controls_window_points.reset)
    await action('click',{x:reset[0],y:reset[1]})
    s=read();const editor=s.controls_window_points.text_editor
    await action('click',view=>{
      const line=view.ax_text.split('\n').find(line=>line.includes('Fixture text editor'))
      assert.ok(line,'latest AX snapshot contains the editor')
      const element_index=Number(line.match(/\[(\d+)\]/)[1])
      assert.ok(view.elements.some(element=>element.element_index===element_index))
      return {element_index,x:100000,y:100000}
    })
    record('latest AX element index click takes precedence over coordinates')
    const short='NEXUS 中文🙂'
    s=await action('type',{text:short});assert.equal(s.text,short);record('ASCII Chinese surrogate-pair text')
    const multi='\nsecond\tcolumn'
    s=await action('type',{text:multi});assert.equal(s.text,short+multi);record('literal newline and tab')
    s=await action('key',{key:'super+a'});assert.equal(s.selection_utf16.length,(short+multi).length);record('Command+A actual selection')
    s=await action('type',{text:'replacement'});assert.equal(s.text,'replacement')
    s=await action('key',{key:'Shift_L+Left'});assert.equal(s.selection_utf16.length,1)
    s=await action('key',{key:'BackSpace'});assert.equal(s.text,'replacemen');record('Shift+Left and Backspace actual edit')
    s=await action('key',{key:'Control_L+a'});assert.equal(s.selection_utf16.location,0);record('Control_L+a native beginning-of-line')
    await action('key',{key:'super+Right'})
    s=await action('key',{key:'Alt_L+Left'});assert.equal(s.selection_utf16.location,0);record('Alt_L+Left native word navigation')
    const long='中文🙂'.repeat(60)
    await action('key',{key:'Super_L+a'})
    s=await action('type',{text:long});assert.equal(s.text,long);record('long Unicode split into bounded events',{utf16_units:long.length})
    s=read();let probe=s.controls_window_points.event_probe,point=[probe.x+500,probe.y+100]
    for(const [name,fields,downType,upType,button,count] of [
      ['left click',{},'leftMouseDown','leftMouseUp',0,1],
      ['double click',{click_count:2},'leftMouseDown','leftMouseUp',0,2],
      ['right click',{mouse_button:'right'},'rightMouseDown','rightMouseUp',1,1],
      ['middle click',{mouse_button:'middle'},'otherMouseDown','otherMouseUp',2,1],
      ['Shift click',{key:'Shift'},'leftMouseDown','leftMouseUp',0,1],
      ['held click',{duration_ms:200},'leftMouseDown','leftMouseUp',0,1],
    ]){
      const before=read();s=await action('click',{x:point[0],y:point[1],...fields})
      const events=newEvents(before,s),down=events.filter(e=>e.type===downType),up=events.filter(e=>e.type===upType)
      assert.equal(down.length,count);assert.equal(up.length,count);assert.equal(down.at(-1).click_count,count);assert.equal(down[0].button,button)
      if(fields.key)assert.equal(down[0].modifiers.shift,true)
      if(fields.duration_ms)assert.ok(up[0].timestamp-down[0].timestamp>=.18)
      record(name,{received_events:events})
    }
    const before=read(),handle=center(before.controls_window_points.drag_handle)
    s=await action('drag',{from:handle,to:[probe.x+300,probe.y+100],duration_ms:500})
    const dragEvents=newEvents(before,s),down=dragEvents.findIndex(e=>e.type==='leftMouseDown'),move=dragEvents.findIndex(e=>e.type==='leftMouseDragged'),up=dragEvents.findIndex(e=>e.type==='leftMouseUp')
    assert.ok(down>=0&&move>down&&up>move);assert.equal(s.probe.drag_completed,1);assert.equal(s.probe.drag_in_progress,false)
    assert.ok(Math.abs(s.probe.handle_center.x-300)<2&&Math.abs(s.probe.handle_center.y-100)<2)
    record('drag received down/move/up and final position',{received_events:dragEvents,probe:s.probe})
    for(const [name,args] of [
      ['out-of-window drag',{action:'drag',from:[0,0],to:[100000,0]}],
      ['malformed chord',{action:'key',key:'a+b'}],
      ['duplicate modifier',{action:'key',key:'Ctrl+Control+a'}],
      ['unknown key',{action:'key',key:'not-a-key'}],
      ['invalid mouse button',{action:'click',x:point[0],y:point[1],mouse_button:'unexpected'}],
      ['unsupported text control',{action:'type',text:'bad\u0000text'}],
      ['unobserved AX index',{action:'click',element_index:200}],
    ]) {
      const view=await snapshot(),prior=read()
      const r=await request({app_id,window_id:view.window_id,revision:view.revision,...args})
      assert.equal(r.ok,false);assert.equal(r.uncertain,false);await delay(100);assert.equal(read().event_sequence,prior.event_sequence)
      record(name+' rejected without events')
    }
    // Capture, wait beyond the former 30s expiry, then send a real click.
    const delayed=await snapshot(),prior=read();interactionDiagnostics={before:observe()};save({stage:'waiting 41 seconds for real delayed click'})
    await delay(41000)
    interactionDiagnostics.after=observe();save({stage:'checking real delayed click'})
    await success({action:'click',app_id,window_id:delayed.window_id,revision:delayed.revision,x:point[0],y:point[1]})
    await delay(100);assert.ok(newEvents(prior,read()).some(e=>e.type==='leftMouseDown'))
    await snapshot();record('41-second delayed snapshot accepted by real window')
    // A terminated held chord must release its modifier and button. Fixture evidence
    // is observed during the hold, independently of the helper response.
    let v=await snapshot();s=read();const from=center(s.controls_window_points.drag_handle)
    const inFlight=request({action:'drag',app_id,window_id:v.window_id,revision:v.revision,from,to:[probe.x+450,probe.y+120],key:'Shift',duration_ms:2000}).catch(()=>null)
    // Preparation/capture can take over a second on a cold installed app. Wait
    // for an independently observed mouse-down, rather than a fixed startup delay.
    for(let i=0;i<400&&!read().probe.drag_in_progress;i++)await delay(10)
    assert.equal(read().probe.drag_in_progress,true)
    child.kill('SIGTERM');await inFlight;await delay(100)
    assert.equal(read().probe.drag_in_progress,false)
    start();await success({action:'focus',app_id});await snapshot()
    s=await action('click',{x:point[0],y:point[1]});assert.equal(s.events.filter(e=>e.type==='leftMouseDown').at(-1).modifiers.shift,false)
    record('SIGTERM interrupted drag releases mouse and Shift')
    save({passed:true,final_fixture:read()});console.log('LIVE INPUT PASSED')
  } catch(error){save({passed:false,error:String(error.stack||error)});console.error(error);process.exitCode=1}
  finally {if(pending.length)child?.kill('SIGTERM');child?.stdin.end()}
})()
