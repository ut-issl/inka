import { expect, type Locator, type Page, test } from '@playwright/test'

/**
 * A review of format 2, against an `inka serve --as e2e` on a throwaway copy
 * of `e2e/fixtures/format-2`, where `bob` holds the ground. The tests share
 * that one project and run in order.
 */

test.describe.configure({ mode: 'serial' })

test('the graph draws the doubt as a defeater, apart from the ground', async ({ page }) => {
  await page.goto('/#/graph')

  const doubt = page.locator('.card[data-id="doubt"]')
  const ground = page.locator('.card[data-id="ground"]')
  await expect(doubt).toContainText('defeater')
  await expect(doubt).toContainText('Defeater standing')
  await expect(doubt).toHaveClass(/card--defeater/)
  await expect(ground).not.toHaveClass(/card--defeater/)
  // The edge to the doubt is dashed and labelled; the one to the ground is neither.
  await expect(page.locator('.react-flow__edge.edge--defeater')).toHaveCount(1)
  await expect(page.locator('.react-flow__edge.edge--defeater')).toContainText('defeater')
})

test('a node is taken in order: the judgement, then the hold, then the accept', async ({ page }) => {
  await page.goto('/#/review/ground')

  // Step 1: the side and the words of a node of the pro side.
  await expect(page.getByRole('article').locator('header')).toContainText('pro')
  const decision = page.getByRole('group', { name: 'Decision' })
  await expect(decision.getByRole('button')).toHaveText([
    'Accept',
    'Place hold',
    'Abstain',
    'Raise defeater',
    'Skip judgement',
    'Skip target',
  ])
  await decision.getByRole('button', { name: 'Accept' }).click()

  // Steps 3 and 4: bob's hold, with what it says, released with a reason.
  const held = page.getByRole('region', { name: 'A hold in force on the node' })
  await expect(held).toContainText('by ? bob on the command line on fiat:ground: the ground is not given')
  await held.getByLabel('Comment').fill('the ground is given')
  await held.getByRole('button', { name: 'Release hold' }).click()

  // Step 5: the release was a record of e2e's own on the ground as it reads,
  // so the accept must say why, as `inka review` asks; then it is recorded.
  const asked = page.getByRole('region', { name: 'A reason is needed' })
  await expect(asked).toContainText('a further record must say why')
  await asked.getByLabel('Comment').fill('the ground is checked')
  await asked.getByRole('button', { name: 'Accept' }).click()
  await expect(page.getByText('Recorded accept of fiat:ground.')).toBeVisible()
  await expect(page.getByRole('navigation', { name: 'Review queue' })).not.toContainText('ground')
})

test('a hold placed with its reason is recorded at once', async ({ page }) => {
  await page.goto('/#/review/root')

  const decision = page.getByRole('group', { name: 'Decision' })
  await expect(decision.getByRole('button', { name: 'Place hold' })).toBeDisabled()
  await decision.getByLabel('Comment').fill('the doubt is not answered')
  await decision.getByRole('button', { name: 'Place hold' }).click()

  await expect(page.getByText('Recorded place hold of objective:root.')).toBeVisible()
})

test('a defeater written from the browser is in the argument, and the judgement is offered again', async ({
  page,
}) => {
  await page.goto('/#/review/ground')

  await page.getByRole('button', { name: 'Raise defeater' }).click()
  const form = page.getByRole('group', { name: 'Raise defeater' })
  await form.getByLabel('Id of the defeater').fill('overreach')
  await form.getByLabel('Text').fill('The ground is **not** given.')
  await expect(form.getByRole('region', { name: 'Preview' }).locator('strong')).toHaveText('not')
  await form.getByRole('button', { name: 'Write defeater' }).click()

  await expect(page.getByText('Wrote defeater fiat:overreach on fiat:ground.')).toBeVisible()
  // The local view has the defeater in it, and the judgement is asked on it.
  await expect(page.getByRole('list', { name: 'defeaters' })).toContainText('The ground is')
  await expect(page.getByRole('region', { name: 'Judgement' })).toBeVisible()
})

