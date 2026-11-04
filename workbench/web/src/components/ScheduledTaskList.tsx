import { CalendarClock, LoaderCircle, Pause, Play, Trash2 } from 'lucide-react'
import {useState} from 'react'
import {ScheduleEditor} from './ScheduleEditor'
import type { ScheduledTask,ScheduleNotice,Thread } from '../types'

type ScheduledTaskListProps = {
  tasks: ScheduledTask[]
  threadId:string|null
  projectId:string
  threads:Thread[]
  notices:ScheduleNotice[]
  onSave:(id:string|null,body:Record<string,unknown>)=>Promise<void>
  onCancel:(task:ScheduledTask)=>void
  onOpen:(threadId:string)=>void
  onRead:(notice:ScheduleNotice)=>void
  busyId: string | null
  onToggle: (task: ScheduledTask) => void
  onDelete: (task: ScheduledTask) => void
  onConversation: () => void
  error: string
}

function taskSchedule(task: ScheduledTask) {
  if (task.schedule_type === 'once') {
    return task.next_run_at
      ? new Date(task.next_run_at).toLocaleString('zh-CN', { dateStyle: 'short', timeStyle: 'short' })
      : '暂无后续执行'
  }
  const nextRun = task.next_run_at
    ? new Date(task.next_run_at).toLocaleString('zh-CN', { dateStyle: 'short', timeStyle: 'short' })
    : '暂无下次执行'
  return `${task.cron} · 下次 ${nextRun}`
}

function taskStatus(task: ScheduledTask) {
  if(task.monitor_state_enabled&&task.last_status==='success'&&task.last_monitor_state?.status==='completed'&&!task.enabled)return '目标已完成'
  if(task.monitor_state_enabled&&task.last_status==='success'&&task.last_monitor_state?.status==='action_required')return '需要行动'
  if (!task.enabled && ['pending','deferred'].includes(task.last_status)) return '已暂停'
  return {
    pending: '等待执行',
    running: '正在执行',
    success: task.enabled ? '上次成功' : task.schedule_type==='once'||task.stop_on_success?'已完成':'已暂停',
    error: '上次失败',
    paused: '预算结束，需处理', deferred:'聊天忙，等待续办', interrupted:'中断，需重新安排', cancelled:'已停止', timed_out:'预算结束，需处理',
  }[task.last_status]
}

export function ScheduledTaskList({ tasks, busyId, onToggle, onDelete, onConversation, error,threadId,projectId,threads,notices,onSave,onCancel,onOpen,onRead }: ScheduledTaskListProps) {
  const [editing,setEditing]=useState<ScheduledTask|null|undefined>(undefined)
  return (
    <section className="scheduled-page" aria-label="定时任务管理">
      <div className="scheduled-page-heading">
        <div><h1>定时任务</h1><p>查看执行安排和运行状态，管理自动执行的任务。</p></div>
        <button className="integration-button" onClick={onConversation}>在对话中创建</button>
      </div>
      <button className="integration-button" onClick={()=>setEditing(null)}>创建定时任务</button>
      {editing!==undefined?<ScheduleEditor key={editing?.id||'new'} task={editing||undefined} threadId={threadId} projectId={projectId} threads={threads} busy={busyId!==null} onClose={()=>setEditing(undefined)} onSave={body=>onSave(editing?.id||null,body)}/>:null}
      {notices.some(n=>!n.read&&!n.resolved)?<section aria-label="计划通知" className="schedule-notices">{notices.filter(n=>!n.read&&!n.resolved).slice(-50).reverse().map(n=><article key={n.id}><strong>{n.name} · {n.reason==='attention'?'需要处理':({monitor_observation:'观察结果',monitor_completed:'目标已完成',monitor_error:'检查异常',action_required:'需要行动',changed:'业务状态变化',completed:'已完成',paused:'预算结束',cancelled:'已停止',interrupted:'已中断',failed:'失败',needs_attention:'需要处理'} as Record<string,string>)[n.status]||'需要处理'}</strong><p>{n.result}</p><div className="scheduled-task-actions">{n.thread_id?<button className="integration-button" onClick={()=>onOpen(n.thread_id)}>查看聊天</button>:null}<button className="integration-button" aria-label={`标记通知已读 ${n.id}`} onClick={()=>onRead(n)}>标记已读</button></div></article>)}</section>:null}
      {error ? <p className="error-box" role="alert">{error}</p> : null}
      {tasks.length === 0 ? (
        <div className="scheduled-page-empty"><CalendarClock size={32}/><h2>暂无定时任务</h2><p>在对话中描述任务和执行时间，即可创建。</p></div>
      ) : (
        <div className="scheduled-task-list">
          {tasks.map((task) => {
            const busy = busyId !== null
            return (
              <article className={`scheduled-task ${task.enabled ? '' : 'scheduled-task--paused'}`} key={task.id}>
                <div className="scheduled-task-heading">
                  <h2>{task.name}</h2>
                  <span className={`scheduled-task-status scheduled-task-status--${task.last_status}`}>{taskStatus(task)}</span>
                </div>
                <p>{task.prompt}</p>
                {task.monitor_state_enabled&&task.last_monitor_state?<p>业务状态：{({watching:'继续观察',completed:'目标已完成',error:'检查异常',action_required:'需要行动'})[task.last_monitor_state.status]} · {task.last_monitor_state.summary}</p>:null}{task.last_monitor_error?<p role="alert">{task.last_monitor_error}</p>:null}
                <p>{task.kind==='heartbeat'?'原聊天续办':'独立只读聊天'} · {task.permission_mode==='workspace-write'?'工作区写入，逐次审批':'只读'} · {task.budget_seconds||1800}秒 / {task.budget_tokens?`${task.budget_tokens} Token`:'未设置 Token 上限'}</p>
                {task.last_result?<details><summary>最近结果</summary><p>{task.last_result}</p></details>:null}
                <div className="scheduled-task-footer">
                  <div className="scheduled-task-schedule"><span>{taskSchedule(task)}</span><span>{task.timezone}</span></div>
                  <div className="scheduled-task-actions">
                    <button className="integration-button" disabled={busy||task.last_status==='running'} aria-label={`编辑 ${task.name}`} onClick={()=>setEditing(task)}>编辑</button>
                    {(task.target_thread_id||task.last_thread_id)?<button className="integration-button" onClick={()=>onOpen(task.target_thread_id||task.last_thread_id!)}>查看聊天</button>:null}
                    {task.last_status==='running'?<button className="integration-button" disabled={busy} aria-label={`停止本次 ${task.name}`} onClick={()=>onCancel(task)}>停止本次</button>:null}
                    <button className="integration-button" onClick={() => onToggle(task)}
                      disabled={busy || (!task.enabled && task.schedule_type === 'once' && !task.next_run_at)}
                      aria-label={task.enabled ? `暂停 ${task.name}` : `恢复 ${task.name}`}>
                      {busyId === task.id ? <LoaderCircle className="tool-spinner" size={14}/> : task.enabled ? <Pause size={14}/> : <Play size={14}/>}
                      {task.enabled ? '暂停' : '恢复'}
                    </button>
                    <button className="integration-button danger" onClick={() => onDelete(task)} disabled={busy||task.last_status==='running'} aria-label={`删除 ${task.name}`}><Trash2 size={14}/>删除</button>
                  </div>
                </div>
              </article>
            )
          })}
        </div>
      )}
    </section>
  )
}
