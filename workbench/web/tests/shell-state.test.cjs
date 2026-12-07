const {test}=require('node:test')
const assert=require('node:assert/strict')
const api=import('../src/lib/shell.ts')
const terminal=id=>({id:`terminal:${id}`,kind:'terminal',sessionId:id})
const route=kind=>({id:kind,kind})
const envelope=overrides=>({version:1,routes:[],content:{ids:[],active:null,open:false},bottom:{ids:[],active:null,open:false},side:'right',full:false,focus:'main',...overrides})
const snapshot=value=>JSON.parse(JSON.stringify(value))

test('new tabs restore independently and opening a tool preserves its split position',async()=>{
 const {emptyShell,openRoute,splitContent,restoreShell,openFromNewTab,contentAreas,contentFocus}=await api
 const first={id:'new-tab:first',kind:'new-tab'},second={id:'new-tab:second',kind:'new-tab'}
 let state=openRoute(openRoute(emptyShell(),first),second)
 state=splitContent(state,first.id)
 state=restoreShell(JSON.stringify({...state,content:{...state.content,open:false}}))
 assert.equal(state.content.open,false)
 assert.deepEqual(contentAreas(state),[second.id,first.id])
 assert.equal(contentFocus(state),first.id)
 state=openFromNewTab(state,'editor',first.id)
 assert.equal(state.content.open,true)
 assert.deepEqual(contentAreas(state),[second.id,'editor'])
 assert.equal(contentFocus(state),'editor')
 assert.deepEqual(state.content.ids,['editor',second.id])
 state=openFromNewTab(state,'editor',second.id)
 assert.deepEqual(contentAreas(state),['editor'])
})

test('corrupt or unsupported persisted envelopes restore an empty shell',async()=>{
 const {restoreShell,emptyShell}=await api
 for(const raw of [null,'','{','null','[]','false','1','"bad"','{}','{"version":2,"routes":[]}','{"version":1,"routes":{}}'])assert.deepEqual(restoreShell(raw),emptyShell(),String(raw))
})

test('restore excludes unknown and inherited kind names rather than admitting unregistered content',async()=>{
 const {restoreShell}=await api
 const kinds=['unknown','toString','constructor','__proto__']
 const state=restoreShell(JSON.stringify(envelope({routes:kinds.map(kind=>({id:kind,kind})),content:{ids:kinds,active:kinds[0],open:true}})))
 assert.deepEqual(state.routes,[])
 assert.deepEqual(state.content,{ids:[],active:null,open:false})
})

test('restore deduplicates routes and ownership both within a pane and across controllers',async()=>{
 const {restoreShell}=await api
 const a=terminal('a'),b=terminal('b')
 const state=restoreShell(JSON.stringify(envelope({routes:[a,a,b,route('editor'),{id:'editor-duplicate',kind:'editor'}],content:{ids:[a.id,a.id,'editor','editor-duplicate'],active:a.id,open:true},bottom:{ids:[a.id,b.id,b.id],active:a.id,open:true}})))
 assert.deepEqual(state.content.ids,[a.id,'editor'])
 assert.deepEqual(state.bottom.ids,[b.id])
 assert.equal(state.bottom.active,b.id)
 assert.equal(new Set([...state.content.ids,...state.bottom.ids]).size,state.routes.length)
 assert.deepEqual(state.routes.map(r=>r.id),[a.id,b.id,'editor'])
})

test('restore rejects mismatched terminal identity, unowned routes and illegal bottom content',async()=>{
 const {restoreShell}=await api
 const a=terminal('a')
 const state=restoreShell(JSON.stringify(envelope({routes:[a,{id:'terminal:wrong',kind:'terminal',sessionId:'other'},{id:'terminal:missing',kind:'terminal'},route('editor'),route('review'),route('browser')],bottom:{ids:['editor','review','browser','terminal:wrong',a.id],active:'editor',open:true},focus:'bottom'})))
 assert.deepEqual(state.routes,[a])
 assert.deepEqual(state.bottom,{ids:[a.id],active:a.id,open:true})
 assert.equal(state.focus,'bottom')
})