/** Holds that nothing on the page moves sideways out of the screen. */
async function noSidewaysScroll(page: Page) {
  const widths = await page.evaluate(() => ({
    page: document.documentElement.scrollWidth,
    view: window.innerWidth,
  }))
  expect(widths.page).toBeLessThanOrEqual(widths.view)
}

/** Holds that every element drawn inside `region` lies within the width of the screen. */
async function withinTheWidth(region: Locator) {
  const outside = await region.evaluate((element) =>
    [element, ...element.querySelectorAll('*')]
      .filter((part) => part.getClientRects().length > 0)
      .map((part) => [part, part.getBoundingClientRect()] as const)
      .filter(([, box]) => box.left < -1 || box.right > window.innerWidth + 1)
      .map(([part, box]) => `${part.tagName.toLowerCase()}.${part.getAttribute('class') ?? ''} at ${box.left}..${box.right}`),
  )
  expect(outside).toEqual([])
}

/** Holds that the row of buttons of the step on screen, the only one, is on screen. */
async function operationsInSight(page: Page) {
  await expect(page.locator('.decision__actions--step')).toHaveCount(1)
  const box = await page.locator('.decision__actions--step').boundingBox()
  expect(box).not.toBeNull()
  expect(box!.y + box!.height).toBeLessThanOrEqual(844 + 1)
  expect(box!.y).toBeGreaterThanOrEqual(0)
}

/**
 * At the width of a phone, on the project as the tests above left it: the
 * review is one column, the sidebar a drawer, the operations at the bottom.
 */
