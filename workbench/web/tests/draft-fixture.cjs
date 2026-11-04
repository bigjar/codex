// Stateful developer API fixture for UI-only tests. Real-host tests use the Rust API.
module.exports=function composerDraftFixture(){
 const records=new Map();let revision=0
 return async route=>{
  const request=route.request(),url=new URL(request.url())
  if(url.pathname==='/api/runtime/sidebar'&&request.method()==='GET'){await route.fulfill({json:{revision:0,sort:'updated_at',pinned_order:[],project_order:[],thread_order:[],sections:[],thread_sections:{}}});return true}
  if(url.pathname==='/api/threads/search'&&request.method()==='GET'){await route.fulfill({json:{matches:[],truncated:false}});return true}
  if(!/\/dev\/drafts\/composer$/.test(url.pathname))return false
  const body=request.method()==='PUT'?request.postDataJSON():null
  const key=url.pathname+':'+(url.searchParams.get('thread_id')||body?.thread_id||'')
  const prior=records.get(key)||{root:'/tmp/fixture',revision:null,data:null}
  if(body){if(body.root!==prior.root||body.revision!==prior.revision){await route.fulfill({status:400,json:{detail:'草稿版本冲突'}});return true}records.set(key,{root:prior.root,revision:'draft-'+(++revision),data:body.data})}
  await route.fulfill({json:records.get(key)||prior});return true
 }
}
