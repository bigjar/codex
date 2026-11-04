const status=document.querySelector('#status'),selected=document.querySelector('#selected')
const [tab]=await chrome.tabs.query({active:true,currentWindow:true})
selected.textContent=tab?.url||'当前标签不可用'
async function refresh(){const value=await chrome.runtime.sendMessage({type:'status'});status.textContent=value.error||({'attached':'已连接；可随时断开','selected':'请回到工作台确认所选标签','disconnected':'尚未连接'}[value.state]);if(value.selected)selected.textContent=value.selected.url}
document.querySelector('#pair').addEventListener('submit',async event=>{event.preventDefault();const button=event.submitter;button.disabled=true;try{if(!tab?.id)throw Error('当前标签不可用');const value=await chrome.runtime.sendMessage({type:'pair',url:document.querySelector('#url').value.trim(),tabId:tab.id});if(value.error)throw Error(value.error);document.querySelector('#url').value='';await refresh()}catch(error){status.textContent=error.message}finally{button.disabled=false}})
document.querySelector('#disconnect').addEventListener('click',async()=>{await chrome.runtime.sendMessage({type:'disconnect'});await refresh()})
await refresh()
