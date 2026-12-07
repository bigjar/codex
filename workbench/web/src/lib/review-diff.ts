import {diffLines,type DiffLine} from './developer'

export type ReviewSettings={mode:'auto'|'split'|'unified';wrap:boolean;wordDiffs:boolean;hideWhitespace:boolean;hideImports:boolean;richPreview:boolean;fullFiles:boolean}
export type ReviewEntry={path:string;change_kind?:string;index?:string;worktree?:string;untracked?:boolean;uncommitted?:boolean;generated?:boolean;conflict?:boolean;additions?:number|null;deletions?:number|null;changed_bytes?:number;binary?:boolean;limited?:boolean;index_additions?:number|null;index_deletions?:number|null;worktree_additions?:number|null;worktree_deletions?:number|null}
export type PatchRow=DiffLine&{index:number;hunk?:number;gap?:{key:string;count:number}}
export type SplitRow={old?:PatchRow;next?:PatchRow;header?:PatchRow}
export const defaultReviewSettings:ReviewSettings={mode:'auto',wrap:false,wordDiffs:true,hideWhitespace:false,hideImports:false,richPreview:false,fullFiles:true}

export function patchRows(diff:string):PatchRow[]{let hunk:number|undefined;return diffLines(diff).map((line,index)=>{if(line.text.startsWith('@@ '))hunk=index;return {...line,index,hunk}}).filter(line=>line.kind!=='header'||line.text.startsWith('@@ ')||line.text.startsWith('\\'))}
export function splitPatch(rows:PatchRow[]):SplitRow[]{const result:SplitRow[]=[];for(let i=0;i<rows.length;){const row=rows[i];if(row.kind==='header'){result.push({header:row});i++;continue}if(row.kind==='context'){result.push({old:row,next:row});i++;continue}const deleted:PatchRow[]=[],added:PatchRow[]=[];while(i<rows.length&&rows[i].kind==='delete')deleted.push(rows[i++]);while(i<rows.length&&rows[i].kind==='add')added.push(rows[i++]);for(let n=0;n<Math.max(deleted.length,added.length);n++)result.push({old:deleted[n],next:added[n]})}return result}
export function patchMetrics(diff:string){let additions=0,deletions=0;for(const row of diffLines(diff)){if(row.kind==='add')additions++;if(row.kind==='delete')deletions++}return{additions,deletions}}
export function entryKind(entry:ReviewEntry){return entry.conflict?'conflict':entry.change_kind==='A'?'added':entry.change_kind==='D'?'deleted':entry.change_kind==='M'||entry.change_kind==='R'?'modified':entry.change_kind||((entry.untracked||entry.index==='A'||entry.worktree==='A')?'added':entry.index==='D'||entry.worktree==='D'?'deleted':'modified')}

/** Retain the original side's text and only mark changed spans. */
export function changedWords(before:string,after:string):{old:[number,number][];next:[number,number][]}{
 if(before.length+after.length>20000){let start=0;while(start<before.length&&start<after.length&&before[start]===after[start])start++;let oldEnd=before.length,newEnd=after.length;while(oldEnd>start&&newEnd>start&&before[oldEnd-1]===after[newEnd-1]){oldEnd--;newEnd--}return{old:oldEnd>start?[[start,oldEnd]]:[],next:newEnd>start?[[start,newEnd]]:[]}}
 const tokens=(text:string)=>[...text.matchAll(/\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]/gu)].map(match=>({text:match[0],start:match.index!,end:match.index!+match[0].length}))
 const left=tokens(before),right=tokens(after)
 if(left.length*right.length>40000){let start=0;while(start<before.length&&start<after.length&&before[start]===after[start])start++;let oldEnd=before.length,newEnd=after.length;while(oldEnd>start&&newEnd>start&&before[oldEnd-1]===after[newEnd-1]){oldEnd--;newEnd--}return{old:oldEnd>start?[[start,oldEnd]]:[],next:newEnd>start?[[start,newEnd]]:[]}}
 const table=Array.from({length:left.length+1},()=>new Uint16Array(right.length+1));for(let i=left.length-1;i>=0;i--)for(let j=right.length-1;j>=0;j--)table[i][j]=left[i].text===right[j].text?table[i+1][j+1]+1:Math.max(table[i+1][j],table[i][j+1])
 const keptOld=new Set<number>(),keptNew=new Set<number>();let i=0,j=0;while(i<left.length&&j<right.length){if(left[i].text===right[j].text){keptOld.add(i++);keptNew.add(j++)}else if(table[i+1][j]>=table[i][j+1])i++;else j++}
 return{old:left.filter((_,index)=>!keptOld.has(index)).map(token=>[token.start,token.end]),next:right.filter((_,index)=>!keptNew.has(index)).map(token=>[token.start,token.end])}
}

/** Original Fmrr fallback counts changed line strings, including their newline. */
export function changedSize(diff:string){let changedBytes=0,maxChangedLineBytes=0;const rows=patchRows(diff),lines=diff.split('\n');for(const row of rows)if(row.kind==='add'||row.kind==='delete'){const newline=row.index<lines.length-1&&!(lines[row.index+1]||'').startsWith('\\ No newline')?1:0,size=row.text.slice(1).length+newline;changedBytes+=size;maxChangedLineBytes=Math.max(maxChangedLineBytes,size)}return{changedBytes,maxChangedLineBytes}}
