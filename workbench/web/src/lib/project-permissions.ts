import type {PermissionMode} from '../types'

export const projectPermissionChangedKey='nexus:project-permission-changed'
export type PermissionPreset={permission_mode:PermissionMode;full_access_approved:boolean}
export const defaultPermission:PermissionPreset={permission_mode:'workspace-write',full_access_approved:false}
export function projectPermission(project?:{projectless?:boolean;permission_preset?:PermissionPreset}):PermissionPreset{
 const preset=project?.permission_preset
 if(!preset||!['read-only','workspace-write','full-access'].includes(preset.permission_mode))return defaultPermission
 if(preset.permission_mode==='full-access'&&(!preset.full_access_approved||project?.projectless))return defaultPermission
 return {...preset,full_access_approved:preset.permission_mode==='full-access'&&preset.full_access_approved}
}
