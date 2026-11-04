import {useEffect,useState} from 'react'
type Preferences={mode:'never'|'background'|'always';approvals:boolean;questions:boolean}
export function DesktopSettings(){
 const api=window.workbenchDesktop?.notifications
 const [value,setValue]=useState<Preferences|null>(null),[error,setError]=useState(''),[busy,setBusy]=useState(false)
 useEffect(()=>{if(api)void api().then(setValue).catch(e=>setError(String(e)))},[api])
 if(!api)return null
 const save=async(patch:Partial<Preferences>)=>{if(!value)return;setBusy(true);setError('');try{setValue(await api({...value,...patch}))}catch(e){setError(String(e))}finally{setBusy(false)}}
 return <section className="settings-section"><header className="settings-section-header"><h2>桌面通知</h2></header>{value?<fieldset disabled={busy}><label>提醒时机 <select aria-label="桌面提醒时机" value={value.mode} onChange={e=>void save({mode:e.target.value as Preferences['mode']})}><option value="never">从不</option><option value="background">应用在后台时</option><option value="always">始终</option></select></label><label><input type="checkbox" checked={value.approvals} onChange={e=>void save({approvals:e.target.checked})}/>工具审批提醒</label><label><input type="checkbox" checked={value.questions} onChange={e=>void save({questions:e.target.checked})}/>用户提问提醒</label><p>通知仅显示聊天标题和状态，点击返回对应聊天。系统通知权限由操作系统管理。</p></fieldset>:<p>正在读取桌面设置…</p>}{error?<p role="alert">{error}</p>:null}</section>
}
