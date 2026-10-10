import { useEffect, useState } from 'react'
import type { UserQuestionRequest } from '../types'

export function UserQuestionCard({
  request,
  busy,
  onSubmit,
}: {
  request: UserQuestionRequest
  busy: boolean
  onSubmit: (answers: Record<string, string>) => void
}) {
  const [answers, setAnswers] = useState<Record<string, string>>({})
  useEffect(() => setAnswers({}), [request.id])
  const complete = request.questions.every((question) => answers[question.id]?.trim())
  return (
    <div className="question-card">
      {request.questions.map((question) => (
        <fieldset key={question.id}>
          <legend>{question.header}</legend>
          <p>{question.question}</p>
          {question.options.length ? (
            <div className="question-options">
              {question.options.map((option) => (
                <button
                  className={answers[question.id] === option.label ? 'question-option--selected' : ''}
                  type="button"
                  key={option.label}
                  onClick={() => setAnswers((current) => ({ ...current, [question.id]: option.label }))}
                >
                  <strong>{option.label}</strong>
                  {option.description ? <small>{option.description}</small> : null}
                </button>
              ))}
            </div>
          ) : null}
          <input
            value={answers[question.id] ?? ''}
            placeholder={question.options.length ? '或输入自定义回答' : '输入回答'}
            onChange={(event) => setAnswers((current) => ({ ...current, [question.id]: event.target.value }))}
          />
        </fieldset>
      ))}
      <button
        className="approve-button question-submit"
        type="button"
        disabled={!complete || busy}
        onClick={() => onSubmit(answers)}
      >
        {busy ? '提交中…' : '提交回答'}
      </button>
    </div>
  )
}
