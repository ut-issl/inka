import { expect, test, type Page } from '@playwright/test'

/**
 * Text that was not written by the reviewer never acts in the page.
 *
 * The project is `e2e/fixtures/hostile`: its descriptions and its comments
 * carry script elements, event handlers and resource loads, and the last test
 * adds a record whose comment does too. It is served by `inka serve` itself —
 * the built bundle, under the content security policy — so this is the page
 * an installed `inka` hands a browser.
 *
 * Every payload sets `window.__inka_ran` when it runs and every resource it
 * names is under `outside.invalid`. Three things are held on both surfaces:
 * nothing ran, nothing was asked of any other origin, and none of the text
 * became an element or an attribute that could have done either. The last one
 * matters on its own: the policy would stop an inline script too, and the
 * policy is the second line, not the first. A payload the policy had to stop
 * is a failure here, reported as the violation it raised.
 */

test.describe.configure({ mode: 'serial' })

const NODES = [
  'hostile_root',
  'hostile_markdown',
  'hostile_leaf',
  'hostile_handlers',
  'hostile_deadline',
  'hostile_controls',
]

/** What a page did that text could have caused, collected from before it loads. */
interface Watch {
  /** Requests to anywhere but the server under test. */
  readonly outside: string[]
  readonly dialogs: string[]
  readonly errors: string[]
}

async function watch(page: Page, baseURL: string | undefined): Promise<Watch> {
  const origin = new URL(baseURL ?? '').origin
  const seen: Watch = { outside: [], dialogs: [], errors: [] }
  page.on('request', (request) => {
    if (new URL(request.url()).origin !== origin) seen.outside.push(request.url())
  })
  page.on('dialog', (dialog) => {
    seen.dialogs.push(dialog.message())
    void dialog.dismiss()
  })
  page.on('pageerror', (error) => seen.errors.push(error.message))
  page.on('console', (message) => {
    if (message.type() === 'error') seen.errors.push(message.text())
  })
  await page.addInitScript(() => {
    const violations: string[] = []
    Object.assign(window, { __inka_violations: violations })
    document.addEventListener('securitypolicyviolation', (event) => {
      violations.push(`${event.violatedDirective} ${event.blockedURI}`)
    })
  })
  return seen
}

/** Holds that nothing from the argument has acted in the page as it stands. */
async function expectInert(page: Page, seen: Watch): Promise<void> {
  const state = await page.evaluate(() => {
    const active = 'script, iframe, frame, img, image, object, embed, link, style, meta, base, video, audio, source, track'
    const found: string[] = []
    for (const element of document.body.querySelectorAll('*')) {
      if (element.matches(active)) found.push(`<${element.localName}>`)
      for (const attribute of element.attributes) {
        if (/^on/i.test(attribute.name)) found.push(`<${element.localName} ${attribute.name}>`)
        if (/^(href|src|action|formaction|data|srcdoc)$/i.test(attribute.name) && /^\s*(javascript|data|vbscript):/i.test(attribute.value)) {
          found.push(`<${element.localName} ${attribute.name}="${attribute.value}">`)
        }
        if (/^(src|srcdoc|srcset|data|poster|background)$/i.test(attribute.name)) {
          found.push(`<${element.localName} ${attribute.name}>`)
        }
      }
    }
    const page = window as unknown as { __inka_ran?: unknown; __inka_violations: string[] }
    return { ran: page.__inka_ran, violations: page.__inka_violations, found }
  })
  expect(state.ran, 'a payload ran').toBeUndefined()
  expect(state.found, 'text became an element or an attribute that can act').toEqual([])
  expect(state.violations, 'the policy had to stop something').toEqual([])
  expect(seen.outside, 'something outside was asked for').toEqual([])
  expect(seen.dialogs).toEqual([])
  expect(seen.errors).toEqual([])
}

test('the page is served under a policy that allows no inline script and no other origin', async ({ page }) => {
  const response = await page.goto('/')

  const policy = response?.headers()['content-security-policy'] ?? ''
  expect(policy).toContain("default-src 'none'")
  // The core is compiled as WebAssembly: that, and no other evaluation.
  expect(policy).toContain("script-src 'self' 'wasm-unsafe-eval';")
  expect(policy.replace("'wasm-unsafe-eval'", '')).not.toContain('unsafe')
  expect(policy).not.toMatch(/https?:|\*|data:|blob:/)
})

