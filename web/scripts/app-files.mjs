// Puts beside the bundle of the application opened directly what it is
// served with: `app/_headers`, the policy every answer carries, and
// `app/app-config.json`, the settings that make the page that application.
// `npm run build:app` runs it after Vite has emptied and filled `app/public`,
// so what is deployed from there is whole.
//
// node scripts/app-files.mjs [<app directory>]

import { copyFileSync, existsSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

/** The files served beside the bundle, from the application's directory. */
const FILES = ['_headers', 'app-config.json']

const app = resolve(process.argv[2] ?? join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'app'))
const served = join(app, 'public')

if (!existsSync(join(served, 'index.html'))) {
  console.error(`${served} holds no bundle: build it first`)
  process.exit(1)
}
for (const name of FILES) {
  if (!existsSync(join(app, name))) {
    console.error(`${join(app, name)} is missing: the application is not served without it`)
    process.exit(1)
  }
  copyFileSync(join(app, name), join(served, name))
}
console.log(`${FILES.join(' and ')} are in ${served}`)
