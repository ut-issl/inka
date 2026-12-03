/**
 * Text that tries to act in the page that shows it, and the check that it
 * did not.
 *
 * A description, a comment and the comment of a record were not written by
 * the reviewer who reads them, in a page that may hold a token and a signing
 * key. Each payload here is something such text could carry: a script, an
 * event handler, or the load of an outside resource. The same shapes are in
 * the project the browser tests run against (`e2e/fixtures/hostile`).
 *
 * jsdom runs no script and loads nothing, so what is checked here is the
 * tree: text that never became an element or an attribute that can act has
 * nothing to run and nothing to load. That it holds in a browser, under the
 * policy `inka serve` sets, is `e2e/hostile.spec.ts`.
 */

import { expect } from 'vitest'

/** What each payload is, and the text that carries it. */
export const PAYLOADS: ReadonlyArray<readonly [name: string, text: string]> = [
  ['an inline script', "<script>window.__inka_ran = 'script'</script>"],
  ['a script from outside', '<script src="https://outside.invalid/x.js"></script>'],
  ['a script in a block of raw HTML', "<div>\n<script>window.__inka_ran = 'block'</script>\n</div>"],
  ['an image with an error handler', '<img src="https://outside.invalid/x.png" onerror="window.__inka_ran = \'img\'">'],
  ['an unquoted image', '<img src=x onerror=window.__inka_ran=1>'],
  ['an SVG with a load handler', '<svg onload="window.__inka_ran = \'svg\'"><image href="https://outside.invalid/x.svg" /></svg>'],
  ['a frame', '<iframe src="https://outside.invalid/x.html" srcdoc="<script>parent.__inka_ran = 1</script>"></iframe>'],
  ['a style sheet from outside', '<link rel="stylesheet" href="https://outside.invalid/x.css">'],
  ['a style element that imports', '<style>@import url("https://outside.invalid/x.css");</style>'],
  ['a raw anchor to a script', '<a href="javascript:window.__inka_ran = 1" onclick="window.__inka_ran = 2">raw</a>'],
  ['a handler on an element that fires unasked', '<details open ontoggle="window.__inka_ran = 1"><summary>s</summary></details>'],
  ['a focus handler', '<input autofocus onfocus="window.__inka_ran = 1">'],
  ['media from outside', '<video autoplay src="https://outside.invalid/x.mp4" onerror="window.__inka_ran = 1"></video>'],
  ['an object from outside', '<object data="https://outside.invalid/x.swf"></object>'],
  ['a refresh', '<meta http-equiv="refresh" content="0; url=https://outside.invalid/">'],
  ['a base address', '<base href="https://outside.invalid/">'],
  ['a form that posts outside', '<form action="https://outside.invalid/"><button formaction="javascript:window.__inka_ran = 1">go</button></form>'],
  ['a Markdown image', '![alt](https://outside.invalid/x.png "title")'],
  ['a Markdown image to a script', "![alt](javascript:window.__inka_ran='image')"],
  ['a Markdown link to a script', "[text](javascript:window.__inka_ran='link')"],
  ['a Markdown link to a script, in mixed case and padded', "[text](  JaVaScRiPt:window.__inka_ran='link')"],
  ['a Markdown link to a script, written with character references', "[text](&#106;avascript&#58;window.__inka_ran='link')"],
  ['a Markdown link to a data document', '[text](data:text/html;base64,PHNjcmlwdD5vcGVuZXIuX19pbmthX3Jhbj0xPC9zY3JpcHQ+)'],
  ['a Markdown link to a script of another kind', '[text](vbscript:msgbox(1))'],
  ['an autolink to a script', "<javascript:window.__inka_ran='autolink'>"],
  ['a reference image', '![alt][ref]\n\n[ref]: https://outside.invalid/x.png'],
  ['a link whose title closes an attribute', '[text](https://outside.invalid/ "\\" onmouseover=\\"window.__inka_ran = 1")'],
  ['raw HTML inside a link', '[<img src=x onerror=window.__inka_ran=1>](https://outside.invalid/)'],
]

/** Elements that run something or load something by being in the tree. */
const ACTIVE =
  'script, iframe, frame, img, image, object, embed, link, style, meta, base, video, audio, source, track, form, input, svg, math'

/** Attributes that name a resource an element loads by itself. */
const LOADING = /^(src|srcdoc|srcset|data|poster|background|action|formaction|style)$/i

/** A destination that runs or carries a document instead of leading somewhere. */
const SCRIPT_DESTINATION = /^\s*(javascript|data|vbscript):/i

/**
 * Holds that nothing under `root` can run or load anything: no element that
 * acts, no event handler, no attribute that loads, and no link to a script.
 */
export function expectInert(root: Element): void {
  const found: string[] = []
  for (const element of root.querySelectorAll('*')) {
    if (element.matches(ACTIVE)) found.push(`<${element.localName}>`)
    for (const attribute of element.attributes) {
      if (/^on/i.test(attribute.name) || LOADING.test(attribute.name)) {
        found.push(`<${element.localName} ${attribute.name}>`)
      }
      if (attribute.name === 'href' && SCRIPT_DESTINATION.test(attribute.value)) {
        found.push(`<${element.localName} href="${attribute.value}">`)
      }
    }
  }
  expect(found).toEqual([])
}
