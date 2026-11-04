import {createContext} from 'react'
export type FilePaneTab={id:string;title:string;dirty:boolean;preview:boolean}
export type FilePaneController={tabs:FilePaneTab[];active:string|null;busy:boolean;select:(id:string)=>void;close:(id:string)=>void;closeMany:(ids:string[])=>void;pin:(id:string)=>void;reorder:(from:string,to:string)=>void}
export const FilePaneContext=createContext<((controller:FilePaneController|null)=>void)|null>(null)
