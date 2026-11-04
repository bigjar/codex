import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import {createRequire} from 'node:module'
import {dirname,join,resolve,sep,extname} from 'node:path'
import {readFileSync,readdirSync,statSync,realpathSync} from 'node:fs'

// Keep PDF fonts/CMaps/decoders local for packaged, offline document previews.
const pdfRoot=realpathSync(dirname(createRequire(import.meta.url).resolve('pdfjs-dist/package.json')))
const pdfAssets=['cmaps','standard_fonts','wasm']
const pdfContentType=(file:string)=>extname(file)==='.wasm'?'application/wasm':'application/octet-stream'
// Deterministic stored ZIP: the extension is built only from checked local source,
// with no registry/download step or generated archive among source receipt inputs.
function extensionArchive(){
 const root=new URL('./public/browser-extension/',import.meta.url),local:Buffer[]=[],central:Buffer[]=[];let offset=0
 const crc32=(bytes:Buffer)=>{let crc=0xffffffff;for(const byte of bytes){crc^=byte;for(let bit=0;bit<8;bit++)crc=(crc>>>1)^((crc&1)?0xedb88320:0)}return (crc^0xffffffff)>>>0}
 for(const entry of readdirSync(root,{withFileTypes:true}).sort((a,b)=>a.name.localeCompare(b.name))){
  if(!entry.isFile())throw Error('Extension inputs must be regular files')
  const name=Buffer.from(entry.name),bytes=readFileSync(new URL(entry.name,root)),crc=crc32(bytes)
  const header=Buffer.alloc(30);header.writeUInt32LE(0x04034b50);header.writeUInt16LE(20,4);header.writeUInt16LE(0x800,6);header.writeUInt16LE(33,12);header.writeUInt32LE(crc,14);header.writeUInt32LE(bytes.length,18);header.writeUInt32LE(bytes.length,22);header.writeUInt16LE(name.length,26)
  local.push(header,name,bytes)
  const index=Buffer.alloc(46);index.writeUInt32LE(0x02014b50);index.writeUInt16LE(20,4);index.writeUInt16LE(20,6);index.writeUInt16LE(0x800,8);index.writeUInt16LE(33,14);index.writeUInt32LE(crc,16);index.writeUInt32LE(bytes.length,20);index.writeUInt32LE(bytes.length,24);index.writeUInt16LE(name.length,28);index.writeUInt32LE(offset,42);central.push(index,name);offset+=header.length+name.length+bytes.length
 }
 const table=Buffer.concat(central),end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(central.length/2,8);end.writeUInt16LE(central.length/2,10);end.writeUInt32LE(table.length,12);end.writeUInt32LE(offset,16)
 return Buffer.concat([...local,table,end])
}
function localBrowserExtension(){return {name:'local-browser-extension',generateBundle(this:{emitFile:(asset:{type:'asset';fileName:string;source:Buffer})=>unknown}){this.emitFile({type:'asset',fileName:'browser-extension.zip',source:extensionArchive()})},configureServer(server:import('vite').ViteDevServer){server.middlewares.use('/browser-extension.zip',(_req,res)=>{res.setHeader('Content-Type','application/zip');res.setHeader('Cache-Control','no-store');res.end(extensionArchive())})}}}
function localPdfAssets(){return {name:'local-pdf-assets',generateBundle(this:{emitFile:(asset:{type:'asset';fileName:string;source:Buffer})=>unknown}){for(const folder of pdfAssets){if(realpathSync(join(pdfRoot,folder))!==join(pdfRoot,folder))throw Error('PDF resource directory redirects');const walk=(dir:string,prefix:string)=>{for(const entry of readdirSync(dir,{withFileTypes:true})){const file=join(dir,entry.name),name=`${prefix}/${entry.name}`;if(entry.isDirectory())walk(file,name);else if(entry.isFile())this.emitFile({type:'asset',fileName:name,source:readFileSync(file)})}};walk(join(pdfRoot,folder),`pdf-assets/${folder}`)}},configureServer(server:import('vite').ViteDevServer){server.middlewares.use('/pdf-assets',(req,res,next)=>{try{const raw=decodeURIComponent((req.url||'').split('?')[0]),file=resolve(pdfRoot,'.'+raw);if(!pdfAssets.some(folder=>file.startsWith(join(pdfRoot,folder)+sep))||!statSync(file).isFile()){res.statusCode=404;res.end();return}const real=realpathSync(file);if(!pdfAssets.some(folder=>real.startsWith(join(pdfRoot,folder)+sep))){res.statusCode=403;res.end();return}res.setHeader('Content-Type',pdfContentType(real));res.end(readFileSync(real))}catch{next()}})}}}

export default defineConfig({
  plugins: [react(),localPdfAssets(),localBrowserExtension()],
  server: {
    host: '127.0.0.1',
    port: 5175,
    strictPort: true,
    proxy: {
      '/api': 'http://127.0.0.1:8001',
    },
  },
  preview: {
    host: '127.0.0.1',
    port: 5175,
    strictPort: true,
  },
})