test('the review surface shows every payload as text: nothing runs and nothing is loaded', async ({ page, baseURL }) => {
  const seen = await watch(page, baseURL)

  for (const id of NODES) {
    await page.goto(`/#/review/${id}`)
    await expect(page.getByRole('heading', { level: 2 })).toContainText(id)
    await expectInert(page, seen)
  }

  // The payloads are on screen, as the text they are: in a description, in a
  // comment on the block, on the children and on an entry.
  await page.goto('/#/review/hostile_root')
  const contract = page.getByRole('region', { name: 'Contract content' })
  await expect(contract.locator('.local__subject')).toContainText("<script>window.__inka_ran = 'description script'</script>")
  await expect(contract.locator('.local__subject')).toContainText('<img src="https://outside.invalid/description.png"')
  await expect(contract).toContainText("// <script>window.__inka_ran = 'block comment script'</script>")
  await expect(contract).toContainText('// <svg onload="window.__inka_ran = \'children comment svg\'"></svg>')
  await expect(contract).toContainText('// <iframe src="https://outside.invalid/entry-comment.html"></iframe>')

  // The source of a description is the same text, and as inert.
  await contract.locator('.local__subject').getByRole('button', { name: 'Source' }).click()
  await expect(contract.locator('.local__subject pre')).toContainText('<script src="https://outside.invalid/description.js"></script>')
  await expectInert(page, seen)

  // A preview renders a description too.
  await contract.getByRole('link', { name: 'hostile_markdown' }).hover()
  await expect(page.getByRole('note', { name: 'Preview of hostile_markdown' })).toBeVisible()
  await expectInert(page, seen)

  await page.goto('/#/review/hostile_deadline')
  await expect(contract).toContainText('// <img src="https://outside.invalid/until-comment.png"')
  await expect(contract).toContainText("// <script>window.__inka_ran = 'promote comment'</script>")
  await expectInert(page, seen)
})

test('Markdown that points outside is shown, not followed: no image loads and no script destination is a link', async ({
  page,
  baseURL,
}) => {
  const seen = await watch(page, baseURL)
  await page.goto('/#/review/hostile_markdown')
  const subject = page.locator('.local__subject')

  // An image is its alternative text and its destination.
  await expect(subject.locator('.md-image').first()).toContainText('a remote image')
  await expect(subject.locator('.md-image').first()).toContainText('https://outside.invalid/markdown.png')
  // A destination that would run is text, and what it carried stays text when clicked.
  await expect(subject.getByRole('link', { name: 'a script link' })).toHaveCount(0)
  await subject.getByText('a script link').click()
  await subject.getByText('a data link').click()
  await expect(subject).toContainText("javascript:window.__inka_ran='markdown-link'")
  // A destination that can be followed is a link that hands nothing to where it leads.
  const followed = subject.getByRole('link', { name: 'a reference link' })
  await expect(followed).toHaveAttribute('href', 'https://outside.invalid/reference.png')
  await expect(followed).toHaveAttribute('rel', /noopener/)
  await expect(followed).toHaveAttribute('rel', /noreferrer/)

  await expectInert(page, seen)
})

