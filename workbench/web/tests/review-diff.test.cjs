const {test}=require('node:test'),assert=require('node:assert/strict')
const {registerHooks}=require('node:module')
registerHooks({resolve(specifier,context,next){return next(specifier==='./developer'&&context.parentURL?.endsWith('/review-diff.ts')?'./developer.ts':specifier,context)}})
const {diffLines}=require('../src/lib/developer.ts'),{patchRows,splitPatch,patchMetrics,changedWords,changedSize}=require('../src/lib/review-diff.ts')
test('payload resembling file headers stays inside its declared hunk',()=>{
 const patch='diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1,2 +1,2 @@\n--- removed\n+++ added\n context\n'
 const rows=diffLines(patch).filter(row=>row.kind!=='header')
 assert.deepEqual(rows,[{text:'--- removed',kind:'delete',old:1},{text:'+++ added',kind:'add',next:1},{text:' context',kind:'context',old:2,next:2}])
 assert.deepEqual(patchMetrics(patch),{additions:1,deletions:1})
 assert.equal(splitPatch(patchRows(patch))[1].old.text,'--- removed')
})
test('hunk counters handle zero ranges, multiple files and missing trailing newline',()=>{
 const patch='--- /dev/null\n+++ b/new\n@@ -0,0 +1,2 @@\n+first\n+last\n\\ No newline at end of file\ndiff --git a/old b/old\n--- a/old\n+++ /dev/null\n@@ -7,1 +0,0 @@\n-old\n'
 const rows=diffLines(patch).filter(row=>row.kind!=='header')
 assert.deepEqual(rows.map(row=>[row.kind,row.old,row.next]),[['add',undefined,1],['add',undefined,2],['delete',7,undefined]])
 assert.deepEqual(changedSize(patch),{changedBytes:14,maxChangedLineBytes:6})
})
test('word ranges preserve whitespace, punctuation and Unicode without replacing text',()=>{
 const result=changedWords('const before = "旧值"','const after = "新值"')
 assert.ok(result.old.length&&result.next.length)
 assert.deepEqual(changedWords('same','same'),{old:[],next:[]})
 const large=changedWords('x'.repeat(100001),'y'.repeat(100001));assert.deepEqual(large.old,[[0,100001]]);assert.deepEqual(large.next,[[0,100001]])
})
