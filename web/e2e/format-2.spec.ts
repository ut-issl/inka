import { expect, test } from '@playwright/test'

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
  await expect(held).toContainText('by bob on fiat:ground: the ground is not given')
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
