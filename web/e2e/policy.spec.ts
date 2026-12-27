import { expect, test } from '@playwright/test'

/**
 * The policy page, against an `inka serve --as e2e` on a throwaway copy of
 * `e2e/fixtures/policy`: a project whose policy no one has
 * accepted. The tests share that one project and run in order.
 */

test.describe.configure({ mode: 'serial' })

test('the policy page is reached from the top of the page and lists every part of a first version', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('link', { name: 'Policy' }).click()

  const policy = page.getByRole('region', { name: 'Policy review' })
  await expect(policy).toContainText('replaces no version: a first version')
  await expect(policy).toContainText('parts that changed: 3')
  await expect(policy.getByRole('heading', { level: 3 })).toHaveText([
    /^\[1\/3\] role:lead added · acceptances missing$/,
    /^\[2\/3\] rule:accept fiat \* added · acceptances missing$/,
    /^\[3\/3\] list added · acceptances missing$/,
    // The conversion of names to accounts, which a page that records offers.
    'Names and accounts',
  ])
  // Nothing is offered on a part before the version replaced is confirmed.
  await expect(policy.getByRole('button', { name: 'Accept' })).toHaveCount(0)
})

test('a link followed while the page is still opening the review is not undone', async ({ page }) => {
  // The page opens the review by replacing the address, once it is on
  // screen. A reader who follows a link at the top before that — here in the
  // first task after the link is in the document — goes where the link says:
  // the address they went to is not replaced (#823).
  await page.addInitScript(() => {
    const observer = new MutationObserver(() => {
      const link = [...document.querySelectorAll('a')].find((each) => each.textContent === 'Policy')
      if (link === undefined) return
      observer.disconnect()
      setTimeout(() => link.click(), 0)
    })
    observer.observe(document, { childList: true, subtree: true })
  })
  await page.goto('/')

  await expect(page.getByRole('region', { name: 'Policy review' })).toContainText(
    'replaces no version: a first version',
  )
  await expect(page).toHaveURL(/#\/policy$/)
})

test('a role says who each member written as an account is, from the records alone', async ({ page }) => {
  const asked: string[] = []
  page.on('request', (request) => {
    if (!['127.0.0.1', 'localhost'].includes(new URL(request.url()).hostname)) asked.push(request.url())
  })
  await page.goto('/#/policy')

  // No record of the project is signed, so no name is known for the account
  // beside the comment `erin`; the page says so, and asks no provider.
  const role = page.getByRole('region', { name: /\] role:lead / })
  await expect(role.getByRole('list', { name: 'Who each account is' }).getByRole('listitem')).toHaveText([
    'id(github:42): nothing is known of this account: no record is signed by it; `inka review --policy --online` asks GitHub',
  ])
  expect(asked).toEqual([])
})

test('the effect of a rule opens to the node, the opening of its description and the requirement before and after', async ({
  page,
}) => {
  await page.goto('/#/policy')

  const rule = page.getByRole('region', { name: /rule:accept fiat/ })
  const summary = rule.getByText('selects 1 node; the requirement of 1 changes')
  await expect(rule.getByText('before: the built-in requirement')).toBeHidden()
  await summary.click()

  await expect(rule.getByText('ground (fiat): The operating limits are set by the operator.')).toBeVisible()
  await expect(rule.getByText('before: the built-in requirement')).toBeVisible()
  await expect(rule.getByText('after: `accept fiat *`: role(lead, 1)')).toBeVisible()
})

test('an accept of a part, once the version replaced is confirmed, is one write that stores the version', async ({
  page,
}) => {
  const writes: Array<{ append: string[]; files: Record<string, string> }> = []
  page.on('request', (request) => {
    if (request.method() === 'POST' && new URL(request.url()).pathname.endsWith('/api/write')) {
      writes.push(request.postDataJSON() as (typeof writes)[number])
    }
  })
  await page.goto('/#/policy')
  await page.getByRole('button', { name: 'Confirm' }).click()

  const list = page.getByRole('region', { name: /\] list / })
  await list.getByRole('button', { name: 'Accept' }).click()

  await expect(page.getByText('Recorded accept of list, replacing no version.')).toBeVisible()
  await expect(list).toContainText('your last judgement on it: accept')
  await expect(list).toContainText('no acceptance missing')
  // One write: the record on the part as the line appended, and the version of the policy beside the records.
  expect(writes).toHaveLength(1)
  expect(writes[0]!.append).toHaveLength(1)
  expect(JSON.parse(writes[0]!.append[0]!)).toMatchObject({ v: 3, target: 'policy:list', label: 'accept' })
  expect(Object.keys(writes[0]!.files)).toEqual([expect.stringMatching(/^records\/policies\/[0-9a-f]{64}\.inkapolicy$/)])

  // The record is in the project, not in the page: a fresh load agrees.
  await page.reload()
  await expect(page.getByRole('region', { name: /\] list / })).toContainText('your last judgement on it: accept')
})

