// Bind acceptance to the actual installed package, never the source helper.
const path=require('node:path'),os=require('node:os')
process.env.WORKBENCH_LIVE_VIRTUAL_INPUT='1'
process.env.WORKBENCH_LIVE_HELPER=path.join(os.homedir(),'Applications/NEXUS Workbench.app/Contents/Resources/workbench/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use')
process.env.WORKBENCH_LIVE_REPORT=path.resolve(__dirname,'../../analysis/computer-virtual-cursor-20261014/installed-results.json')
require('./live-virtual-input.cjs')