test('restore repairs active selection and focus without opening hidden panes',async()=>{
 const {restoreShell}=await api
 const a=terminal('a')
 const state=restoreShell(JSON.stringify(envelope({routes:[a],bottom:{ids:[a.id],active:'missing',open:false},side:'invalid',full:'true',focus:'bottom'})))
 assert.equal(state.bottom.active,a.id)
 assert.equal(state.bottom.open,false)
 assert.equal(state.focus,'main')
 assert.equal(state.side,'right')
 assert.equal(state.full,false)
})

test('scope keys separate projects, threads, delimiters, and null from literal null',async()=>{
 const {shellKey}=await api
 const scopes=[['p',null],['p','null'],['p',''],['p','a'],['other','a'],['a:b','c'],['a','b:c'],['p','[null]'],['p','"null"']]
 assert.equal(new Set(scopes.map(([p,t])=>shellKey(p,t))).size,scopes.length)
 assert.equal(shellKey('p','a'),shellKey('p','a'))
})

test('activating a route preserves tab order and immutable prior state',async()=>{
 const {emptyShell,openRoute,activateRoute}=await api
 let state=emptyShell()
 for(const id of ['a','b','c'])state=openRoute(state,terminal(id),'bottom')
 const before=snapshot(state)
 const next=activateRoute(state,'terminal:a')
 assert.deepEqual(next.bottom.ids,before.bottom.ids)
 assert.deepEqual(next.routes,before.routes)
 assert.equal(next.bottom.active,'terminal:a')
 assert.equal(next.focus,'bottom')
 assert.deepEqual(state,before)
 assert.strictEqual(activateRoute(next,'missing'),next)
})

test('removing active tabs selects the previous survivor and last removal hides the pane',async()=>{
 const {emptyShell,openRoute,removeRoute,activateRoute}=await api
 let state=emptyShell()
 for(const id of ['a','b','c'])state=openRoute(state,terminal(id),'bottom')
 state=activateRoute(state,'terminal:b')
 state=removeRoute(state,'terminal:b')
 assert.deepEqual(state.bottom.ids,['terminal:a','terminal:c'])
 assert.equal(state.bottom.active,'terminal:a')
 state=removeRoute(state,'terminal:a')
 assert.equal(state.bottom.active,'terminal:c')
 state=removeRoute(state,'terminal:c')
 assert.deepEqual(state.bottom,{ids:[],active:null,open:false})
 assert.equal(state.focus,'main')
 assert.deepEqual(state.routes,[])
})

test('terminal moves preserve session identity and one ownership between content and bottom',async()=>{
 const {emptyShell,openRoute}=await api
 const a=terminal('stable-session'),b=terminal('other-session')
 let state=openRoute(openRoute(emptyShell(),a,'bottom'),b,'bottom')
 const before=snapshot(state)
 state=openRoute(state,a,'left')
 assert.equal(state.side,'left')
 assert.deepEqual(state.content.ids,[a.id])
 assert.deepEqual(state.bottom.ids,[b.id])
 assert.equal(state.content.active,a.id)
 assert.equal(state.routes.find(r=>r.id===a.id).sessionId,a.sessionId)
 assert.equal(state.routes.filter(r=>r.id===a.id).length,1)
 state=openRoute(state,a,'bottom')
 assert.deepEqual(state.bottom.ids,[b.id,a.id])
 assert.deepEqual(state.content,{ids:[],active:null,open:false})
 assert.deepEqual(before.bottom.ids,[a.id,b.id])
})

test('left/right change the same content controller and reject unsupported bottom destinations',async()=>{
 const {emptyShell,openRoute}=await api
 let state=openRoute(emptyShell(),route('editor'),'right')
 state=openRoute(state,route('review'),'left')
 assert.equal(state.side,'left')
 assert.deepEqual(state.content.ids,['editor','review'])
 assert.deepEqual(state.bottom,{ids:[],active:null,open:false})
 assert.deepEqual(Object.keys(state).sort(),['version','routes','content','bottom','side','full','focus'].sort())
 for(const kind of ['editor','review','browser'])assert.strictEqual(openRoute(state,route(kind),'bottom'),state)
})

