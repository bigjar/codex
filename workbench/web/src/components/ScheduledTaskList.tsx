import { CalendarClock, LoaderCircle, Pause, Play, Trash2 } from 'lucide-react'
import type { ScheduledTask } from '../types'

type ScheduledTaskListProps = {
  tasks: ScheduledTask[]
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
      : '已完成'
  }
  const nextRun = task.next_run_at
    ? new Date(task.next_run_at).toLocaleString('zh-CN', { dateStyle: 'short', timeStyle: 'short' })
    : '暂无下次执行'
  return `${task.cron} · 下次 ${nextRun}`
}

function taskStatus(task: ScheduledTask) {
  if (!task.enabled && task.last_status !== 'success' && task.last_status !== 'error') return '已暂停'
  return {
    pending: '等待执行',
    running: '正在执行',
    success: task.enabled ? '上次成功' : '已完成',
    error: '上次失败',
    paused: '已暂停',
  }[task.last_status]
}

export function ScheduledTaskList({ tasks, busyId, onToggle, onDelete, onConversation, error }: ScheduledTaskListProps) {
  return (
    <section className="scheduled-page" aria-label="定时任务管理">
      <div className="scheduled-page-heading">
        <div><h1>定时任务</h1><p>查看执行安排和运行状态，管理自动执行的任务。</p></div>
        <button className="integration-button" onClick={onConversation}>在对话中创建</button>
      </div>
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
                <div className="scheduled-task-footer">
                  <div className="scheduled-task-schedule"><span>{taskSchedule(task)}</span><span>{task.timezone}</span></div>
                  <div className="scheduled-task-actions">
                    <button className="integration-button" onClick={() => onToggle(task)}
                      disabled={busy || (!task.enabled && task.schedule_type === 'once' && !task.next_run_at)}
                      aria-label={task.enabled ? `暂停 ${task.name}` : `恢复 ${task.name}`}>
                      {busyId === task.id ? <LoaderCircle className="tool-spinner" size={14}/> : task.enabled ? <Pause size={14}/> : <Play size={14}/>}
                      {task.enabled ? '暂停' : '恢复'}
                    </button>
                    <button className="integration-button danger" onClick={() => onDelete(task)} disabled={busy} aria-label={`删除 ${task.name}`}><Trash2 size={14}/>删除</button>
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
