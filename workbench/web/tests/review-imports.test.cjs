const {test}=require('node:test'),assert=require('node:assert/strict')
const {importOnlyHunks}=require('../src/lib/review-imports.ts')
function rows(oldContent,newContent){return [...oldContent.trimEnd().split('\n').map((text,index)=>({text:'-'+text,kind:'delete',old:index+1,index,hunk:10})),...newContent.trimEnd().split('\n').map((text,index)=>({text:'+'+text,kind:'add',next:index+1,index:index+100,hunk:10}))]}
function hidden(path,oldContent,newContent,extra={}){return [...importOnlyHunks(rows(oldContent,newContent),{path,oldContent,newContent,...extra})]}
test('multiline top-level imports and trailing comments use the actual TypeScript syntax tree',()=>{
 const old="import {\n  first,\n  second\n} from 'before'; // former module\n",next="import {\n  first,\n  third\n} from 'after'; /* new module */\n"
 assert.deepEqual(hidden('src/test.ts',old,next),[10])
 assert.deepEqual(hidden('src/test.ts',"import a from 'a'; const value=1\n","import b from 'b'; const value=1\n"),[])
 assert.deepEqual(hidden('src/test.ts',"const a=require('a')\n","const b=require('b')\n"),[])
})
test('mixed code hunks and unsupported languages retain every changed line',()=>{
 assert.deepEqual(hidden('src/test.ts',"import a from 'a'\nconst value=1\n","import b from 'b'\nconst value=2\n"),[])
 assert.deepEqual(hidden('main.cpp','#include <first>\n','#include <second>\n'),[])
 assert.deepEqual(hidden('main.go','import "first"\n','import "second"\n'),[10])
 assert.deepEqual(hidden('Main.java','import first.Type;\n','import second.Type;\n'),[10])
})
test('Python imports and Rust private use/extern crate follow their parser node kinds',()=>{
 assert.deepEqual(hidden('main.py','from first import name\n','from second import name\n'),[10])
 assert.deepEqual(hidden('lib.rs','use first::Name;\n','use second::Name;\n'),[10])
 assert.deepEqual(hidden('lib.rs','extern crate first;\n','extern crate second;\n'),[10])
 assert.deepEqual(hidden('lib.rs','pub use first::Name;\n','pub use second::Name;\n'),[])
 assert.deepEqual(hidden('lib.rs','fn f() { use first::Name; }\n','fn f() { use second::Name; }\n'),[])
})
test('partial/new/deleted snapshots and comment anchors preserve import hunks',()=>{
 const old="import a from 'a'\n",next="import b from 'b'\n"
 for(const option of ['partial','added','deleted'])assert.deepEqual(hidden('main.ts',old,next,{[option]:true}),[])
 assert.deepEqual(hidden('main.ts',old,next,{annotations:[{line:1,side:'old'}]}),[])
 assert.deepEqual(hidden('main.ts',old,next,{annotations:[{line:1,side:'new'}]}),[])
 assert.deepEqual(hidden('main.ts',old,next,{annotations:[{line:99,side:'new'}]}),[10])
 assert.deepEqual([...importOnlyHunks(rows(old,next),{path:'main.ts',newContent:next})],[])
})
test('only import-only hunks hide while unrelated hunks and context annotations remain',()=>{
 const old="import a from 'a'\nconst value=1\n",next="import b from 'b'\nconst value=2\n",patch=[{kind:'header',text:'@@ -1,1 +1,1 @@',index:0,hunk:0},{kind:'delete',text:"-import a from 'a'",old:1,index:1,hunk:0},{kind:'add',text:"+import b from 'b'",next:1,index:2,hunk:0},{kind:'header',text:'@@ -2,1 +2,1 @@',index:3,hunk:3},{kind:'delete',text:'-const value=1',old:2,index:4,hunk:3},{kind:'add',text:'+const value=2',next:2,index:5,hunk:3}]
 assert.deepEqual([...importOnlyHunks(patch,{path:'main.ts',oldContent:old,newContent:next})],[0])
 const context=[...patch.slice(0,3),{kind:'context',text:' const value=1',old:2,next:2,index:9,hunk:0}]
 assert.deepEqual([...importOnlyHunks(context,{path:'main.ts',oldContent:old,newContent:next,annotations:[{line:2,side:'old'}]})],[])
})
test('parse errors and the original million-character ceiling remain visible',()=>{
 assert.deepEqual(hidden('main.ts','import { from "before"\n','import { from "after"\n'),[])
 const prefix='//'+'.'.repeat(1_000_000)+'\n';assert.deepEqual(hidden('main.ts',prefix+"import a from 'a'\n",prefix+"import b from 'b'\n"),[])
})
