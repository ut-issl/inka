import { expect, test, type Page } from '@playwright/test'

/**
 * Terms, figures and tables, as the page an installed `inka` hands a browser
 * shows them (`web-ui.md`, Contract text).
 *
 * The project is `e2e/fixtures/items`: `wheels` refers to the term `rw`
 * twice and to the figure `aocs::layout`, once inside the text of a Markdown
 * link; the body of `rw` refers to the figure; `budget_ok` refers to the
 * table `budget`. It is served by `inka serve` itself — the built bundle,
 * under the content security policy — so the image of the figure is shown
 * as that policy lets it be, and the last test records a decision.
 */

test.describe.configure({ mode: 'serial' })

/** What the policy had to stop, and what the page asked of anywhere but its server. */
interface Watch {
  readonly outside: string[]
  readonly errors: string[]
}

async function watch(page: Page, baseURL: string | undefined): Promise<Watch> {
  const origin = new URL(baseURL ?? '').origin
  const seen: Watch = { outside: [], errors: [] }
  page.on('request', (request) => {
    const url = new URL(request.url())
    if (url.origin !== origin && url.protocol !== 'blob:' && url.protocol !== 'data:') seen.outside.push(request.url())
  })
  page.on('pageerror', (error) => seen.errors.push(error.message))
  await page.addInitScript(() => {
    const violations: string[] = []
    Object.assign(window, { __inka_violations: violations })
    document.addEventListener('securitypolicyviolation', (event) => {
      violations.push(`${event.violatedDirective} ${event.blockedURI}`)
    })
  })
  return seen
}

async function expectClean(page: Page, seen: Watch): Promise<void> {
  const violations = await page.evaluate(() => (window as unknown as { __inka_violations: string[] }).__inka_violations)
  expect(violations, 'the policy had to stop something').toEqual([])
  expect(seen.outside, 'something outside was asked for').toEqual([])
  expect(seen.errors).toEqual([])
}

const contract = (page: Page) => page.getByRole('region', { name: 'Contract content' })
const subject = (page: Page) => contract(page).locator('.local__subject')
const shownItem = (page: Page, name: string) => contract(page).getByRole('article', { name })

test('a reference in a description is the display name, linked to the item, with a preview on pointing at it', async ({
  page,
  baseURL,
}) => {
  const seen = await watch(page, baseURL)
  await page.goto('/#/review/wheels')

  // The text is the expanded one, and each place a reference stands is a link.
  await expect(subject(page)).toContainText(
    'Each reaction wheel is mounted as in Figure: wheel layout, and a spare reaction wheel is carried.',
  )
  const wheel = subject(page).getByRole('link', { name: 'reaction wheel' })
  await expect(wheel).toHaveCount(2)
  await expect(wheel.first()).toHaveAttribute('href', '#/items/rw')

  // Pointing at it previews the item.
  await wheel.first().hover()
  const preview = page.getByRole('note', { name: 'Preview of reaction wheel' })
  await expect(preview).toBeVisible()
  await expect(preview).toContainText('term:reaction wheel')
  await expect(preview).toContainText('// As the supplier names it.')
  await expect(preview).toContainText('A flywheel whose speed is changed')

  // And so does reaching it with the keyboard.
  await page.mouse.move(0, 0)
  await expect(preview).toBeHidden()
  await subject(page).getByRole('link', { name: 'Figure: wheel layout' }).first().focus()
  await expect(page.getByRole('note', { name: 'Preview of Figure: wheel layout' })).toBeVisible()
  await expectClean(page, seen)
})

test('inside the text of a Markdown link a reference is the display name only, and the link written around it wins', async ({
  page,
}) => {
  await page.goto('/#/review/wheels')

  const written = subject(page).getByRole('link', { name: 'the drawing of Figure: wheel layout' })
  await expect(written).toHaveAttribute('href', 'https://outside.invalid/layout')
  await expect(written.locator('a')).toHaveCount(0)
  // One link to the figure of its own in the description: the other place stands inside the link.
  await expect(subject(page).locator('a.item-reference', { hasText: 'Figure: wheel layout' })).toHaveCount(1)
})

test('the source of a description is the expanded text the hash is computed from', async ({ page }) => {
  await page.goto('/#/review/wheels')

  await subject(page).getByRole('button', { name: 'Source' }).click()

  await expect(subject(page).locator('pre')).toHaveText(
    'Each reaction wheel is mounted as in Figure: wheel layout, and a spare reaction wheel is carried.\n' +
      'See [the drawing of Figure: wheel layout](https://outside.invalid/layout).',
  )
})

