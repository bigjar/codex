import type { RunEvent } from '../types'

export function Verification({ events }: { events?: RunEvent[] }) {
  const result = events?.filter(event => event.kind === 'verification').at(-1)
  if (!result || result.status === 'not_requested' && !result.review) return null
  const label = result.status === 'verified' ? '验收项已验证' : result.status === 'failed' ? '验收未通过' : '尚未完成客观验收'
  return <details className="verification-result">
    <summary>任务结束时的验收 · {label}{result.review && result.review.verdict !== 'satisfied' ? ' · 审查仍需处理' : ''}</summary>
    {result.criteria?.map((item, index) => <p key={index}>
      {item.status === 'passed' ? '通过' : item.status === 'failed' ? '未通过' : '未验证'}：{item.description}
    </p>)}
    {result.review && <p>独立审查：{result.review.verdict === 'satisfied' ? '符合要求' : '仍需处理'}。{result.review.feedback}</p>}
  </details>
}
