// Explicit post-install focus/capture check only. Never sends pointer/key/text input.
const fs=require('node:fs'),path=require('node:path'),os=require('node:os')
const {spawn}=require('node:child_process'),{createInterface}=require('node:readline')
const helper=path.join(os.homedir(),'Applications/NEXUS Workbench.app/Contents/Resources/workbench/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use')
const report=path.resolve(__dirname,'../../analysis/computer-input-20261014/qq-readonly-results.json')
const app_id='com.tencent.qq'
const child=spawn(helper,[],{stdio:['pipe','pipe','inherit']});let pending=[]
createInterface({input:child.stdout}).on('line',line=>pending.shift()?.resolve(JSON.parse(line)))
child.on('exit',()=>pending.splice(0).forEach(p=>p.reject(Error('helper stopped'))))
const call=action=>new Promise((resolve,reject)=>{pending.push({resolve,reject});child.stdin.write(JSON.stringify({action,app_id})+'\n')})
;(async()=>{
  const result={helper,app_id,no_qq_text_key_click:true,no_messages:true}
  try{
    await new Promise(r=>setTimeout(r,1500))
    result.focus=await call('focus');if(!result.focus.ok)throw Error(result.focus.error)
    await new Promise(r=>setTimeout(r,500))
    let view=await call('snapshot')
    if(!view.ok&&/changed|capturable/.test(view.error)){await new Promise(r=>setTimeout(r,500));view=await call('snapshot')}
    if(!view.ok)throw Error(view.error)
    result.capture={window_id:view.result.window_id,image_bytes:Buffer.from(view.result.screenshot.data,'base64').length,ax_characters:view.result.ax_text.length,element_count:view.result.elements.length}
    result.passed=true
  }catch(error){result.passed=false;result.error=String(error)}
  finally{fs.writeFileSync(report,JSON.stringify(result,null,2));child.stdin.end();console.log(JSON.stringify(result))}
})()
