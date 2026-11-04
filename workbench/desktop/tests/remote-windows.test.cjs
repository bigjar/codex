const {test}=require('node:test'),assert=require('node:assert/strict')
const {verifiedConnection,flushRemote}=require('../src/remote-windows.cjs')
test('remote windows bind current host/generation/origin and never accept renderer names or arbitrary URLs',()=>{
 const generation='remote-session-'+'1'.repeat(32),hostname='nexus-remote-'+require('node:crypto').createHash('sha256').update(generation).digest('hex').slice(0,32)+'.localhost'
 const connection={profile_id:'p',host_id:'host',generation,origin:`http://${hostname}:1234`},profiles=[{id:'p',name:'Reviewed',connection}]
 const checked=verifiedConnection({...connection,url:connection.origin+'/?ticket=secret',name:'untrusted'},profiles)
 assert.equal(checked.name,'Reviewed');assert.equal(checked.origin,connection.origin);assert.equal(checked.key.length,64)
 for(const override of [{host_id:'other'},{generation:'old'},{origin:`http://${hostname}:9999`},{origin:'http://127.0.0.1:1234'},{origin:'http://nexus-remote-'+'0'.repeat(32)+'.localhost:1234'},{url:connection.origin.replace('http://','http://user:secret@')},{url:connection.origin+'/api/health'},{url:connection.origin+'/?ticket=a&ticket=b'},{url:'https://evil.invalid/'},{url:connection.origin+'/#x'},{url:connection.origin+'/?untrusted=1'}])assert.throws(()=>verifiedConnection({...connection,...override},profiles))
 assert.throws(()=>verifiedConnection(connection,[]))
})
test('remote close flushes the current renderer and refuses to discard failed drafts',async()=>{
 let script
 assert.equal(await flushRemote({isDestroyed:()=>false,webContents:{executeJavaScript:async value=>{script=value;return true}}}),true)
 assert.match(script,/nexusFlushDrafts/)
 assert.equal(await flushRemote({isDestroyed:()=>false,webContents:{executeJavaScript:async()=>false}}),false)
 assert.equal(await flushRemote({isDestroyed:()=>false,webContents:{executeJavaScript:async()=>{throw Error('offline')}}}),false)
 assert.equal(await flushRemote({isDestroyed:()=>true}),true)
})
test('nested native windows bind the full unique host ancestry and live parent generation',()=>{
 const {createHash}=require('node:crypto'),ids=['11111111-1111-4111-8111-111111111111','22222222-2222-4222-8222-222222222222','33333333-3333-4333-8333-333333333333'],parentGen='remote-session-'+'a'.repeat(32),childGen='remote-session-'+'b'.repeat(32),origin=gen=>'http://nexus-remote-'+createHash('sha256').update(gen).digest('hex').slice(0,32)+'.localhost:12500'
 const parent={id:'parent',name:'Parent',connection:{profile_id:'parent',generation:parentGen,host_id:ids[1],origin:origin(parentGen),lineage:ids.slice(0,2)}},child={id:'nested-child',name:'Child',connection:{profile_id:'nested-child',generation:childGen,host_id:ids[2],origin:origin(childGen),lineage:ids,parent_profile_id:'parent',parent_generation:parentGen}},value={...child.connection,url:origin(childGen)+'/?ticket=owned'}
 assert.equal(verifiedConnection(value,[parent,child]).origin,origin(childGen))
 for(const connection of [{...child.connection,parent_generation:'stale'},{...child.connection,parent_profile_id:'foreign'},{...child.connection,lineage:[ids[0],ids[0],ids[2]]},{...child.connection,lineage:[ids[1],ids[0],ids[2]]},{...child.connection,lineage:undefined}])assert.throws(()=>verifiedConnection({...connection,url:value.url},[parent,{...child,connection}]))
 assert.throws(()=>verifiedConnection({...value,lineage:[ids[0],ids[2]]},[parent,child]))
})
