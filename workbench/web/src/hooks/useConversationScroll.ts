import { useCallback, useEffect, useRef, useState, type UIEvent } from 'react'
import {
  isTimelineAnchorLocked,
  releaseTimelineAnchor,
  TIMELINE_ANCHOR_RELEASED,
} from '../lib/timeline-anchor'

interface UseConversationScrollOptions {
  activeId: string | null
  view: 'chat' | 'trace'
  messageCount: number
  events: unknown[]
  running: boolean
}

export function useConversationScroll({
  activeId,
  view,
  messageCount,
  events,
  running,
}: UseConversationScrollOptions) {
  const conversationRef = useRef<HTMLDivElement | null>(null)
  const conversationContentRef = useRef<HTMLDivElement | null>(null)
  const followBottomRef = useRef(true)
  const followedPositionRef = useRef<{ container: HTMLDivElement; top: number } | null>(null)
  const [showJumpToBottom, setShowJumpToBottom] = useState(false)

  const scrollToBottom = useCallback(() => {
    const container = conversationRef.current
    if (container && !isTimelineAnchorLocked(container) && followBottomRef.current) {
      const previous = container.scrollTop
      container.scrollTop = container.scrollHeight
      if (container.scrollTop !== previous) {
        followedPositionRef.current = { container, top: container.scrollTop }
      }
    }
  }, [])

  useEffect(scrollToBottom, [messageCount, events, running, scrollToBottom])

  useEffect(() => {
    const container = conversationRef.current
    if (!container) return
    const onReleased = () => {
      const nearBottom = container.scrollHeight - container.scrollTop - container.clientHeight < 64
      followBottomRef.current = nearBottom
      setShowJumpToBottom(!nearBottom)
    }
    container.addEventListener(TIMELINE_ANCHOR_RELEASED, onReleased)
    return () => {
      container.removeEventListener(TIMELINE_ANCHOR_RELEASED, onReleased)
      releaseTimelineAnchor(container)
    }
  }, [activeId, view])

  useEffect(() => {
    const content = conversationContentRef.current
    if (!content) return
    const observer = new ResizeObserver(scrollToBottom)
    observer.observe(content)
    return () => observer.disconnect()
  }, [activeId, view, messageCount, scrollToBottom])

  const resetScroll = useCallback(() => {
    releaseTimelineAnchor(conversationRef.current)
    followBottomRef.current = true
    setShowJumpToBottom(false)
  }, [])

  const handleConversationScroll = useCallback((event: UIEvent<HTMLDivElement>) => {
    const container = event.currentTarget
    const followed = followedPositionRef.current
    followedPositionRef.current = null
    if (isTimelineAnchorLocked(container)) return
    // More streamed text can grow the viewport between our scroll and
    // its event. That event still belongs to automatic following.
    if (
      followBottomRef.current &&
      followed?.container === container &&
      followed.top === container.scrollTop
    ) {
      return
    }
    const nearBottom = container.scrollHeight - container.scrollTop - container.clientHeight < 64
    followBottomRef.current = nearBottom
    setShowJumpToBottom(!nearBottom)
  }, [])

  const jumpToBottom = useCallback(() => {
    releaseTimelineAnchor(conversationRef.current)
    followBottomRef.current = true
    setShowJumpToBottom(false)
    scrollToBottom()
  }, [scrollToBottom])

  return {
    conversationRef,
    conversationContentRef,
    followBottomRef,
    showJumpToBottom,
    setShowJumpToBottom,
    scrollToBottom,
    resetScroll,
    handleConversationScroll,
    jumpToBottom,
  }
}
