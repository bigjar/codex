// Tencent wire shapes on an owned loopback origin. No live registry or scripts.
const http=require('node:http'),assert=require('node:assert/strict'),{once}=require('node:events')
function zip(files){const local=[],central=[];let offset=0;const crc=bytes=>{let value=0xffffffff;for(const byte of bytes){value^=byte;for(let bit=0;bit<8;bit++)value=(value>>>1)^((value&1)?0xedb88320:0)}return(value^0xffffffff)>>>0};for(const [raw,text]of Object.entries(files)){const name=Buffer.from(raw),bytes=Buffer.from(text),sum=crc(bytes),head=Buffer.alloc(30);head.writeUInt32LE(0x04034b50);head.writeUInt16LE(20,4);head.writeUInt32LE(sum,14);head.writeUInt32LE(bytes.length,18);head.writeUInt32LE(bytes.length,22);head.writeUInt16LE(name.length,26);local.push(head,name,bytes);const index=Buffer.alloc(46);index.writeUInt32LE(0x02014b50);index.writeUInt16LE(20,4);index.writeUInt16LE(20,6);index.writeUInt32LE(sum,16);index.writeUInt32LE(bytes.length,20);index.writeUInt32LE(bytes.length,24);index.writeUInt16LE(name.length,28);index.writeUInt32LE(offset,42);central.push(index,name);offset+=head.length+name.length+bytes.length}const table=Buffer.concat(central),end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(central.length/2,8);end.writeUInt16LE(central.length/2,10);end.writeUInt32LE(table.length,12);end.writeUInt32LE(offset,16);return Buffer.concat([...local,table,end])}
async function start(){
 const state={failCatalog:false,requests:[]}
 const item=(slug='audit',name='审查技能')=>({slug,name,namespace:{handle:'demo'},description:'从证据审查当前项目，附带脚本与参考文档。',version:'1.0.0',category:'office',labels:{requires_api_key:'false'},publisher:{name:'Fixture publisher'}})
 const server=http.createServer((req,res)=>{
  const url=new URL(req.url,'http://fixture.test');res.setHeader('content-type','application/json')
  if(url.pathname==='/__fixture/state'){
   if(req.method==='POST'){let body='';req.on('data',b=>body+=b);req.on('end',()=>{state.failCatalog=!!JSON.parse(body).failCatalog;res.end(JSON.stringify(state))})}else res.end(JSON.stringify(state));return
  }
  assert.equal(req.headers.authorization,undefined);state.requests.push(url.pathname+url.search)
  if(url.pathname==='/api/v1/categories'){res.end(JSON.stringify({items:[{key:'office',name:'办公效率',active:true,sortOrder:10},{key:'dev',name:'开发编程',active:true,sortOrder:20}]}));return}
  if(url.pathname==='/api/skills'){
   if(state.failCatalog){res.writeHead(503);res.end('{}');return}
   const keyword=url.searchParams.get('keyword')||'',category=url.searchParams.get('category'),page=Number(url.searchParams.get('page'))
   let skills=Array.from({length:24},(_,i)=>i===0?item():item('sample-'+i,'示例技能 '+i)),total=25
   if(page===2)skills=[item('next-page','下一页技能')]
   if(category==='dev'){skills=[item('developer','开发技能')];total=1}
   if(keyword){skills=keyword==='fresh'?[item('fresh','当前搜索结果')]:keyword==='stale'?[item('stale','过期搜索结果')]:keyword==='missing'?[]:[item()];total=skills.length}
   const send=()=>{if(!res.destroyed)res.end(JSON.stringify({code:0,data:{skills,total}}))};if(keyword==='stale')setTimeout(send,1200);else send();return
  }
  if(url.pathname.startsWith('/api/v1/skills/')){
   const slug=url.pathname.split('/').at(-1);assert.equal(url.searchParams.get('namespace'),'demo');const entry=item(slug,slug==='developer'?'开发技能':'审查技能')
   res.end(JSON.stringify({namespace:entry.namespace,skill:{slug,displayName:entry.name,summary:entry.description,category:entry.category,overviewMd:'# 使用说明\n根据项目事实审查。<script>throw Error("untrusted script")</script>',labels:entry.labels},publisher:entry.publisher,latestVersion:{version:'1.0.0',changelog:'Initial package'}}));return
  }
  if(url.pathname==='/api/v1/download'){assert.equal(url.searchParams.get('namespace'),'demo');assert.equal(url.searchParams.get('version'),'1.0.0');res.writeHead(302,{location:'/archive.zip?slug='+url.searchParams.get('slug')});res.end();return}
  if(url.pathname==='/archive.zip'){const slug=url.searchParams.get('slug');res.setHeader('content-type','application/zip');res.end(zip({'SKILL.md':`---\nname: ${slug}\ndescription: Audit from evidence\n---\nRead references/guide.md and scripts/helper.sh.`,'_meta.json':JSON.stringify({slug,version:'1.0.0'}),'references/guide.md':'Fixture guidance','scripts/helper.sh':'#!/bin/sh\ntouch SHOULD_NEVER_RUN\n'}));return}
  res.writeHead(404);res.end('{}')
 })
 server.listen(0,'127.0.0.1');await once(server,'listening')
 return {origin:`http://127.0.0.1:${server.address().port}`,close:()=>new Promise(resolve=>server.close(resolve))}
}
module.exports={start}