test('the local view shows the items the target refers to, also through another item, and a reference leads to its item', async ({
  page,
}) => {
  await page.goto('/#/review/wheels')

  // In the order of the walk: the term, then the figure both the description and the term refer to.
  const items = contract(page).getByRole('list', { name: 'items' }).getByRole('article')
  await expect(items).toHaveCount(2)
  await expect(items.nth(0)).toHaveAccessibleName('term reaction wheel')
  await expect(items.nth(1)).toHaveAccessibleName('figure Figure: wheel layout')
  const term = shownItem(page, 'term reaction wheel')
  await expect(term).toContainText('// As the supplier names it.')
  await expect(term).toContainText('A flywheel whose speed is changed to exchange angular momentum')
  const figure = shownItem(page, 'figure Figure: wheel layout')
  await expect(figure).toContainText('The pyramid layout of the four wheels.')
  await expect(figure).toContainText('file: "figures/wheel-layout.svg"')

  // A reference in the description goes to the item on the view, and the address stays the target's.
  await subject(page).getByRole('link', { name: 'reaction wheel' }).first().click()
  await expect(term).toBeFocused()
  expect(new URL(page.url()).hash).toBe('#/review/wheels')
  // And so does one in the body of an item.
  await term.getByRole('link', { name: 'Figure: wheel layout' }).click()
  await expect(figure).toBeFocused()

  // The node that lists `wheels` reaches none of them: it shows no item, and
  // a reference in the entry leads to the page that lists every item.
  await page.goto('/#/review/root')
  await expect(contract(page).getByRole('list', { name: 'items' })).toHaveCount(0)
  await contract(page).getByRole('list', { name: 'supporters' }).getByRole('link', { name: 'momentum budget' }).click()
  await expect(page).toHaveURL(/#\/items\/budget$/)
  await expect(page.getByRole('article', { name: 'table momentum budget' })).toBeFocused()
})

test('the image of a figure is shown as an image element, fetched by the digest of the local view, under the policy', async ({
  page,
  baseURL,
}) => {
  const seen = await watch(page, baseURL)
  const asked: Array<{ url: string; type: string | undefined; status: number }> = []
  page.on('response', (response) => {
    if (response.url().includes('/api/files/figures/')) {
      asked.push({ url: response.url(), type: response.headers()['content-type'], status: response.status() })
    }
  })
  await page.goto('/#/review/wheels')

  const image = shownItem(page, 'figure Figure: wheel layout').getByRole('img', { name: 'Figure: wheel layout' })
  await expect(image).toBeVisible()
  await expect.poll(() => image.evaluate((element: HTMLImageElement) => element.complete && element.naturalWidth)).toBe(240)
  // It is drawn as the file says: the policy it is served under lets its own style apply.
  const wheel = await image.evaluate((element: HTMLImageElement) => {
    const canvas = document.createElement('canvas')
    canvas.width = element.naturalWidth
    canvas.height = element.naturalHeight
    const context = canvas.getContext('2d')!
    context.drawImage(element, 0, 0)
    return [...context.getImageData(120, 50, 1, 1).data]
  })
  expect(wheel).toEqual([0x0e, 0x74, 0x90, 255])
  // Once it is shown the page says nothing in its place.
  await expect(shownItem(page, 'figure Figure: wheel layout').locator('.figure__state')).toHaveCount(0)

  // Asked of this server, by the path and the digest, and answered as an SVG image.
  expect(asked).toHaveLength(1)
  expect(new URL(asked[0]!.url).pathname).toBe('/api/files/figures/wheel-layout.svg')
  expect(new URL(asked[0]!.url).searchParams.get('sha256')).toMatch(/^[0-9a-f]{64}$/)
  expect(asked[0]).toMatchObject({ type: 'image/svg+xml', status: 200 })
  // Nothing of the file is in the document but the element that loads it.
  await expect(contract(page).locator('svg, object, embed, iframe')).toHaveCount(0)
  await expectClean(page, seen)
})

test('the page of the items lists every item with the nodes that refer to it, and each node leads to its local view', async ({
  page,
  baseURL,
}) => {
  const seen = await watch(page, baseURL)
  await page.goto('/#/review/wheels')

  await page.getByRole('navigation', { name: 'Surfaces' }).getByRole('link', { name: 'Items' }).click()

  await expect(page.getByRole('heading', { name: 'Terms, figures and tables' })).toBeVisible()
  const list = page.getByRole('list', { name: 'Items' })
  await expect(list.getByRole('article')).toHaveCount(3)
  // The figure, by its full id: `wheels` refers to it, and nothing reaches it through another item alone.
  const figure = list.getByRole('article', { name: 'figure Figure: wheel layout' })
  await expect(figure.getByRole('heading')).toContainText('aocs::layout')
  await expect(figure.getByRole('list', { name: 'Referred to by' }).getByRole('link')).toHaveText(['wheels'])
  await expect(figure.getByRole('img', { name: 'Figure: wheel layout' })).toBeVisible()
  const term = list.getByRole('article', { name: 'term reaction wheel' })
  await expect(term).toContainText('#aocs')
  await expect(term.getByRole('list', { name: 'Referred to by' }).getByRole('link')).toHaveText(['wheels'])
  const table = list.getByRole('article', { name: 'table momentum budget' })
  await expect(table.getByRole('list', { name: 'Referred to by' }).getByRole('link')).toHaveText(['budget_ok'])
  // Its body is drawn as the table it is written as, and no row is left as text.
  await expect(table.getByRole('columnheader')).toHaveCount(15)
  await expect(table.getByRole('columnheader').first()).toHaveText('wheel')
  await expect(table.getByRole('columnheader').last()).toHaveText('margin in month 14')
  await expect(table.getByRole('cell').last()).toHaveText('16 %')
  await expect(table.locator('.item__body')).not.toContainText('|')
  // It is wider than its card: it scrolls in a box of its own, by the pointer
  // and by the keyboard, and the page is no wider for it.
  const box = table.getByRole('region', { name: 'Table' })
  const sizes = await box.evaluate((element) => ({ whole: element.scrollWidth, seen: element.clientWidth }))
  expect(sizes.whole).toBeGreaterThan(sizes.seen)
  await expect(table.getByRole('columnheader').last()).not.toBeInViewport()
  expect(await box.evaluate((element) => ((element.scrollLeft = element.scrollWidth), element.scrollLeft))).toBeGreaterThan(0)
  await expect(table.getByRole('columnheader').last()).toBeInViewport()
  await box.evaluate((element) => (element.scrollLeft = 0))
  await box.focus()
  await expect(box).toBeFocused()
  await page.keyboard.press('ArrowRight')
  await expect.poll(() => box.evaluate((element) => element.scrollLeft)).toBeGreaterThan(0)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)

  // Narrowed to one kind.
  await page.getByRole('group', { name: 'Kind' }).getByRole('button', { name: 'Tables (1)' }).click()
  await expect(list.getByRole('article')).toHaveCount(1)

  // A node of an item is a link to that node.
  await table.getByRole('link', { name: 'budget_ok' }).click()
  await expect(page).toHaveURL(/#\/review\/budget_ok$/)
  await expect(page.getByRole('heading', { level: 2 })).toContainText('budget_ok')
  await expectClean(page, seen)
})

test('a figure whose file changed or cannot be fetched is not shown, and its target cannot be accepted until the page is reloaded', async ({
  page,
}) => {
  const judgement = page.getByRole('region', { name: 'Judgement' })
  const figure = shownItem(page, 'figure Figure: wheel layout')

  // The server answers that the file no longer has the digest.
  await page.route('**/api/files/figures/**', (route) => route.fulfill({ status: 409 }))
  await page.goto('/#/review/wheels')
  await expect(figure.getByRole('alert')).toContainText('The image has changed since the page was read, and is not shown')
  await expect(figure.getByRole('img')).toHaveCount(0)
  await expect(judgement.getByRole('status', { name: 'A figure is not shown' })).toContainText(
    'The image of “Figure: wheel layout” has changed since the page was read: the target cannot be accepted until the page is reloaded.',
  )
  await expect(judgement.getByRole('button', { name: 'Accept' })).toHaveCount(0)
  await expect(judgement.getByRole('button', { name: 'Place hold' })).toBeVisible()

  // The file cannot be fetched at all.
  await page.unroute('**/api/files/figures/**')
  await page.route('**/api/files/figures/**', (route) => route.fulfill({ status: 404 }))
  await page.reload()
  await expect(figure.getByRole('alert')).toContainText('The image could not be fetched: the server answered 404')
  await expect(judgement.getByRole('button', { name: 'Accept' })).toHaveCount(0)

  // Read again from a server that answers with the file, the image is shown and the accept is offered.
  await page.unroute('**/api/files/figures/**')
  await judgement.getByRole('status', { name: 'A figure is not shown' }).getByRole('button', { name: 'Reload' }).click()
  await expect(figure.getByRole('img', { name: 'Figure: wheel layout' })).toBeVisible()
  await expect(judgement.getByRole('button', { name: 'Accept' })).toBeVisible()
})

test('a target that refers to a figure is accepted once its image is on screen', async ({ page }) => {
  await page.goto('/#/review/wheels')
  const judgement = page.getByRole('region', { name: 'Judgement' })
  await expect(shownItem(page, 'figure Figure: wheel layout').getByRole('img')).toBeVisible()

  await judgement.getByRole('button', { name: 'Accept' }).click()

  await expect(page.getByText('Recorded accept of fiat:wheels.')).toBeVisible()
})
