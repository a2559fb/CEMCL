import type { Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme-without-fonts'
import ReleaseDownloads from './components/ReleaseDownloads.vue'
import './font.css'
import './custom.css'

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component('ReleaseDownloads', ReleaseDownloads)
  },
} satisfies Theme