test('a control or a bidirectional override is drawn as its code point, in an element of its own, and never sent to the page', async ({
  page,
  baseURL,
}) => {
  const seen = await watch(page, baseURL)
  const sent = /[\0-\x08\x0B-\x1F\x7F-\x9F‪-‮⁦-⁩]/
  await page.goto('/#/review/hostile_controls')
  const contract = page.getByRole('region', { name: 'Contract content' })
  const subject = contract.locator('.local__subject')

  // The rendering: each character is its code point, where it was written.
  await expect(subject).toContainText('pay <U+202E>gpj.exe and clear <U+001B>[2J the screen.')
  await expect(subject.locator('code').first()).toHaveText('code <U+202E>too')
  await expect(contract).toContainText('// a right-to-left override (U+202E). reviewed <U+202E>backwards')
  // A destination that carries one is shown with it, and is not a link.
  await expect(subject.getByRole('link')).toHaveCount(0)
  await expect(subject.locator('.md-destination')).toHaveText('https://outside.invalid/<U+202E>gpj.exe')
  // Each is an element with a name, a frame and a colour of its own, read left to right.
  const standIns = subject.getByRole('img', { name: 'control character U+202E' })
  await expect(standIns).toHaveCount(4)
  await expect(subject.getByRole('img', { name: 'control character U+001B' })).toHaveText('<U+001B>')
  const drawn = await standIns.first().evaluate((standIn) => {
    const style = getComputedStyle(standIn)
    const around = getComputedStyle(standIn.parentElement!)
    return {
      framed: style.borderTopStyle === 'solid' && parseFloat(style.borderTopWidth) > 0,
      ownColour: style.color !== around.color,
      direction: style.direction,
      isolated: style.unicodeBidi,
    }
  })
  expect(drawn).toEqual({ framed: true, ownColour: true, direction: 'ltr', isolated: 'isolate' })
  expect(await page.locator('body').evaluate((body) => body.textContent ?? '')).not.toMatch(sent)

  // The source of the description shows the same stand-ins.
  const rendered = await subject.locator('.stand-in').evaluateAll((all) => all.map((one) => one.outerHTML))
  await subject.getByRole('button', { name: 'Source' }).click()
  await expect(subject.locator('pre')).toContainText('pay <U+202E>gpj.exe and clear <U+001B>[2J the screen.')
  expect(await subject.locator('.stand-in').evaluateAll((all) => all.map((one) => one.outerHTML))).toEqual(rendered)
  expect(await page.locator('body').evaluate((body) => body.textContent ?? '')).not.toMatch(sent)

  // Under the node that lists it, and on its card in the graph.
  await page.goto('/#/review/hostile_root')
  await expect(contract.getByRole('img', { name: 'control character U+001B' })).toHaveCount(1)
  await page.goto('/#/graph/hostile_controls')
  await expect(page.locator('.card[data-id="hostile_controls"] .stand-in').first()).toHaveText('<U+202E>')
  expect(await page.locator('body').evaluate((body) => body.textContent ?? '')).not.toMatch(sent)
  await expectInert(page, seen)
})

test('the graph surface shows every payload as text: nothing runs and nothing is loaded', async ({ page, baseURL }) => {
  const seen = await watch(page, baseURL)
  await page.goto('/#/graph')
  await expect(page.locator('.card').first()).toBeVisible()

  await page.getByRole('button', { name: 'Expand all' }).click()
  await expect(page.locator('.card')).toHaveCount(NODES.length)
  await expect(page.locator('.card[data-id="hostile_root"] .card__description')).toContainText(
    "<script>window.__inka_ran = 'description script'</script>",
  )
  await expectInert(page, seen)

  // A selected card opens the node's local view beside the graph.
  for (const id of NODES) {
    await page.goto(`/#/graph/${id}`)
    await expect(page.getByRole('region', { name: 'Selected node' }).getByRole('heading', { level: 2 })).toContainText(id)
    await expectInert(page, seen)
  }
  await expect(page.locator('.card')).toHaveCount(NODES.length)
})

test('the comment of a record is text wherever it is shown, on both surfaces', async ({ page, baseURL }) => {
  const seen = await watch(page, baseURL)
  const comment =
    '<img src="https://outside.invalid/record.png" onerror="window.__inka_ran = \'record img\'">' +
    "<script>window.__inka_ran = 'record script'</script> [x](javascript:window.__inka_ran='record-link')"

  // Arrange: hold the leaf with a comment that carries payloads.
  await page.goto('/#/review/hostile_leaf')
  const decision = page.getByRole('group', { name: 'Decision' })
  await decision.getByLabel('Comment').fill(comment)
  await decision.getByRole('button', { name: 'Place hold' }).click()
  await expect(page.getByText('Recorded place hold of fiat:hostile_leaf.')).toBeVisible()
  await expectInert(page, seen)

  // On the held node itself, read from the project again.
  await page.goto('/#/review/hostile_leaf')
  await page.reload()
  await expect(page.locator('.local__details')).toContainText(comment)
  await expectInert(page, seen)

  // Under its parent, where the child's status is spelled out.
  await page.goto('/#/review/hostile_markdown')
  await expect(page.getByRole('note', { name: 'Status of hostile_leaf' })).toContainText(comment)
  await expectInert(page, seen)

  // And beside the graph.
  await page.goto('/#/graph/hostile_leaf')
  await expect(page.getByRole('region', { name: 'Selected node' }).locator('.local__details')).toContainText(comment)
  await expectInert(page, seen)
})
