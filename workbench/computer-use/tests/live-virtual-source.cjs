// Short launch command for the authorized NEXUS native acceptance terminal.
const path=require('node:path')
process.env.WORKBENCH_LIVE_VIRTUAL_INPUT='1'
process.env.WORKBENCH_LIVE_HELPER=path.resolve(__dirname,'../bin/nexus-computer-use')
process.env.WORKBENCH_LIVE_REPORT=path.resolve(__dirname,'../../analysis/computer-virtual-cursor-20261014/source-results.json')
require('./live-virtual-input.cjs')
