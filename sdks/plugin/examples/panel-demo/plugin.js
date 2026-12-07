// An example plugin with panel extensions only: a star rating interface, a
// timeline layout and a stats module.
// Build: npx majan-plugin build   (file sources are read relative to this file)
// Each source in src/ is a classic script that runs in a sandboxed frame
// without fetch or XHR; it reaches the panel only through `window.majan`.
// The frame source is public: keep no secrets in it.
import { readFileSync } from 'node:fs'

import { access, definePlugin, panelInterface, panelLayout, panelModule } from '@majan/plugin-sdk'

const read = ['*']

// The stats module counts the collections in `read`. With "*" it asks the
// server for the list and falls back to these when the bridge refuses that.
const statsConfig = { read, fallback: ['articles', 'pages'] }

export default definePlugin({
  id: 'panel_demo',
  version: '1.0.0',
  name: { ar: 'عرض الإضافات', en: 'Panel demo' },
  description: {
    ar: 'واجهة تقييم بالنجوم، وعرض زمني للعناصر، وصفحة إحصاءات.',
    en: 'A star rating interface, a timeline layout and a stats page.',
  },
  panel: {
    access: access({ read, write: [] }),
    interfaces: {
      stars: panelInterface({
        label: { ar: 'نجوم', en: 'Stars' },
        types: ['integer'],
        file: './src/stars.js',
      }),
    },
    layouts: {
      timeline: panelLayout({
        label: { ar: 'خط زمني', en: 'Timeline' },
        file: './src/timeline.js',
      }),
    },
    modules: {
      stats: panelModule({
        label: { ar: 'إحصاءات', en: 'Stats' },
        icon: 'chart-bar',
        // A source built in code: the configuration goes in front of the file.
        source:
          `var STATS_CONFIG = ${JSON.stringify(statsConfig)};\n` +
          readFileSync(new URL('./src/stats.js', import.meta.url), 'utf8'),
      }),
    },
  },
})
