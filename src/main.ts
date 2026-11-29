import { createPinia } from 'pinia'
import { createApp } from 'vue'
import App from './App.vue'
import { startTheme } from './theme'
import { setupGlobalTooltip } from './tooltip'
import './styles/tokens.css'
import './styles/base.css'

startTheme()
createApp(App).use(createPinia()).mount('#app')
setupGlobalTooltip()
