const {test}=require('node:test'),assert=require('node:assert/strict')
const {fileReference}=require('../src/lib/file-reference.ts')
test('local references preserve Unicode, spaces, absolute paths and source locations',()=>{
 for(const [href,path,line,column]of [
  ['AI%E8%A1%8C%E4%B8%9A%20%E8%B6%8B%E5%8A%BF.pptx','AI行业 趋势.pptx'],
  ['/Users/example/source.rs:138:2','/Users/example/source.rs',138,2],
  ['./source.ts#L12C3-L18','./source.ts',12,3],
  ['file:///Users/example/hello%20world.md','/Users/example/hello world.md'],
  ['@root/extra/中文.txt','@root/extra/中文.txt'],
 ])assert.deepEqual(fileReference(href),{path,line,column})
})
test('external and dangerous protocols cannot become local file actions',()=>{
 for(const href of ['https://example.com/a.pptx','javascript:alert(1)','data:text/html,<script>','sandbox:/mnt/data/file.pptx','file://evil/share/file','file:///tmp/a?query=x','%6aavascript%3Aalert(1)','//evil/file.txt','%00file.txt','/tmp/a:0','text with no file'])assert.equal(fileReference(href),null,href)
})
