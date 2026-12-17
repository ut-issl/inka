import { expect, test } from '@playwright/test'

/**
 * Recording decisions, against an `inka serve --as e2e` on a throwaway copy of
 * the `aocs` fixture. The tests share that one project and run in order: each
 * decision changes what the next one finds.
 */

test.describe.configure({ mode: 'serial' })

test('the page says who decisions are recorded as', async ({ page }) => {
  await page.goto('/')

  await expect(page.locator('.masthead__reviewer')).toHaveText('recording as ? e2e')
  await expect(page.getByRole('group', { name: 'Decision' })).toContainText('Recording as ? e2e')
})

test('the controls sit under the whole local view, and a hold waits for its reason', async ({ page }) => {
  await page.goto('/')

  const view = page.getByRole('article')
  const decision = page.getByRole('group', { name: 'Decision' })
  const viewBox = await view.boundingBox()
  const decisionBox = await decision.boundingBox()
  expect(decisionBox!.y).toBeGreaterThanOrEqual(viewBox!.y + viewBox!.height)

  await expect(decision.getByRole('button', { name: 'Place hold' })).toBeDisabled()
  await decision.getByLabel('Comment').fill('the margin is not shown')
  await expect(decision.getByRole('button', { name: 'Place hold' })).toBeEnabled()
})

test('accepting records the decision: the target leaves the queue', async ({ page }) => {
  // A fiat: the first target of the walk is a bind whose evidence is not
  // there, which takes no accept.
  const id = 'mtq_authority_ok'
  const target = `fiat:${id}`
  await page.goto(`/#/review/${id}`)
  await expect(page.getByRole('heading', { level: 2 })).toHaveText(target)
  const queue = page.getByRole('navigation', { name: 'Review queue' })
  const before = await queue.locator('.queue__target').count()

  await page.getByRole('group', { name: 'Decision' }).getByRole('button', { name: 'Accept' }).click()

  await expect(page.getByText(`Recorded accept of ${target}.`)).toBeVisible()
  await expect(queue.locator('.queue__target')).toHaveCount(before - 1)
  await expect(queue.locator('.queue__id', { hasText: new RegExp(`^${id}$`) })).toHaveCount(0)

  // The record is in the project, not in the page: a fresh load agrees, and
  // the accepted leaf now counts as established.
  await page.reload()
  await expect(queue.locator('.queue__target')).toHaveCount(before - 1)
  await page.goto(`/#/review/${id}`)
  await expect(page.locator('.local__header')).toContainText('Established')
})

test('a decision is one write: nothing else is ever sent that could change the project', async ({ page }) => {
  const writes: string[] = []
  page.on('request', (request) => {
    if (request.method() !== 'GET') writes.push(`${request.method()} ${new URL(request.url()).pathname}`)
  })
  await page.goto('/#/review/rate_sensor_available')

  await page.getByRole('group', { name: 'Decision' }).getByRole('button', { name: 'Accept' }).click()
  await expect(page.getByText('Recorded accept of fiat:rate_sensor_available.')).toBeVisible()

  // The page computes the decision; the server is asked once to write what
  // it wrote. This server records unsigned, so nothing is signed.
  expect(writes).toEqual(['POST /api/write'])
})

test('the local view beside the graph takes a judgement, and the node stays selected after it', async ({ page }) => {
  const id = 'fdir_transition_ok'
  await page.goto(`/#/graph/${id}`)
  const panel = page.getByRole('region', { name: 'Selected node' })
  const decision = panel.getByRole('group', { name: 'Decision' })

  // Under the whole local view, as on the review surface.
  const viewBox = await panel.getByRole('article').boundingBox()
  const decisionBox = await decision.boundingBox()
  expect(decisionBox!.y).toBeGreaterThanOrEqual(viewBox!.y + viewBox!.height)

  await decision.getByLabel('Comment').fill('the transition time is not shown')
  await decision.getByRole('button', { name: 'Place hold' }).click()

  await expect(panel.getByText(`Recorded place hold of fiat:${id}.`)).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`#/graph/${id}$`))
  // The page is read again, and the steps offer what the node takes now.
  await expect(panel.getByRole('heading', { name: 'Your judgement' })).toBeVisible()
})

test('at the width of a phone, the same steps are taken in the local view over the graph', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const id = 'safemode_power_positive'
  await page.goto(`/#/graph/${id}`)
  const dialog = page.getByRole('dialog')
  const decision = dialog.getByRole('group', { name: 'Decision' })

  await decision.getByRole('button', { name: 'Accept' }).click()

  await expect(dialog.getByText(`Recorded accept of fiat:${id}.`)).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`#/graph/${id}$`))
})
