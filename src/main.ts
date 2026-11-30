import { createPinia } from 'pinia'
import { createApp } from 'vue'
import App from './App.vue'
import { startTheme } from './theme'
import { setupGlobalTooltip } from './tooltip'
import './styles/tokens.css'
import './styles/base.css'

startTheme()
// The web view's own menu offers Reload and Back, and F5 or Ctrl+R reloads on Windows: either
// would throw away the work on the page. Text keeps the menu, for copy and paste; a development
// build keeps all of it, for Inspect and reloading.
if (!import.meta.env.DEV) {
  addEventListener('contextmenu', (e) => {
    const at = e.target as HTMLElement | null
    if (at?.closest('input, textarea, [contenteditable]:not([contenteditable="false"])')) return
    if (getSelection()?.toString()) return
    e.preventDefault()
  })
  addEventListener('keydown', (e) => {
    if (e.key === 'F5' || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'r')) e.preventDefault()
  }, { capture: true })
}
createApp(App).use(createPinia()).mount('#app')
setupGlobalTooltip()
