const test=require('node:test'),assert=require('node:assert/strict')
const {accelerator,shortcutPreferences,DesktopShortcuts}=require('../src/shortcuts.cjs')
test('shortcut canonicalization, duplicate and unmodified key rejection',()=>{
 assert.equal(accelerator('ctrl+shift+a'),'Control+Shift+A');assert.equal(accelerator('cmdorctrl+alt+space'),'CommandOrControl+Alt+Space');assert.equal(accelerator(''),'')
 for(const value of ['A','Shift+A','ctrl+ctrl+A','ctrl+foo+A','ctrl+A+B'])assert.throws(()=>accelerator(value))
 assert.throws(()=>shortcutPreferences({bindings:{voice:'Control+Q',appshot:'ctrl+q'}}));assert.throws(()=>shortcutPreferences({bindings:{escape:'Control+Q'}}))
})
test('registration failure rolls back previous bindings and never triggers commands',()=>{
 const registered=new Map(),seen=[],api={register:(key,fn)=>key==='Control+Q'?false:(registered.set(key,fn),true),unregister:key=>registered.delete(key)}
 const shortcuts=new DesktopShortcuts(api,id=>seen.push(id));const before=shortcuts.apply({});assert.equal(registered.size,3)
 registered.get(before.preferences.bindings['quick-chat'])();assert.deepEqual(seen,['quick-chat'])
 assert.throws(()=>shortcuts.apply({bindings:{voice:'Control+Q'}}));assert.deepEqual(shortcuts.preferences,before.preferences);assert.equal(registered.size,3)
 shortcuts.clear();assert.equal(registered.size,0)
})
test('macOS Command, Super and CommandOrControl aliases cannot assign one actual key to two local commands',()=>{
 for(const [left,right]of [['Command+Y','Super+Y'],['Super+Y','CommandOrControl+Y'],['CommandOrControl+Y','Command+Y'],['Command+Control+Y','Super+Control+Y']])assert.throws(()=>shortcutPreferences({bindings:{'new-chat':left,search:right}},'darwin'),/相同快捷键/)
})
test('non-mac platforms retain Control versus Meta while detecting their actual aliases without rewriting saved bindings',()=>{
 for(const platform of ['linux','win32']){
  for(const [left,right]of [['Command+Y','Super+Y'],['CommandOrControl+Y','Control+Y'],['Command+Control+Y','Super+Control+Y']])assert.throws(()=>shortcutPreferences({bindings:{'new-chat':left,search:right}},platform),/相同快捷键/)
  const value=shortcutPreferences({bindings:{'new-chat':'Super+Y',search:'CommandOrControl+Y'}},platform)
  assert.equal(value.bindings['new-chat'],'Super+Y');assert.equal(value.bindings.search,'CommandOrControl+Y')
 }
 const mac=shortcutPreferences({bindings:{'new-chat':'Super+Y',search:'Control+Y'}},'darwin');assert.equal(mac.bindings['new-chat'],'Super+Y');assert.equal(mac.bindings.search,'Control+Y')
})
test('an alias conflict leaves the existing preferences and registered global shortcuts intact',()=>{
 const registered=new Map(),api={register:(key,fn)=>(registered.set(key,fn),true),unregister:key=>registered.delete(key)},shortcuts=new DesktopShortcuts(api,()=>{})
 const before=shortcuts.apply({}),bindings=[...registered.keys()]
 assert.throws(()=>shortcuts.apply({bindings:{voice:'Command+Y','new-chat':'Super+Y'}}),/相同快捷键/)
 assert.equal(shortcuts.preferences,before.preferences);assert.deepEqual([...registered.keys()],bindings);assert.equal(registered.size,3)
})
