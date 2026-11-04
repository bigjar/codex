// Poll the owned authenticated host. No notification content is sent to a third party.
class DesktopNotifications {
  constructor({fetchItems,show,foreground,preferences,open}){Object.assign(this,{fetchItems,show,foreground,preferences,open});this.seen=new Set();this.seeded=false;this.busy=false}
  async poll(){
    if(this.busy)return;this.busy=true
    try {
      const items=await this.fetchItems(),prefs=this.preferences()
      for(const item of items){
        if(this.seen.has(item.id))continue;this.seen.add(item.id)
        if(!this.seeded||prefs.mode==='never'||prefs.mode==='background'&&this.foreground())continue
        if(item.kind==='approval'&&!prefs.approvals||item.kind==='question'&&!prefs.questions)continue
        this.show({title:item.title||'NEXUS 工作台',body:item.body,click:()=>this.open(item.thread_id)})
      }
      this.seeded=true
      if(this.seen.size>20000)this.seen=new Set([...this.seen].slice(-10000))
    }finally{this.busy=false}
  }
}
function notificationPreferences(value){return {mode:['never','background','always'].includes(value?.mode)?value.mode:'background',approvals:value?.approvals!==false,questions:value?.questions!==false}}
module.exports={DesktopNotifications,notificationPreferences}