test('reordering stays within its controller, preserves selection and does not mutate prior order',async()=>{
 const {emptyShell,openRoute,reorderRoute}=await api
 let state=emptyShell()
 for(const id of ['a','b','c'])state=openRoute(state,terminal(id),'bottom')
 state=openRoute(state,route('editor'),'right')
 const before=snapshot(state)
 const next=reorderRoute(state,'terminal:c','terminal:a')
 assert.deepEqual(next.bottom.ids,['terminal:c','terminal:a','terminal:b'])
 assert.equal(next.bottom.active,before.bottom.active)
 assert.deepEqual(next.routes,before.routes)
 assert.deepEqual(state,before)
 assert.strictEqual(reorderRoute(next,'terminal:a','editor'),next)
 assert.strictEqual(reorderRoute(next,'missing','terminal:a'),next)
 assert.strictEqual(reorderRoute(next,'terminal:a','terminal:a'),next)
})

test('split layout adds a second distinct content route and restores focus/ratio without changing ownership',async()=>{
 const {emptyShell,openRoute,activateRoute,splitContent,restoreShell}=await api
 let state=openRoute(openRoute(emptyShell(),route('editor'),'right'),route('review'),'right');state=activateRoute(state,'editor')
 const before=snapshot(state);state=splitContent(state,'review');assert.deepEqual(state.content.ids,['editor','review']);assert.equal(state.content.active,'editor');assert.deepEqual(state.split,{secondary:'review',ratio:.5,focus:'secondary'});assert.deepEqual(before.content,{ids:['editor','review'],active:'editor',open:true})
 state={...state,split:{...state.split,ratio:.6}};assert.deepEqual(restoreShell(JSON.stringify(state)),state);assert.equal(state.routes.length,2)
})

test('split activation focuses existing slots and replaces only the focused slot for another route',async()=>{
 const {emptyShell,openRoute,activateRoute,splitContent}=await api
 let state=openRoute(openRoute(emptyShell(),route('editor'),'right'),route('review'),'right');state=splitContent(activateRoute(state,'editor'),'review')
 state=openRoute(state,route('browser'));assert.equal(state.content.active,'editor');assert.equal(state.split.secondary,'browser');assert.equal(state.split.focus,'secondary')
 state=activateRoute(state,'editor');assert.equal(state.split.focus,'primary');assert.equal(state.split.secondary,'browser')
 state=activateRoute(state,'review');assert.equal(state.content.active,'review');assert.equal(state.split.secondary,'browser')
 state=activateRoute(state,'browser');assert.equal(state.split.focus,'secondary');assert.equal(state.content.active,'review');assert.equal(new Set(state.content.ids).size,state.routes.length)
})

test('closing a visible split route merges and retains its survivor, hidden closes preserve split',async()=>{
 const {emptyShell,openRoute,activateRoute,splitContent,removeRoute,mergeContent}=await api
 let state=emptyShell();for(const kind of ['editor','review','browser'])state=openRoute(state,route(kind),'right');state=splitContent(activateRoute(state,'editor'),'review')
 const hidden=removeRoute(state,'browser');assert.deepEqual(hidden.split,state.split)
 const first=removeRoute(state,'editor');assert.equal(first.content.active,'review');assert.equal(first.split,undefined)
 const second=removeRoute(state,'review');assert.equal(second.content.active,'editor');assert.equal(second.split,undefined)
 const merged=mergeContent(state);assert.equal(merged.content.active,'review');assert.equal(merged.split,undefined);assert.equal(state.content.active,'editor');assert.equal(state.split.secondary,'review')
})

test('moving a bottom terminal into split has one route/session owner and moving back merges',async()=>{
 const {emptyShell,openRoute,splitContent}=await api
 const a=terminal('a'),b=terminal('b');let state=openRoute(openRoute(openRoute(emptyShell(),route('editor'),'right'),a,'bottom'),b,'bottom')
 state=splitContent(state,a.id);assert.equal(state.split.secondary,a.id);assert.deepEqual(state.bottom.ids,[b.id]);assert.deepEqual(state.content.ids,['editor',a.id]);assert.equal(state.routes.filter(route=>route.sessionId==='a').length,1)
 state=openRoute(state,a,'bottom');assert.equal(state.split,undefined);assert.deepEqual(state.content.ids,['editor']);assert.deepEqual(state.bottom.ids,[b.id,a.id]);assert.equal(state.routes.filter(route=>route.sessionId==='a').length,1)
})

