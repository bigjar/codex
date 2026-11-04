const fs=require('node:fs'),path=require('node:path')

async function pickDirectory(dialog,owner,data,intent){
  if(intent!==undefined&&intent!=='data')throw Error('目录选择用途无效')
  const options=intent==='data'?{
    title:'重新确认原数据目录访问',defaultPath:path.resolve(data),
    message:'请选择原数据目录。只确认访问权限，不迁移或清空数据。',
    buttonLabel:'确认访问',properties:['openDirectory'],
  }:{title:'选择项目文件夹',properties:['openDirectory']}
  const result=await dialog.showOpenDialog(owner,options)
  if(result.canceled||!result.filePaths?.length)return null
  const selected=result.filePaths[0]
  if(intent==='data'&&fs.realpathSync(selected)!==fs.realpathSync(data))throw Error(`请选择原数据目录：${data}`)
  return selected
}
module.exports={pickDirectory}
