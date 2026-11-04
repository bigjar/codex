const path=require('node:path')
process.env.WORKBENCH_LIVE_HELPER=path.join(require('node:os').homedir(),
  'Applications/NEXUS Workbench.app/Contents/Resources/workbench/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use')
process.env.WORKBENCH_LIVE_REPORT=path.resolve(__dirname,'../../analysis/computer-input-20261014/installed-input-results.json')
require('./live-input.cjs')
