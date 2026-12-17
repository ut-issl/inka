import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'

import { App } from './App'
import { directConfig } from './direct/config'
import { DirectApp } from './direct/DirectApp'
import '@fontsource-variable/inter'
import './styles/app.css'

const root = document.getElementById('root')
if (!root) throw new Error('missing #root element')

// The same bundle runs under `inka serve` and as the application opened
// directly in a browser; only the latter serves its settings.
void directConfig().then((config) => {
  createRoot(root).render(<StrictMode>{config ? <DirectApp config={config} /> : <App />}</StrictMode>)
})
