function render(state){document.getElementById('status').textContent=state.message || '正在启动工作台…';document.getElementById('retry').hidden=state.state!=='offline';document.getElementById('data-access').hidden=state.state!=='offline'&&!state.waitingPermission}
window.workbenchDesktop.getInfo().then(render)
window.workbenchDesktop.onStatus(render)
document.getElementById('retry').addEventListener('click',()=>window.workbenchDesktop.retryBackend())
let choosing=false
document.getElementById('data-access').addEventListener('click',async()=>{
  if(choosing)return
  choosing=true
  for(const id of ['retry','data-access'])document.getElementById(id).disabled=true
  try{if(await window.workbenchDesktop.pickDirectory('data'))await window.workbenchDesktop.retryBackend()}
  catch(error){document.getElementById('status').textContent=String(error.message||error)}
  finally{choosing=false;for(const id of ['retry','data-access'])document.getElementById(id).disabled=false}
})
