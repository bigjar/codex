import {useEffect, useId, useRef, useState, type KeyboardEvent} from 'react'
import {ArrowRight, Check, ChevronLeft, ChevronRight, PencilLine} from 'lucide-react'
import type {UserQuestionRequest} from '../types'
import './UserQuestionCard.css'

type Props = {
  request: UserQuestionRequest
  busy: boolean
  onSubmit: (answers: Record<string, string>) => void
}
type Answer = {option: number | null; custom: string}

export function UserQuestionCard(props: Props) {
  return <QuestionForm key={props.request.id} {...props}/>
}

function QuestionForm({request, busy, onSubmit}: Props) {
  const [answers, setAnswers] = useState<Record<string, Answer>>({})
  const [index, setIndex] = useState(0)
  const titleId = useId(), descriptionId = useId()
  const body = useRef<HTMLDivElement>(null)
  const question = request.questions[index]
  useEffect(() => {body.current?.focus({preventScroll: true})}, [index])
  if (!question) return null
  const answer = answers[question.id]
  const value = (id: string, options: typeof question.options) => {
    const entry = answers[id]
    return entry?.option != null ? options[entry.option]?.label ?? '' : entry?.custom ?? ''
  }
  const complete = request.questions.every(item => value(item.id, item.options).trim())
  const currentComplete = !!value(question.id, question.options).trim()
  const last = index === request.questions.length - 1
  const select = (option: number, focus = false) => {
    if (busy) return
    setAnswers(current => ({...current, [question.id]: {option, custom: current[question.id]?.custom ?? ''}}))
    if (focus) body.current?.querySelectorAll<HTMLButtonElement>('[role=radio]')[option]?.focus()
  }
  const advance = () => {
    if (busy || !currentComplete) return
    if (!last) setIndex(index + 1)
    else if (complete) onSubmit(Object.fromEntries(request.questions.map(item => [item.id, value(item.id, item.options)])))
  }
  const onKeyDown = (event: KeyboardEvent<HTMLFormElement>) => {
    if (event.defaultPrevented || event.nativeEvent.isComposing || event.metaKey || event.ctrlKey || event.altKey || busy) return
    if (event.target instanceof HTMLInputElement) return
    const radios = body.current?.querySelectorAll<HTMLButtonElement>('[role=radio]')
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (!question.options.length) return
      event.preventDefault()
      const next = Math.max(0, Math.min(question.options.length - 1, (answer?.option ?? (event.key === 'ArrowDown' ? -1 : question.options.length)) + (event.key === 'ArrowDown' ? 1 : -1)))
      select(next, true)
    } else if (/^[1-9]$/.test(event.key) && radios?.[Number(event.key) - 1]) {
      event.preventDefault(); select(Number(event.key) - 1, true)
    } else if (event.target === body.current && event.key === 'Enter') {
      event.preventDefault(); advance()
    }
  }
  return <form className="question-card user-question-card" aria-labelledby={titleId} aria-busy={busy} onKeyDown={onKeyDown} onSubmit={event => {event.preventDefault(); advance()}}>
    <header className="user-question-header">
      <div className="user-question-heading">
        {question.header ? <span className="user-question-label">{question.header}</span> : null}
        <h2 id={titleId}>{question.question}</h2>
      </div>
      {request.questions.length > 1 ? <nav className="user-question-pagination" aria-label="问题导航">
        <button type="button" aria-label="上一题" disabled={busy || index === 0} onClick={() => setIndex(index - 1)}><ChevronLeft size={14}/></button>
        <span aria-live="polite">{index + 1} / {request.questions.length}</span>
        <button type="button" aria-label="下一题" disabled={busy || last || !currentComplete} onClick={() => setIndex(index + 1)}><ChevronRight size={14}/></button>
      </nav> : null}
    </header>
    <div className="user-question-body" ref={body} tabIndex={-1}>
      {question.options.length ? <div className="user-question-options" role="radiogroup" aria-labelledby={titleId}>
        {question.options.map((option, optionIndex) => {
          const selected = answer?.option === optionIndex
          const recommended = /\s*[（(]Recommended[）)]$/.test(option.label)
          return <button key={option.label} type="button" role="radio" aria-checked={selected} aria-label={option.label} aria-describedby={option.description ? `${descriptionId}-${optionIndex}` : undefined} disabled={busy} tabIndex={answer?.option === optionIndex || (answer?.option == null && optionIndex === 0) ? 0 : -1} className={`user-question-option${selected ? ' question-option--selected' : ''}`} onClick={() => select(optionIndex)}>
            <span className="user-question-number" aria-hidden="true">{selected ? <Check size={13}/> : optionIndex + 1}</span>
            <span className="user-question-option-copy"><span className="user-question-option-title">{recommended ? option.label.replace(/\s*[（(]Recommended[）)]$/, '') : option.label}{recommended ? <span className="user-question-recommended">推荐</span> : null}</span>{option.description ? <span className="user-question-description" id={`${descriptionId}-${optionIndex}`}>{option.description}</span> : null}</span>
            <ArrowRight className="user-question-option-arrow" size={15} aria-hidden="true"/>
          </button>
        })}
      </div> : null}
    </div>
    <footer className="user-question-footer">
      <label className={`user-question-custom${answer?.option == null && answer?.custom ? ' user-question-custom--active' : ''}`}>
        <PencilLine size={16} aria-hidden="true"/>
        <input aria-label={question.options.length ? '自定义回答' : '输入回答'} value={answer?.custom ?? ''} disabled={busy} placeholder={question.options.length ? '其他，请补充说明…' : '输入回答…'} onFocus={() => setAnswers(current => ({...current, [question.id]: {option: null, custom: current[question.id]?.custom ?? ''}}))} onChange={event => setAnswers(current => ({...current, [question.id]: {option: null, custom: event.target.value}}))}/>
      </label>
      <button className="question-submit" type="submit" disabled={busy || (last ? !complete : !currentComplete)}>{busy ? '提交中…' : last ? '提交回答' : '继续'}<span aria-hidden="true">↵</span></button>
    </footer>
  </form>
}
