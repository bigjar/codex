import { randomUUID } from 'node:crypto'
import type { CDPSession, Page } from 'playwright'

export const viewport = { width: 1280, height: 800 }

// Frame bytes remain transient. Viewing never snapshots DOM or changes model refs.
export class PageView {
  id = randomUUID()
  private changedAt = Date.now() / 1000
  private sequence = 0
  private frame?: { sequence: number; image: string; view_id: string }
  private presented=new Map<number,{sequence:number;image:string;view_id:string}>()
  private cdp?: CDPSession
  private starting?: Promise<void>
  private capturing?: Promise<void>
  private lastViewed = 0
  private disposed = false
  private viewport={...viewport}
  private idle = setInterval(() => {
    if (this.cdp && Date.now() - this.lastViewed > 3000) void this.stop()
  }, 2000).unref()

  constructor(readonly page: Page) {
    page.on('framenavigated', frame => { if (frame === page.mainFrame()) this.invalidate() })
    page.on('close', () => { void this.dispose() })
  }
  async dimensions(){
    const size=this.page.viewportSize()??await this.page.evaluate(()=>({width:window.innerWidth,height:window.innerHeight}))
    if(!Number.isInteger(size.width)||!Number.isInteger(size.height)||size.width<1||size.height<1||size.width>16384||size.height>16384)throw Error('Unsupported browser viewport')
    if(size.width!==this.viewport.width||size.height!==this.viewport.height){this.viewport=size;this.invalidate()}
    return {...this.viewport}
  }
  invalidate() {
    this.id = randomUUID()
    this.changedAt = Date.now() / 1000
    this.frame = undefined
    this.presented.clear()
  }
  async read(after?: number) {
    const size=await this.dimensions()
    this.lastViewed = Date.now()
    if (!this.cdp && !this.starting) {
      this.starting = this.start().finally(() => { this.starting = undefined })
    }
    await this.starting
    if(!this.frame && !this.capturing) {
      const id=this.id
      this.capturing=this.page.screenshot({type:'jpeg',quality:65,timeout:2000}).then(bytes=>{
        if(!this.disposed && id===this.id && bytes.length<=1_100_000 && !this.frame)this.frame={sequence:++this.sequence,image:bytes.toString('base64'),view_id:id}
      }).finally(()=>{this.capturing=undefined})
    }
    await this.capturing
    const frame = this.frame
    if(frame&&frame.view_id===this.id){this.presented.set(frame.sequence,frame);if(this.presented.size>8)this.presented.delete(this.presented.keys().next().value!)}
    return { open: true, url: this.page.url().slice(0,8192), title: (await this.page.title()).slice(0,300), ...size, view_id: this.id,
      frame_seq: frame?.sequence, ...(frame && frame.view_id === this.id && frame.sequence !== after ? {image: frame.image} : {}) }
  }
  freeze(viewId:string,sequence:number){
    const frame=this.presented.get(sequence)
    if(this.disposed||viewId!==this.id||frame?.view_id!==viewId)throw Error('Displayed browser frame expired; wait for a new frame')
    return {open:true,url:this.page.url().slice(0,8192),view_id:viewId,frame_seq:sequence,mime_type:'image/jpeg',...this.viewport,image:frame.image}
  }
  private async start() {
    const cdp = await this.page.context().newCDPSession(this.page)
    if (this.disposed) { await cdp.detach(); return }
    this.cdp = cdp
    cdp.on('Page.screencastFrame', event => {
      void cdp.send('Page.screencastFrameAck', { sessionId: event.sessionId }).catch(() => {})
      if (this.cdp !== cdp || this.disposed || (event.metadata.timestamp ?? 0) < this.changedAt || event.data.length > 1_500_000) return
      this.frame = {sequence: ++this.sequence, image: event.data, view_id: this.id}
    })
    try {
      await cdp.send('Page.startScreencast', {format: 'jpeg', quality: 65, maxWidth: viewport.width, maxHeight: viewport.height, everyNthFrame: 1})
    } catch (error) { await this.stop(); throw error }
  }
  private async stop() {
    const cdp = this.cdp
    this.cdp = undefined
    this.frame = undefined
    await cdp?.detach().catch(() => {})
  }
  async dispose() { this.disposed = true; this.presented.clear();clearInterval(this.idle); await this.stop() }
}
