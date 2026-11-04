import { useEffect, useRef, useState, type RefObject } from 'react'
import { releaseTimelineAnchor } from '../lib/timeline-anchor'

export function ConversationScrollbar({ containerRef }: { containerRef: RefObject<HTMLDivElement | null> }) {
  const [position, setPosition] = useState({ top: 0, max: 0 })
  const [dragging, setDragging] = useState(false)
  const dragOffset = useRef<number | null>(null)

  useEffect(() => {
    const container = containerRef.current
    if (!container) return
    let frame = 0
    const measure = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const max = Math.max(0, container.scrollHeight - container.clientHeight)
        const top = Math.max(0, Math.min(max, container.scrollTop))
        setPosition(previous => previous.top === top && previous.max === max ? previous : { top, max })
      })
    }
    const resize = new ResizeObserver(measure)
    const observeContent = () => {
      resize.disconnect()
      resize.observe(container)
      for (const child of container.children) resize.observe(child)
      measure()
    }
    const content = new MutationObserver(observeContent)
    content.observe(container, { childList: true })
    container.addEventListener('scroll', measure, { passive: true })
    observeContent()
    return () => {
      cancelAnimationFrame(frame)
      resize.disconnect()
      content.disconnect()
      container.removeEventListener('scroll', measure)
    }
  }, [containerRef])

  const moveTo = (clientY: number, rail: HTMLDivElement) => {
    const container = containerRef.current
    if (!container) return
    // The rail is outside the viewport's interruption listeners.
    releaseTimelineAnchor(container)
    const bounds = rail.getBoundingClientRect()
    const fraction = (clientY - bounds.top - 2 - (dragOffset.current ?? 0)) / Math.max(1, bounds.height - 4)
    container.scrollTop = Math.max(0, Math.min(1, fraction)) * (container.scrollHeight - container.clientHeight)
  }
  const fraction = position.max ? position.top / position.max : 0

  return <div className={`conversation-scrollbar${dragging ? ' is-dragging' : ''}`}
    hidden={position.max <= 1} role="scrollbar" tabIndex={0} aria-label="对话滚动位置"
    aria-controls="conversation-viewport" aria-orientation="vertical"
    aria-valuemin={0} aria-valuemax={Math.round(position.max)} aria-valuenow={Math.round(position.top)}
    aria-valuetext={`${Math.round(fraction * 100)}%`}
    onPointerDown={event => {
      if (event.button !== 0) return
      event.preventDefault()
      event.currentTarget.focus({ preventScroll: true })
      const bounds = event.currentTarget.getBoundingClientRect()
      const center = bounds.top + 2 + fraction * (bounds.height - 4)
      dragOffset.current = Math.abs(event.clientY - center) <= 8 ? event.clientY - center : 0
      event.currentTarget.setPointerCapture(event.pointerId)
      setDragging(true)
      moveTo(event.clientY, event.currentTarget)
    }}
    onPointerMove={event => { if (dragOffset.current !== null) moveTo(event.clientY, event.currentTarget) }}
    onLostPointerCapture={() => { dragOffset.current = null; setDragging(false) }}
    onPointerUp={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId) }}
    onWheel={event => {
      const container = containerRef.current
      if (container) {
        releaseTimelineAnchor(container)
        container.scrollTop += event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? container.clientHeight : 1)
      }
    }}
    onKeyDown={event => {
      const container = containerRef.current
      if (!container) return
      const steps: Record<string, number> = { ArrowUp: -40, ArrowDown: 40, PageUp: -container.clientHeight, PageDown: container.clientHeight }
      if (event.key !== 'Home' && event.key !== 'End' && !(event.key in steps)) return
      releaseTimelineAnchor(container)
      if (event.key === 'Home') container.scrollTop = 0
      else if (event.key === 'End') container.scrollTop = container.scrollHeight
      else if (event.key in steps) container.scrollTop += steps[event.key]
      else return
      event.preventDefault()
    }}>
    <span className="conversation-scrollbar-marker" style={{ top: `calc(${fraction * 100}% - ${fraction * 4}px)` }} />
  </div>
}
