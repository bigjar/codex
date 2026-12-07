'use strict'

const fs = require('node:fs')
const path = require('node:path')

const root = path.resolve(__dirname, '..')
const contractsPath = path.join(root, 'src/generated/contracts.ts')

if (!fs.existsSync(contractsPath)) {
  console.error('Missing generated contracts:', contractsPath)
  process.exit(1)
}
const contractsText = fs.readFileSync(contractsPath, 'utf8')
if (!contractsText.includes('export type DiagnosticsResponseDto')) {
  console.error('Generated contracts missing DiagnosticsResponseDto')
  process.exit(1)
}

const guardedDirs = [path.join(root, 'src/hooks')]
const guardedFiles = [
  path.join(root, 'src/lib/global-events.ts'),
  path.join(root, 'src/lib/thread-format.ts'),
  path.join(root, 'src/components/ApprovalCard.tsx'),
  path.join(root, 'src/components/WorkspaceHeader.tsx'),
  path.join(root, 'src/components/AppOverlays.tsx'),
]

const files = [...guardedFiles]
for (const dir of guardedDirs) {
  if (!fs.existsSync(dir)) continue
  for (const name of fs.readdirSync(dir)) {
    if (name.endsWith('.ts') || name.endsWith('.tsx')) {
      files.push(path.join(dir, name))
    }
  }
}

const MAX_LINE_LEN = 300
const violations = []
for (const file of files) {
  const lines = fs.readFileSync(file, 'utf8').split('\n')
  lines.forEach((line, idx) => {
    if (line.length > MAX_LINE_LEN) {
      violations.push(`${path.relative(root, file)}:${idx + 1} (${line.length} chars)`)
    }
  })
}

if (violations.length) {
  console.error('Hygiene check failed (minified/overlong lines > 300 chars):')
  for (const v of violations) console.error('  -', v)
  process.exit(1)
}

console.log(`PASS: web hygiene check (${files.length} guarded modules + generated contracts verified)`)
