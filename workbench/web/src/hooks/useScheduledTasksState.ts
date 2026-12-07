import { useCallback, useState } from 'react'
import {
  cancelScheduledTask,
  deleteScheduledTask,
  fetchScheduledTasks,
  readScheduleNotice,
  saveScheduledTask,
  scheduleNotices,
  setScheduledTaskEnabled,
} from '../lib/stream'
import type { ScheduledTask, ScheduleNotice } from '../types'

export function useScheduledTasksState() {
  const [scheduledTasks, setScheduledTasks] = useState<ScheduledTask[]>([])
  const [scheduleNotifications, setScheduleNotifications] = useState<ScheduleNotice[]>([])
  const [scheduledTaskBusyId, setScheduledTaskBusyId] = useState<string | null>(null)
  const [scheduledTaskError, setScheduledTaskError] = useState('')

  const refreshScheduledTasks = useCallback(async (signal?: AbortSignal) => {
    const [tasks, notices] = await Promise.all([fetchScheduledTasks(signal), scheduleNotices()])
    setScheduledTasks(tasks)
    setScheduleNotifications(notices)
  }, [])

  const toggleScheduledTask = useCallback(
    async (task: ScheduledTask) => {
      if (scheduledTaskBusyId) return
      setScheduledTaskError('')
      setScheduledTaskBusyId(task.id)
      try {
        const updated = await setScheduledTaskEnabled(task.id, !task.enabled)
        setScheduledTasks((current) =>
          current.map((item) => (item.id === task.id ? updated : item)),
        )
      } catch (caught) {
        setScheduledTaskError(caught instanceof Error ? caught.message : '无法更新定时任务')
      } finally {
        setScheduledTaskBusyId(null)
      }
    },
    [scheduledTaskBusyId],
  )

  const removeScheduledTask = useCallback(
    async (task: ScheduledTask) => {
      if (scheduledTaskBusyId || !window.confirm(`删除定时任务“${task.name}”？`)) return
      setScheduledTaskError('')
      setScheduledTaskBusyId(task.id)
      try {
        await deleteScheduledTask(task.id)
        setScheduledTasks((current) => current.filter((item) => item.id !== task.id))
      } catch (caught) {
        setScheduledTaskError(caught instanceof Error ? caught.message : '无法删除定时任务')
      } finally {
        setScheduledTaskBusyId(null)
      }
    },
    [scheduledTaskBusyId],
  )

  const saveTask = useCallback(
    async (id: string | null, body: Record<string, unknown>) => {
      setScheduledTaskBusyId(id || 'new')
      try {
        await saveScheduledTask(id, body)
        await refreshScheduledTasks()
      } finally {
        setScheduledTaskBusyId(null)
      }
    },
    [refreshScheduledTasks],
  )

  const cancelTask = useCallback(
    async (task: ScheduledTask) => {
      setScheduledTaskBusyId(task.id)
      try {
        await cancelScheduledTask(task.id)
        await refreshScheduledTasks()
      } catch (caught) {
        setScheduledTaskError(String(caught))
      } finally {
        setScheduledTaskBusyId(null)
      }
    },
    [refreshScheduledTasks],
  )

  const markNoticeRead = useCallback(
    async (notice: ScheduleNotice) => {
      try {
        await readScheduleNotice(notice.id)
        await refreshScheduledTasks()
      } catch (caught) {
        setScheduledTaskError(String(caught))
      }
    },
    [refreshScheduledTasks],
  )

  return {
    scheduledTasks,
    scheduleNotifications,
    scheduledTaskBusyId,
    scheduledTaskError,
    refreshScheduledTasks,
    toggleScheduledTask,
    removeScheduledTask,
    saveTask,
    cancelTask,
    markNoticeRead,
  }
}