test.describe('at the width of a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true })

  test('the queue is walked from the drawer, and a target is judged, its holds taken and a defeater written', async ({
    page,
  }) => {
    await page.goto('/#/review')
    await noSidewaysScroll(page)

    // The sidebar is a drawer, there only while it is open, and it takes
    // the keyboard; Esc gives the keyboard back.
    await expect(page.getByRole('navigation', { name: 'Review queue' })).toBeHidden()
    const opener = page.getByRole('button', { name: 'Queue and nodes' })
    await opener.click()
    await expect(page.getByRole('button', { name: 'Close' })).toBeFocused()
    await page.keyboard.press('Escape')
    await expect(opener).toBeFocused()
    await opener.click()
    const queue = page.getByRole('navigation', { name: 'Review queue' })
    await expect(queue).toBeVisible()
    await queue.getByText('root', { exact: true }).click()
    await expect(queue).toBeHidden()
    await noSidewaysScroll(page)

    // A defeater is written, and the local view is shown with it.
    await page.getByRole('button', { name: 'Raise defeater' }).click()
    const form = page.getByRole('group', { name: 'Raise defeater' })
    await form.getByLabel('Id of the defeater').fill('narrowly')
    await form.getByLabel('Text').fill('The root is argued on a narrow screen.')
    // Write defeater and Cancel are the row at the bottom edge now.
    await operationsInSight(page)
    await expect(form.getByRole('button', { name: 'Write defeater' })).toBeInViewport()
    await form.getByRole('button', { name: 'Write defeater' }).click()
    await expect(page.getByText('Wrote defeater fiat:narrowly on objective:root.')).toBeVisible()
    await expect(page.getByRole('list', { name: 'defeaters' })).toContainText('narrow screen')

    // Judged again on that view: an abstain, recorded at once.
    await operationsInSight(page)
    await page.getByRole('group', { name: 'Decision' }).getByRole('button', { name: 'Abstain' }).click()
    await expect(page.getByText('Recorded abstain of objective:root.')).toBeVisible()

    // Two holds, one at a time, each with who placed it and why.
    for (const _ of [1, 2]) {
      const held = page.getByRole('region', { name: 'A hold in force on the node' })
      await expect(held).toBeVisible()
      await expect(held).toContainText('on objective:root')
      // The hold has the screen: the local view is folded away.
      await expect(page.locator('details.local__folded')).not.toHaveAttribute('open')
      await expect(page.getByRole('article')).toBeHidden()
      await operationsInSight(page)
      await noSidewaysScroll(page)
      // The hold, its stored text shown whole, breaks within the width.
      await withinTheWidth(held)
      await held.getByRole('button', { name: 'Skip hold' }).click()
    }
  })

  test('the operations stay in sight wherever a long local view is scrolled to', async ({ page }) => {
    await page.goto('/#/review/root')
    const main = page.getByRole('region', { name: 'Review target' })
    // The root is judged as it reads: the row is that of Change decision.
    await expect(page.locator('.decision__actions--step')).toContainText('Change decision')

    for (const at of [0, 0.25, 0.5, 0.75, 1]) {
      await main.evaluate((element, share) => {
        element.scrollTop = (element.scrollHeight - element.clientHeight) * share
      }, at)
      await operationsInSight(page)
    }
    await noSidewaysScroll(page)
  })

  test('everything of a local view is reached by scrolling down alone', async ({ page }) => {
    // A known target, shown whole: the page is read before anything is counted.
    await page.goto('/#/review/root')
    const view = page.getByRole('article')
    await expect(view.getByRole('heading', { level: 2 })).toContainText('objective:root')
    await expect(view.getByRole('region', { name: 'Contract content' })).toBeVisible()
    // The source of a description keeps its whitespace, and wraps.
    await view.getByRole('button', { name: 'Source' }).first().click()
    await expect(view.locator('.description__source').first()).toHaveCSS('white-space', 'pre-wrap')

    // Every element of the local view that is drawn lies within the width of
    // the screen, and none scrolls sideways inside itself: what is below is
    // reached by scrolling down, and nothing else.
    const found = await view.evaluate((article) => {
      const outside: string[] = []
      let drawn = 0
      for (const part of [article, ...article.querySelectorAll('*')]) {
        if (part.getClientRects().length === 0) continue
        drawn += 1
        const box = part.getBoundingClientRect()
        const name = `${part.tagName.toLowerCase()}.${part.getAttribute('class') ?? ''}`
        if (box.left < -1 || box.right > window.innerWidth + 1) outside.push(`${name} at ${box.left}..${box.right}`)
        const sideways = getComputedStyle(part).overflowX
        if ((sideways === 'auto' || sideways === 'scroll') && part.scrollWidth > part.clientWidth + 1) {
          outside.push(`${name} scrolls sideways (${part.scrollWidth} > ${part.clientWidth})`)
        }
      }
      return { drawn, outside }
    })
    // The header, the details, the contract and the links around it.
    expect(found.drawn).toBeGreaterThan(10)
    expect(found.outside).toEqual([])
    await noSidewaysScroll(page)
  })

  test('every card of the graph can be reached at the width of a phone', async ({ page }) => {
    await page.goto('/#/graph')
    await noSidewaysScroll(page)
    // The sidebar is a drawer here too, and the graph has the width.
    await expect(page.getByRole('navigation', { name: 'Review queue' })).toBeHidden()
    await page.getByRole('button', { name: 'Queue and nodes' }).click()
    await expect(page.getByRole('navigation', { name: 'Review queue' })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(page.getByRole('navigation', { name: 'Review queue' })).toBeHidden()
    await page.getByRole('button', { name: /expand all/i }).click()
    await noSidewaysScroll(page)
    const canvas = page.locator('.react-flow')
    const cards = page.locator('.card')
    await expect(cards.first()).toBeVisible()

    // Framed whole, as pinching out does, every card lies on the canvas.
    await page.locator('.react-flow__controls-fitview').click()
    const frame = (await canvas.boundingBox())!
    for (const card of await cards.all()) {
      const box = (await card.boundingBox())!
      expect(box.x + box.width).toBeGreaterThan(frame.x)
      expect(box.x).toBeLessThan(frame.x + frame.width)
      expect(box.y + box.height).toBeGreaterThan(frame.y)
      expect(box.y).toBeLessThan(frame.y + frame.height)
    }

    // A card chosen opens its local view over the graph, as a dialog that
    // has the keyboard; Esc closes it and gives the keyboard back.
    await page.locator('.card[data-id="ground"] .card__open').click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toBeFocused()
    await expect(dialog).toContainText('fiat:ground')
    await noSidewaysScroll(page)
    await page.keyboard.press('Escape')
    await expect(dialog).toBeHidden()
  })
})
