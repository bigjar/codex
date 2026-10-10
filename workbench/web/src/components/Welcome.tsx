import { Boxes, GitBranch, Workflow } from 'lucide-react'
import { BrandMark } from './BrandMark'

const suggestions = [
  { icon: Workflow, label: '构建一个多智能体研究助手' },
  { icon: GitBranch, label: '设计带人工审批的工作流' },
  { icon: Boxes, label: '演示持久化与断点恢复' },
]

export function Welcome({ onSuggestion, projectName }: { projectName: string; onSuggestion: (value: string) => void }) {
  return (
    <div className="welcome">
      <BrandMark />
      <h1>我们应该在 <span>{projectName}</span> 中做些什么？</h1>
      <p>描述一个任务，Agent 会直接回答或按需调用工作区工具。</p>
      <div className="suggestions">
        {suggestions.map(({ icon: Icon, label }) => (
          <button key={label} onClick={() => onSuggestion(label)}><Icon size={16} /><span>{label}</span></button>
        ))}
      </div>
    </div>
  )
}
