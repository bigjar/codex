import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import './styles.css'
import './workspace-theme.css'
import './developer.css'
import './shell.css'
import './navigation-layout.css'
import './interaction-surfaces.css'
import './conversation.css'
import './app-theme.css'
import {flushDrafts} from './lib/drafts'

window.nexusFlushDrafts=flushDrafts

if (window.workbenchDesktop) {
  void window.workbenchDesktop.getInfo().then(info => {
    document.documentElement.dataset.desktopPlatform = info.platform
  })
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
