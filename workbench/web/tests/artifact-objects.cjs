// Real Rust host, native OOXML saves/reopens and Chromium PDF/HTML/Notebook interactions.
const {openContent,waitProject}=require('./ui-navigation.cjs'),{chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),zlib=require('node:zlib')
function crc(bytes){let value=0xffffffff;for(const byte of bytes){value^=byte;for(let i=0;i<8;i++)value=(value>>>1)^((value&1)?0xedb88320:0)}return(value^0xffffffff)>>>0}
function zip(files){let offset=0;const data=[],central=[];for(const[name,text]of Object.entries(files)){const n=Buffer.from(name),b=Buffer.from(text),h=Buffer.alloc(30),c=Buffer.alloc(46);h.writeUInt32LE(0x04034b50);h.writeUInt16LE(20,4);h.writeUInt32LE(crc(b),14);h.writeUInt32LE(b.length,18);h.writeUInt32LE(b.length,22);h.writeUInt16LE(n.length,26);c.writeUInt32LE(0x02014b50);c.writeUInt16LE(20,4);c.writeUInt16LE(20,6);c.writeUInt32LE(crc(b),16);c.writeUInt32LE(b.length,20);c.writeUInt32LE(b.length,24);c.writeUInt16LE(n.length,28);c.writeUInt32LE(offset,42);data.push(h,n,b);central.push(c,n);offset+=h.length+n.length+b.length}const index=Buffer.concat(central),end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(central.length/2,8);end.writeUInt16LE(central.length/2,10);end.writeUInt32LE(index.length,12);end.writeUInt32LE(offset,16);return Buffer.concat([...data,index,end])}
function png(){const chunk=(name,b)=>{const n=Buffer.from(name),h=Buffer.alloc(4),c=Buffer.alloc(4);h.writeUInt32BE(b.length);c.writeUInt32BE(crc(Buffer.concat([n,b])));return Buffer.concat([h,n,b,c])},ihdr=Buffer.alloc(13);ihdr.writeUInt32BE(2);ihdr.writeUInt32BE(2,4);ihdr[8]=8;ihdr[9]=6;return Buffer.concat([Buffer.from('89504e470d0a1a0a','hex'),chunk('IHDR',ihdr),chunk('IDAT',zlib.deflateSync(Buffer.from([0,20,90,180,255,20,90,180,255,0,20,90,180,255,20,90,180,255]))),chunk('IEND',Buffer.alloc(0))])}
function pdf(){const stream='BT /F1 12 Tf 72 720 Td (Select this PDF text) Tj ET',objects=['<< /Type /Catalog /Pages 2 0 R >>','<< /Type /Pages /Kids [3 0 R] /Count 1 >>','<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>','<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',`<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`];let s='%PDF-1.4\n';const offsets=[];objects.forEach((o,n)=>{offsets.push(s.length);s+=`${n+1} 0 obj\n${o}\nendobj\n`});const x=s.length;s+='xref\n0 6\n0000000000 65535 f \n';offsets.forEach(o=>s+=`${String(o).padStart(10,'0')} 00000 n \n`);return s+`trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${x}\n%%EOF\n`}
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use tests/run.cjs artifact-objects with a frozen current host/dist')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'artifact-objects-ui-')),image=png(),types='<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',rel='http://schemas.openxmlformats.org/officeDocument/2006/relationships';
 fs.writeFileSync(path.join(root,'select.pdf'),pdf());fs.writeFileSync(path.join(root,'local.html'),'<h1>Local interactive HTML</h1><button id="counter" onclick="this.textContent=\'Changed locally\'">Change locally</button><output id="parent"></output><output id="network"></output><script>try{parent.escaped=true;document.getElementById("parent").textContent="escaped"}catch{document.getElementById("parent").textContent="Parent isolated"}fetch("/api/threads").then(()=>document.getElementById("network").textContent="network escaped").catch(()=>document.getElementById("network").textContent="Network blocked")</script>');
 fs.writeFileSync(path.join(root,'saved.ipynb'),JSON.stringify({nbformat:4,cells:[{cell_type:'markdown',source:['# Notebook heading'],execution_count:null,outputs:[]},{cell_type:'code',source:['print("saved")'],execution_count:4,outputs:[{output_type:'display_data',data:{'image/png':image.toString('base64'),'text/plain':['Saved pixels']}},{output_type:'display_data',data:{'text/html':['<button onclick="this.textContent=\'Notebook changed\'">Notebook output</button>']}},{output_type:'error',ename:'ValueError',evalue:'Saved error',traceback:['Saved stack']}]}]}));
 fs.writeFileSync(path.join(root,'book.xlsx'),zip({'[Content_Types].xml':types,'xl/workbook.xml':`<workbook xmlns:r="${rel}"><sheets><sheet name="Data" sheetId="1" r:id="r1"/><sheet name="Summary" sheetId="2" r:id="r2"/></sheets></workbook>`,'xl/_rels/workbook.xml.rels':'<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/><Relationship Id="r2" Target="worksheets/sheet2.xml"/></Relationships>','xl/worksheets/sheet1.xml':'<worksheet><cols><col min="1" max="1" width="36" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Month</t></is></c><c r="B1" t="inlineStr"><is><t>Revenue</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Jan</t></is></c><c r="B2"><v>12</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Feb</t></is></c><c r="B3"><v>18</v></c></row><row r="95"><c r="Z95" t="inlineStr"><is><t>Far cell</t></is></c></row></sheetData></worksheet>','xl/worksheets/sheet2.xml':'<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Summary cell</t></is></c></row></sheetData></worksheet>'}));
 fs.writeFileSync(path.join(root,'deck.pptx'),zip({'[Content_Types].xml':types,'ppt/presentation.xml':`<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="${rel}"><p:sldIdLst><p:sldId id="256" r:id="r1"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>`,'ppt/_rels/presentation.xml.rels':'<Relationships><Relationship Id="r1" Target="slides/slide1.xml"/></Relationships>','ppt/slides/slide1.xml':'\uFEFF<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Original slide</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>'}));
 fs.writeFileSync(path.join(root,'report.docx'),zip({'[Content_Types].xml':types,'word/document.xml':'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Original document</w:t></w:r></w:p><w:sectPr/></w:body></w:document>'}));
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})});
 try{
  const page=await browser.newPage({viewport:{width:1600,height:1100}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(15000);await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(page,path.basename(root));await openContent(page,'文件');
  const viewer=page.getByRole('region',{name:'富产物查看器'})
  const tree=page.getByRole('complementary',{name:'工作区文件树',exact:true})
  const open=async name=>{
    if(!await tree.isVisible()){
      const treeButton=viewer.getByRole('button',{name:'切换文件树',exact:true})
      if(await treeButton.isVisible())await treeButton.click()
      else{
        await viewer.getByRole('button',{name:'产物操作',exact:true}).click()
        await page.getByRole('menuitem',{name:'显示文件树',exact:true}).click()
      }
    }
    await tree.locator('.explorer-entry').filter({hasText:name}).click()
    if(name.endsWith('.pptx'))await viewer.locator('.presentation-toolbar').waitFor()
    else if(name.endsWith('.xlsx'))await viewer.locator('.artifact-preview-toolbar').waitFor()
    else if(name.endsWith('.html'))await viewer.getByLabel('HTML 文件工具栏',{exact:true}).waitFor()
    else await viewer.locator('.dev-toolbar strong').filter({hasText:name}).waitFor()
  }
  await open('select.pdf');await viewer.locator('canvas[data-rendered=true]').waitFor();await viewer.locator('.artifact-pdf-text-layer span').first().waitFor();await viewer.locator('.artifact-pdf-text-layer').evaluate(layer=>{const span=layer.querySelector('span'),r=document.createRange();r.selectNodeContents(span);const s=getSelection();s.removeAllRanges();s.addRange(r);layer.dispatchEvent(new MouseEvent('mouseup',{bubbles:true}))});await viewer.getByLabel('PDF选区修改说明').fill('Explain selected text');await viewer.getByLabel('附上PDF选区截图',{exact:true}).check();await viewer.getByRole('button',{name:'引用PDF选区到提问',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.composer textarea')?.value.includes('Explain selected text'));assert.match(await page.locator('.composer textarea').inputValue(),/"page":1/);assert.match(await page.locator('.composer textarea').inputValue(),/"version":"[a-f0-9]{64}"/);await page.locator('.composer').getByRole('button',{name:'预览附件 pdf-page-1-selection.png',exact:true}).waitFor();await page.locator('.composer textarea').fill('');
  await open('saved.ipynb');await viewer.getByRole('heading',{name:'Notebook heading'}).waitFor();await viewer.getByText(/ValueError: Saved error/).waitFor();await viewer.getByAltText('单元2保存的图像').waitFor();const nb=viewer.frameLocator('iframe[title="隔离HTML预览"]');const notebookButton=nb.getByRole('button',{name:'Notebook output'});await notebookButton.evaluate(node=>{
    const document=node.ownerDocument
    if(document.readyState!=='complete')return new Promise(resolve=>document.defaultView.addEventListener('load',resolve,{once:true}))
  });await notebookButton.click();await nb.getByRole('button',{name:'Notebook changed'}).waitFor();
  await open('local.html')
  const local=viewer.frameLocator('iframe[title="隔离HTML预览"]'),htmlToolbar=viewer.getByLabel('HTML 文件工具栏',{exact:true})
  assert.equal(await htmlToolbar.getByRole('button',{name:'文件操作'}).textContent(),'local.html')
  assert.equal(await tree.isVisible(),false)
  assert.equal(await page.getByRole('navigation',{name:'文件路径'}).isVisible(),false)
  assert.equal(await viewer.getByText('本机共享草稿',{exact:true}).isVisible(),false)
  const htmlFrame=viewer.getByTitle('隔离HTML预览'),frameBox=await htmlFrame.boundingBox(),viewerBox=await viewer.boundingBox()
  assert.ok(frameBox.height>480&&frameBox.height>=viewerBox.height-60&&frameBox.width>=viewerBox.width-2,JSON.stringify({frameBox,viewerBox}))
  await local.getByRole('button',{name:'Change locally'}).click()
  await local.getByRole('button',{name:'Changed locally'}).waitFor()
  await local.getByText('Parent isolated',{exact:true}).waitFor()
  await local.getByText('Network blocked',{exact:true}).waitFor()
  assert.equal(await page.evaluate(()=>window.escaped),undefined)
  await htmlToolbar.getByRole('button',{name:'文件操作'}).click()
  await page.getByRole('menuitem',{name:'引用预览选中文字/元素',exact:true}).click()
  await page.waitForFunction(()=>document.querySelector('.composer textarea')?.value.includes('html_dom'))
  assert.match(await page.locator('.composer textarea').inputValue(),/#counter/)
  assert.match(await page.locator('.composer textarea').inputValue(),/Changed locally/)
  await viewer.getByRole('button',{name:'查看HTML源码',exact:true}).click()
  await viewer.locator('.artifact-html pre').getByText(/Local interactive HTML/).waitFor()
  assert.equal(await htmlFrame.isVisible(),false)
  await viewer.getByRole('button',{name:'互动预览',exact:true}).click()
  await local.getByRole('button',{name:'Changed locally'}).waitFor()
  await htmlToolbar.getByRole('button',{name:'文件操作'}).click()
  const pendingDownload=page.waitForEvent('download')
  await page.getByRole('menuitem',{name:'下载原文件',exact:true}).click()
  const download=await pendingDownload
  assert.equal(download.suggestedFilename(),'local.html')
  assert.deepEqual(fs.readFileSync(await download.path()),fs.readFileSync(path.join(root,'local.html')))
  await download.delete()
  await open('book.xlsx');
  const grid=viewer.getByRole('region',{name:'可编辑电子表格'}),viewport=grid.locator('.spreadsheet-viewport'),tabs=grid.getByRole('navigation',{name:'工作表'})
  const firstCell=grid.getByRole('button',{name:'选择 Data A1',exact:true})
  await firstCell.waitFor()
  assert.equal(await firstCell.textContent(),'Month')
  assert.equal(Math.round((await firstCell.boundingBox()).width),256)
  assert.equal(await grid.getByLabel('单元格输入或公式').count(),0)
  assert.equal(await viewer.getByRole('button',{name:'计算公式',exact:true}).count(),0)
  assert.equal(await viewer.getByRole('button',{name:'编辑文字',exact:true}).count(),0)
  const viewBounds=await viewport.boundingBox(),tabsBounds=await tabs.boundingBox()
  assert.ok(tabsBounds.y>=viewBounds.y+viewBounds.height-1)
  assert.ok(viewBounds.height>400,'worksheet uses the file pane height')
  await viewport.evaluate(node=>node.scrollTo(node.scrollWidth,node.scrollHeight))
  await grid.getByRole('button',{name:'选择 Data Z95',exact:true}).waitFor()
  assert.equal(await grid.getByRole('button',{name:'选择 Data Z95',exact:true}).textContent(),'Far cell')
  assert.equal(await firstCell.count(),0,'offscreen cells are not mounted')
  await tabs.getByRole('button',{name:'Summary',exact:true}).click()
  await grid.getByRole('button',{name:'选择 Summary A1',exact:true}).waitFor()
  assert.equal(await viewport.evaluate(node=>node.scrollTop+node.scrollLeft),0)
  await tabs.getByRole('button',{name:'Data',exact:true}).click()
  await viewer.getByRole('button',{name:'产物操作',exact:true}).click()
  await page.getByRole('menuitem',{name:'编辑文字',exact:true}).click()
  await viewer.getByRole('button',{name:'计算公式',exact:true}).waitFor()
  await viewer.getByText('工作表、图表和区域格式（立即保存）',{exact:true}).click();await viewer.getByLabel('操作区域',{exact:true}).fill('A1:B3');await viewer.getByLabel('图表标题',{exact:true}).fill('Revenue native chart');await viewer.getByRole('button',{name:'插入图表',exact:true}).click();await viewer.getByRole('figure',{name:'图表 Revenue native chart'}).waitFor();await viewer.getByRole('button',{name:'引用图表到提问',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.composer textarea')?.value.includes('spreadsheet_chart'));assert.match(await page.locator('.composer textarea').inputValue(),/xl\/charts\/chart1.xml/);await viewer.getByLabel('工作表名称',{exact:true}).fill('Added');await viewer.getByRole('button',{name:'添加工作表',exact:true}).click();await viewer.getByRole('navigation',{name:'工作表',exact:true}).getByRole('button',{name:'Added',exact:true}).waitFor();
  await open('deck.pptx');
  const slide=viewer.getByRole('article',{name:'幻灯片 1',exact:true})
  await slide.waitFor()
  assert.equal(await tree.isVisible(),false)
  const rail=viewer.getByRole('navigation',{name:'Office章节'})
  const slideBounds=await slide.boundingBox(),railBounds=await rail.boundingBox()
  assert.ok(railBounds.x+railBounds.width<=slideBounds.x)
  const presentationToolbar=viewer.locator('.presentation-toolbar')
  assert.ok((await presentationToolbar.boundingBox()).y<(await slide.boundingBox()).y)
  await presentationToolbar.getByRole('button',{name:'适应窗口',exact:true}).click()
  await page.getByRole('menuitemradio',{name:'100%',exact:true}).click()
  await page.waitForFunction(()=>document.querySelector('.office-slide').style.transform==='scale(1)')
  await presentationToolbar.getByRole('button',{name:'100%',exact:true}).click()
  await page.getByRole('menuitemradio',{name:'适应窗口',exact:true}).click()
  await presentationToolbar.getByRole('button',{name:'放映幻灯片',exact:true}).click()
  await page.waitForFunction(()=>document.fullscreenElement?.classList.contains('presentation-viewer'))
  await page.evaluate(()=>document.exitFullscreen())
  await presentationToolbar.getByRole('button',{name:'请求修改',exact:true}).click()
  await page.waitForFunction(()=>document.querySelector('.composer')?.textContent.includes('office_slide'))
  assert.ok((await slide.boundingBox()).height>100)
  assert.equal(await viewer.getByRole('button',{name:'生成排版PDF',exact:true}).isVisible(),false)
  await viewer.getByRole('button',{name:'编辑文字',exact:true}).click();await viewer.getByText('结构与图文对象（立即保存）',{exact:true}).click();await viewer.getByLabel('新幻灯片版式').selectOption('two-column');await viewer.getByLabel('幻灯片标题',{exact:true}).fill('Created native slide');await viewer.getByRole('button',{name:'添加幻灯片',exact:true}).click();await rail.getByRole('button',{name:'幻灯片 2',exact:true}).waitFor();await rail.getByRole('button',{name:'幻灯片 1',exact:true}).focus();await page.keyboard.press('ArrowRight');await viewer.getByRole('article',{name:'幻灯片 2',exact:true}).waitFor();await viewer.getByLabel('选择幻灯片对象').selectOption('2');await viewer.getByLabel('对象宽度',{exact:true}).fill('450');await viewer.getByRole('button',{name:'应用位置与尺寸',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.office-slide [data-object-id="2"]')?.style.width==='450px');await viewer.getByLabel('演讲者备注',{exact:true}).fill('Saved presenter notes');await viewer.getByRole('button',{name:'保存演讲者备注',exact:true}).click();await viewer.getByRole('status').getByText('结构修改已保存，可在版本历史恢复。',{exact:true}).waitFor();await page.waitForFunction(()=>document.querySelector('input[aria-label="插入Office图片"]')?.matches(':enabled'));await page.waitForFunction(()=>document.querySelector('textarea[aria-label="演讲者备注"]')?.value==='Saved presenter notes');await viewer.getByLabel('插入Office图片',{exact:true}).setInputFiles({name:'local.png',mimeType:'image/png',buffer:image});await viewer.getByAltText('文档图片').waitFor();assert.equal(await viewer.getByAltText('文档图片').evaluate(n=>n.complete&&n.naturalWidth===2&&n.naturalHeight===2&&n.clientWidth>0),true);await viewer.getByAltText('文档图片').click();await viewer.getByLabel('附上所选Office对象图片',{exact:true}).check();await viewer.getByRole('button',{name:'引用选中对象到提问',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.composer textarea')?.value.includes('office_object'));assert.match(await page.locator('.composer textarea').inputValue(),/"object_kind":"image"/);await page.locator('.composer').getByRole('button',{name:'预览附件 artifact-selected-object.png',exact:true}).waitFor();
  await presentationToolbar.getByRole('button',{name:'预览',exact:true}).click()
  await rail.getByRole('button',{name:'幻灯片 1',exact:true}).click()
  await slide.waitFor()
  const canvas=viewer.locator('.presentation-stage > .office-page-container')
  await canvas.hover()
  await canvas.evaluate(node=>{
    for(const deltaY of [14,14,14])node.dispatchEvent(new WheelEvent('wheel',{deltaY,bubbles:true,cancelable:true}))
  })
  await viewer.getByRole('article',{name:'幻灯片 2',exact:true}).waitFor()
  await page.mouse.wheel(0,-120)
  await slide.waitFor()
  await presentationToolbar.getByRole('button',{name:'适应窗口',exact:true}).click()
  await page.getByRole('menuitemradio',{name:'200%',exact:true}).click()
  await canvas.evaluate(node=>node.scrollTop=0)
  await canvas.hover()
  await page.mouse.wheel(0,120)
  await page.waitForFunction(()=>document.querySelector('.presentation-stage > .office-page-container').scrollTop>0)
  assert.equal(await slide.isVisible(),true)
  await open('report.docx');assert.equal(await viewer.getByRole('button',{name:'编辑文字',exact:true}).count(),0);assert.equal(await viewer.getByRole('button',{name:'文档 1',exact:true}).count(),0);assert.equal(await viewer.getByText('无未保存产物草稿',{exact:true}).count(),0);await viewer.getByRole('button',{name:'产物操作',exact:true}).click();await page.getByRole('menuitem',{name:'编辑文字',exact:true}).click();await viewer.getByLabel('字体',{exact:true}).fill('Arial');await viewer.getByRole('button',{name:'保存',exact:true}).click();await viewer.getByText('产物已保存',{exact:true}).waitFor();await viewer.getByText('结构与图文对象（立即保存）',{exact:true}).click();await viewer.getByLabel('新增文本内容',{exact:true}).fill('Added native paragraph');await viewer.getByRole('button',{name:'添加段落',exact:true}).click();await viewer.getByRole('textbox',{name:/编辑 文本 2/}).waitFor();await viewer.getByLabel('Office图表类型',{exact:true}).selectOption('scatter');await viewer.getByLabel('图表数据',{exact:true}).fill('X,Y\n1,5\n3,8');await viewer.getByRole('button',{name:'插入Office图表',exact:true}).click();await viewer.getByRole('figure',{name:'图表 标题',exact:true}).waitFor();
  assert.deepEqual(errors,[]);console.log('PASS: real-host OOXML chart/sheet/slide/object/notes/font/paragraph saves, actual PDF TextLayer/version anchor, saved Notebook output and isolated interactive HTML with network/parent denial; disposable project')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