test('restore rejects duplicated or foreign split ownership and clamps persisted geometry',async()=>{
 const {restoreShell}=await api
 const saved=envelope({routes:[route('editor'),route('review'),terminal('a')],content:{ids:['editor','review'],active:'editor',open:true},bottom:{ids:['terminal:a'],active:'terminal:a',open:true}})
 for(const secondary of ['editor','terminal:a','missing'])assert.equal(restoreShell(JSON.stringify({...saved,split:{secondary,ratio:.5,focus:'secondary'}})).split,undefined)
 assert.deepEqual(restoreShell(JSON.stringify({...saved,split:{secondary:'review',ratio:99,focus:'invalid'}})).split,{secondary:'review',ratio:.75,focus:'primary'})
 assert.deepEqual(restoreShell(JSON.stringify({...saved,split:{secondary:'review',ratio:null,focus:'secondary'}})).split,{secondary:'review',ratio:.5,focus:'secondary'})
})

test('four content areas retain distinct objects, bounded geometry and focused replacement',async()=>{
 const {emptyShell,openContentArea,contentAreas,contentFocus,activateRoute,restoreShell}=await api
 let state=emptyShell();for(const kind of ['editor','review','browser','apps'])state=openContentArea(state,route(kind))
 assert.deepEqual(contentAreas(state),['editor','review','browser','apps']);assert.equal(contentFocus(state),'apps');assert.equal(state.routes.length,4)
 const before=snapshot(state);assert.strictEqual(openContentArea(state,terminal('overflow')),state)
 state=activateRoute(state,'browser');assert.deepEqual(contentAreas(state),contentAreas(before));assert.equal(contentFocus(state),'browser')
 state={...state,split:{...state.split,ratio:.6,rowRatio:.4,lowerRatio:.7}};assert.deepEqual(restoreShell(JSON.stringify(state)),state)
 state=activateRoute({...state,routes:[...state.routes,terminal('replacement')],content:{...state.content,ids:[...state.content.ids,'terminal:replacement']}},'terminal:replacement');assert.deepEqual(contentAreas(state),['editor','review','terminal:replacement','apps']);assert.equal(contentFocus(state),'terminal:replacement');assert.deepEqual(contentAreas(before),['editor','review','browser','apps'])
})

test('collapsing an area preserves its route and shrinking four regions repairs focus',async()=>{
 const {emptyShell,openContentArea,contentAreas,contentFocus,collapseContentArea,removeRoute}=await api
 let state=emptyShell();for(const kind of ['editor','review','browser','apps'])state=openContentArea(state,route(kind))
 state=collapseContentArea(state,'review');assert.deepEqual(contentAreas(state),['editor','browser','apps']);assert.equal(state.routes.length,4);assert.equal(contentFocus(state),'apps')
 state=removeRoute(state,'editor');assert.deepEqual(contentAreas(state),['browser','apps']);assert.equal(state.split.others,undefined);assert.equal(contentFocus(state),'apps')
 state=collapseContentArea(state,'apps');assert.equal(state.split,undefined);assert.equal(state.content.active,'browser');assert.ok(state.routes.some(route=>route.id==='apps'))
})

test('four area restore removes invalid extra ownership and clamps row/column ratios',async()=>{
 const {emptyShell,openContentArea,restoreShell,contentAreas}=await api;let state=emptyShell();for(const kind of ['editor','review','browser','apps'])state=openContentArea(state,route(kind))
 const restored=restoreShell(JSON.stringify({...state,split:{...state.split,others:['editor','browser','browser','missing','apps','terminal:fake'],rowRatio:99,lowerRatio:-5}}));assert.deepEqual(contentAreas(restored),['editor','review','browser','apps']);assert.equal(restored.split.rowRatio,.75);assert.equal(restored.split.lowerRatio,.25);assert.equal(new Set(restored.content.ids).size,restored.routes.length)
})
