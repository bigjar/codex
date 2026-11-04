import fs from 'node:fs'
import path from 'node:path'
import {randomUUID} from 'node:crypto'
import type {BrowserContext, Download} from 'playwright'

export type SavedDownload={id:string;name:string;url:string;status:'receiving'|'ready'|'failed';size?:number;error?:string;created_at:string}
const maxBytes=10_000_000

// Only the host-selected private directory is used. No system browser profile,
// caller-selected filename or website-supplied path can escape this boundary.
export class BrowserStorage {
  readonly root?:string
  constructor(root=process.env.WORKBENCH_BROWSER_DATA_DIR){
    if(!root)return
    if(!path.isAbsolute(root))throw Error('Browser data directory must be absolute')
    fs.mkdirSync(root,{recursive:true,mode:0o700})
    if(fs.lstatSync(root).isSymbolicLink())throw Error('Browser data directory cannot be a link')
    this.root=fs.realpathSync(root)
    fs.chmodSync(this.root,0o700)
  }
  directory(session:string){
    if(!this.root)return undefined
    const dir=path.join(this.root,session)
    fs.mkdirSync(dir,{mode:0o700,recursive:true})
    if(fs.lstatSync(dir).isSymbolicLink()||fs.realpathSync(dir)!==dir)throw Error('Browser session directory changed')
    return dir
  }
  private read(session:string,name:string,max=maxBytes):Buffer|undefined {
    const dir=this.directory(session);if(!dir)return
    const file=path.join(dir,name)
    if(!fs.existsSync(file))return
    const stat=fs.lstatSync(file)
    if(!stat.isFile()||stat.isSymbolicLink()||stat.size>max)throw Error('Invalid browser state file')
    const fd=fs.openSync(file,fs.constants.O_RDONLY|(fs.constants.O_NOFOLLOW??0))
    try{const bytes=fs.readFileSync(fd);if(bytes.length>max)throw Error('Browser state is too large');return bytes}finally{fs.closeSync(fd)}
  }
  private write(session:string,name:string,value:unknown){
    const dir=this.directory(session);if(!dir)return
    const data=JSON.stringify(value);if(Buffer.byteLength(data)>maxBytes)throw Error('Browser state is too large')
    const temporary=path.join(dir,randomUUID()+'.tmp')
    try{fs.writeFileSync(temporary,data,{flag:'wx',mode:0o600});fs.renameSync(temporary,path.join(dir,name))}finally{fs.rmSync(temporary,{force:true})}
  }
  state(session:string){const bytes=this.read(session,'state.json');return bytes?JSON.parse(bytes.toString()):undefined}
  async save(session:string,context:BrowserContext){
    if(this.root)this.write(session,'state.json',await context.storageState({indexedDB:true}))
  }
  downloads(session:string):SavedDownload[]{
    const bytes=this.read(session,'downloads.json');if(!bytes)return []
    const items:SavedDownload[]=JSON.parse(bytes.toString())
    if(!Array.isArray(items)||items.length>100||items.some(i=>!/^[-a-zA-Z0-9_]{1,160}$/.test(i.id)))throw Error('Invalid download registry')
    return items.map(i=>i.status==='receiving'?{...i,status:'failed',error:'Service restarted before download confirmation'}:i)
  }
  saveDownloads(session:string,items:SavedDownload[]){this.write(session,'downloads.json',items)}
  async receive(session:string,download:Download,item:SavedDownload){
    const dir=this.directory(session)
    if(!dir){await download.cancel();throw Error('Downloads require private browser storage')}
    const temporary=path.join(dir,item.id+'.part'),destination=path.join(dir,item.id+'.download')
    let received=0
    const deadline=setTimeout(()=>{void download.cancel().catch(()=>{})},30000)
    try{
      const stream=await download.createReadStream();if(!stream)throw Error('Download stream unavailable')
      const fd=fs.openSync(temporary,'wx',0o600)
      try{for await(const chunk of stream){received+=chunk.length;if(received>maxBytes){await download.cancel();throw Error('Download exceeds 10 MB')};let offset=0;while(offset<chunk.length){const written=fs.writeSync(fd,chunk,offset,chunk.length-offset);if(!written)throw Error('Download file could not be written');offset+=written}}}finally{fs.closeSync(fd)}
      const failure=await download.failure();if(failure)throw Error(failure)
      fs.renameSync(temporary,destination);item.status='ready';item.size=received
    }catch(error){item.status='failed';item.error=(error instanceof Error?error.message:String(error)).slice(0,500)}
    finally{clearTimeout(deadline);fs.rmSync(temporary,{force:true})}
  }
  download(session:string,item:SavedDownload){
    if(item.status!=='ready')throw Error('Download is not ready')
    const bytes=this.read(session,item.id+'.download')
    if(!bytes||bytes.length!==item.size)throw Error('Download file changed')
    return bytes
  }
  removeDownload(session:string,item:SavedDownload){const dir=this.directory(session);if(dir)fs.rmSync(path.join(dir,item.id+'.download'),{force:true})}
  clear(session:string){
    const dir=this.directory(session);if(!dir)return
    const items=this.downloads(session)
    // No recursive deletion: only owned state and registered download files.
    for(const name of ['state.json','downloads.json'])fs.rmSync(path.join(dir,name),{force:true})
    for(const item of items)this.removeDownload(session,item)
  }
}
