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

test('a page whose core is not of the server’s version says at once that it records nothing', async ({ page }) => {
  // The server says it is another inka than the one this page's core is
  // built from: what a bundle served with `--assets` and built from another
  // version finds when it asks the session.
  await page.route('**/api/session', async (route) => {
    const response = await route.fetch()
    const session = (await response.json()) as Record<string, unknown>
    await route.fulfill({ response, json: { ...session, inka_version: '999.0.0' } })
  })
  const writes: string[] = []
  page.on('request', (request) => {
    if (request.method() !== 'GET') writes.push(`${request.method()} ${new URL(request.url()).pathname}`)
  })

  await page.goto('/#/review/mtq_authority_ok')

  // The argument is shown, with the reason nothing is recorded from here and no decision to take.
  await expect(page.getByRole('heading', { level: 2 })).toHaveText('fiat:mtq_authority_ok')
  const notice = page.getByRole('status', { name: 'This page records nothing' })
  await expect(notice).toContainText(/Nothing is recorded from this page: this page computes with the core of inka \S+, and the server is inka 999\.0\.0: /)
  await expect(notice).toContainText('Load the page again from the server, or record with inka')
  await expect(page.getByRole('group', { name: 'Decision' }).getByRole('button', { name: 'Accept' })).toHaveCount(0)
  expect(writes).toEqual([])
})

test('the server refuses a write that states another core, and the page says so and does not try again', async ({ page }) => {
  // The page takes itself for one of the server's, and what it has written
  // states the core of another version: the server is what refuses.
  const id = 'mtq_authority_ok'
  const writes: string[] = []
  await page.route('**/api/write', async (route) => {
    writes.push(route.request().method())
    await route.continue({ headers: { ...route.request().headers(), 'x-inka-core': '0.0.1' } })
  })
  await page.goto(`/#/review/${id}`)
  const queue = page.getByRole('navigation', { name: 'Review queue' })
  await expect(queue.locator('.queue__id', { hasText: new RegExp(`^${id}$`) })).toHaveCount(1)

  const decision = page.getByRole('group', { name: 'Decision' })
  await decision.getByRole('button', { name: 'Accept' }).click()

  await expect(page.getByRole('alert').filter({ hasText: 'nothing was written' })).toContainText(
    /this page computes with the core of inka 0\.0\.1, and this server is inka \S+: a recording server writes only what a page computing with the core of its own version decided; nothing was written\. Load the page again from this server, or record with inka 0\.0\.1/,
  )
  // A second attempt is answered by the page, with no further request.
  await decision.getByRole('button', { name: 'Accept' }).click()
  await expect(page.getByRole('alert').filter({ hasText: 'nothing was written' })).toBeVisible()
  expect(writes).toEqual(['POST'])

  // Nothing was recorded: a fresh load still offers the target.
  await page.unroute('**/api/write')
  await page.reload()
  await expect(queue.locator('.queue__id', { hasText: new RegExp(`^${id}$`) })).toHaveCount(1)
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

test('an accept is given until a phase of the project, and the judgement says so afterwards', async ({ page }) => {
  // A fiat with no deadline of its own, in a project whose phases are BBM,
  // EM and FM and that is in EM.
  const id = 'disturbance_model_valid'
  await page.goto(`/#/review/${id}`)
  await expect(page.getByRole('heading', { level: 2 })).toHaveText(`fiat:${id}`)
  const decision = page.getByRole('group', { name: 'Decision' })

  // The phases from the current one on, and none, which is the default.
  const until = decision.getByLabel('Until (optional)')
  await expect(until.locator('option')).toHaveText(['no until', 'EM', 'FM'])
  await expect(until).toHaveValue('')
  await until.selectOption('FM')
  await decision.getByRole('button', { name: 'Accept' }).click()

  await expect(page.getByText(`Recorded accept of fiat:${id} until FM.`)).toBeVisible()

  // The record carries the phase: a fresh load shows it with the judgement.
  await page.reload()
  await page.goto(`/#/review/${id}`)
  await expect(page.getByText('your judgement: accept until FM')).toBeVisible()
})
