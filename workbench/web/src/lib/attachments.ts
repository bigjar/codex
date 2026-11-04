import {devApi,devBody,type DevScope} from './developer'
export type AttachmentRef={id:string}
export type Attachment=AttachmentRef&{name:string;kind:'image'|'text'|'document';mime_type:string;size:number;digest:string}
export const attachmentRefs=(items:AttachmentRef[])=>items.map(({id})=>({id}))
export async function uploadAttachments(scope:DevScope,files:File[]):Promise<Attachment[]>{
 if(!files.length||files.length>5)throw Error('请选择1–5个附件')
 const data=await Promise.all(files.map(async file=>{if(file.size>5_000_000)throw Error('文档上限5 MB，图片上限2 MB，文本上限1 MB');const encoded=await new Promise<string>((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(String(reader.result).split(',')[1]);reader.onerror=()=>reject(Error('读取附件失败'));reader.readAsDataURL(file)});return {name:file.name,data:encoded}}))
 return (await devApi(scope,'attachments',devBody(scope,{files:data}))).attachments
}