test('a further record on the same part must say why, and a hold is listed until it is released', async ({ page }) => {
  await page.goto('/#/policy')
  await page.getByRole('button', { name: 'Confirm' }).click()
  // A part no other test records on: what this test finds is what it wrote.
  const role = page.getByRole('region', { name: /\] role:lead / })
  await role.getByRole('button', { name: 'Accept' }).click()
  await expect(page.getByText('Recorded accept of role:lead, replacing no version.')).toBeVisible()
  await expect(role).toContainText('your last judgement on it: accept')

  // The core refuses a second record without a reason, and the page asks for it.
  await role.getByRole('button', { name: 'Abstain' }).click()
  await expect(role.getByRole('alert')).toContainText('a further record must say why')
  await expect(role.getByRole('button', { name: 'Place hold' })).toBeDisabled()
  await role.getByLabel('Comment').fill('who is the lead?')
  await role.getByRole('button', { name: 'Place hold' }).click()
  await expect(page.getByText('Recorded hold of role:lead, replacing no version.')).toBeVisible()

  // The hold is in force on the part, and takes its release.
  const holds = page.getByRole('region', { name: 'Holds in force on parts' })
  await expect(holds).toContainText('role:lead: on hold by ? e2e in inka serve: who is the lead?')
  const hold = holds.getByRole('group', { name: 'Hold on role:lead' })
  await hold.getByLabel('Comment').fill('it is said in the roster')
  await hold.getByRole('button', { name: 'Release hold' }).click()
  await expect(
    page.getByText(/^Recorded release of sha256:[0-9a-f]+ \(on role:lead\), replacing no version\.$/),
  ).toBeVisible()
  await expect(page.getByRole('region', { name: 'Holds in force on parts' })).toHaveCount(0)
})

test('the names in a role are converted from the page as the command converts them, and GitHub is asked only when told', async ({
  page,
}) => {
  const conversions: Array<{ roles: string[]; online: boolean; state: unknown }> = []
  const beyond: string[] = []
  page.on('request', (request) => {
    const url = new URL(request.url())
    if (request.method() === 'POST' && url.pathname.endsWith('/api/accounts')) {
      conversions.push(request.postDataJSON() as (typeof conversions)[number])
    }
    if (!['127.0.0.1', 'localhost'].includes(url.hostname)) beyond.push(request.url())
  })
  await page.goto('/#/policy')

  // The role `lead` names `e2e` by name; GitHub is not asked unless the box is ticked.
  const accounts = page.getByRole('region', { name: 'Names and accounts' })
  await expect(accounts.getByRole('checkbox', { name: 'lead' })).toBeChecked()
  await expect(accounts.getByRole('checkbox', { name: /^Ask GitHub for the account of each name/ })).not.toBeChecked()
  await accounts.getByRole('button', { name: 'Convert names to accounts' }).click()

  // No record of the fixture is signed, so the name is left, with the reason, and the file is not written:
  // what `inka policy accounts` says of the same project.
  await expect(accounts.getByRole('list', { name: 'What became of each member' }).getByRole('listitem')).toHaveText([
    'role `lead`: `e2e` is left: no record is signed under it; ticking the box asks GitHub',
  ])
  await expect(accounts.getByRole('status', { name: 'What the conversion did' })).toContainText(
    'nothing was converted: `project.inkapolicy` is not written',
  )
  // One request, to the server alone, with the state of the page and without the network.
  expect(conversions).toHaveLength(1)
  expect(conversions[0]).toMatchObject({ roles: ['lead'], online: false })
  expect(conversions[0]!.state).toBeTruthy()
  expect(beyond).toEqual([])

  // The policy is as it was: the role still names its member by name on a fresh load.
  await page.reload()
  await expect(
    page.getByRole('region', { name: 'Names and accounts' }).getByRole('checkbox', { name: 'lead' }),
  ).toBeChecked()
})
