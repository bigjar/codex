function updateFeed(raw){
  if(!raw)return undefined
  const u=new URL(raw)
  if(u.protocol!=='https:'||u.username||u.password||u.hash)throw Error('更新源必须是不含凭据的HTTPS地址')
  return u.href
}
class DesktopUpdates {
  constructor(updater,{available,feed,onInstall}){
    Object.assign(this,{updater,available,feed,onInstall});this.state={phase:'idle'}
    updater.on('error',error=>{this.state={phase:'error',message:String(error.message||error).slice(0,1000)}})
    updater.on('checking-for-update',()=>{this.state={phase:'checking'}})
    updater.on('update-available',()=>{this.state={phase:'downloading'}})
    updater.on('update-not-available',()=>{this.state={phase:'up_to_date'}})
    updater.on('update-downloaded',(_e,notes,name,date)=>{this.state={phase:'ready',name,notes:typeof notes==='string'?notes.slice(0,2000):'',date}})
  }
  info(){return {...this.state,available:this.available,feed:this.feed}}
  check(){
    if(!this.available)throw Error('自动更新需要已正式签名的安装版；开发与ad-hoc包请使用已验证安装包')
    if(!this.feed)throw Error('尚未配置更新源')
    if(['checking','downloading'].includes(this.state.phase))return this.info()
    this.updater.setFeedURL({url:updateFeed(this.feed),serverType:'json'})
    this.state={phase:'checking'};this.updater.checkForUpdates();return this.info()
  }
  install(){if(this.state.phase!=='ready')throw Error('尚无已验证可安装更新');this.onInstall();return {phase:'install_requested'}}
}
module.exports={DesktopUpdates,updateFeed}
