export type FileEntry={name:string;path:string;directory:boolean}
export type GitEntry={path:string;index:string;worktree:string;untracked:boolean;conflict:boolean}
export type ChangeNode=FileEntry&{children:ChangeNode[];change?:GitEntry}
export function changeTree(files:GitEntry[]):ChangeNode[]{
 const root:ChangeNode={name:'',path:'',directory:true,children:[]}
 for(const file of files){let parent=root;const parts=file.path.split('/');parts.forEach((name,index)=>{const path=parts.slice(0,index+1).join('/');let node=parent.children.find(child=>child.path===path);if(!node){node={name,path,directory:index<parts.length-1,children:[]};parent.children.push(node)}if(index===parts.length-1)node.change=file;parent=node})}
 const sort=(nodes:ChangeNode[]):ChangeNode[]=>nodes.sort((a,b)=>Number(b.directory)-Number(a.directory)||a.name.localeCompare(b.name)).map(node=>({...node,children:sort(node.children)}))
 return sort(root.children)
}
export function changeKind(file?:GitEntry):'added'|'deleted'|'modified'|'conflict'|undefined{if(!file)return;if(file.conflict)return'conflict';if(file.untracked||file.index==='A'||file.worktree==='A')return'added';if(file.index==='D'||file.worktree==='D')return'deleted';return'modified'}
export function ancestorPaths(path:string){const parts=path.split('/');return parts.slice(0,-1).map((_,index)=>parts.slice(0,index+1).join('/')).filter(value=>value!=='@root')}
