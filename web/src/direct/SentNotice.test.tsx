// What the page says of a sending, outcome by outcome, and what the list of
// held work offers while one runs.

import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { SentHeld } from './branchSource'
import { HeldPanel, oneToken, SentNotice } from './DirectApp'
import type { HeldItem } from './held'

const item: HeldItem = {
  id: 'one',
  made: '2026-12-16T00:00:00Z',
  what: 'decision',
  target: 'claim:link',
  viewHash: 'hash',
  side: 'pro',
  label: 'accept',
  appends: {},
  files: {},
  basis: {},
}

const COMPARE = 'https://github.com/owner/repo/compare/main...inka/iwata?expand=1'

describe('what the page says of a sending', () => {
  test.each<[string, SentHeld, string]>([
    [
      'sent into the pull request of the branch',
      { outcome: 'sent', commit: 'abcdef0123', branch: 'feature', items: 3, pull: { number: 7, url: 'https://x/7', opened: false } },
      'Sent 3 held items as one commit, abcdef0, onto feature, in its pull request: #7.',
    ],
    [
      'sent with a pull request opened',
      { outcome: 'sent', commit: 'c1', branch: 'inka/iwata', items: 1, pull: { number: 8, url: 'https://x/8', opened: true } },
      'Sent 1 held item as one commit, c1, onto inka/iwata, and a pull request was opened: #8.',
    ],
    [
      'nothing new to commit',
      { outcome: 'already', branch: 'feature' },
      'Nothing new to commit: feature already holds the work.',
    ],
    [
      'the branch moved',
      { outcome: 'moved' },
      'The branch moved since it was read: nothing was committed. It is read again; the held judgements on targets whose content changed are marked.',
    ],
    [
      'not known',
      { outcome: 'unknown', branch: 'feature', message: 'GitHub did not answer' },
      'It is not known whether the work was sent: GitHub did not answer. It may still arrive. The work is still held here. Look at feature on GitHub; sending again is safe, since a record already on a branch is not added to it twice.',
    ],
    [
      'not what the page listed',
      { outcome: 'changed' },
      'Nothing was sent: what is held changed in another tab since this page listed it. The list below is what is held now; send again to send that.',
    ],
    [
      'being sent in another tab',
      { outcome: 'busy' },
      'Nothing was sent: this work is being sent or changed in another tab. Try again once that has ended.',
    ],
    ['failed', { outcome: 'failed', message: 'GitHub answered 500' }, 'Nothing was sent: GitHub answered 500.'],
  ])('%s', (_name, sent, text) => {
    // Act
    const { container } = render(<SentNotice sent={sent} />)

    // Assert
    expect(container.textContent?.replace(/\s+/g, ' ').trim()).toBe(text)
  })

  test('a commit made says so, and one not made does not', () => {
    // Act
    const made = render(<SentNotice sent={{ outcome: 'sent', commit: 'c1', branch: 'feature', items: 2 }} />)
    const notMade = render(<SentNotice sent={{ outcome: 'already', branch: 'feature' }} />)

    // Assert
    expect(made.container.textContent).toContain('Sent 2 held items as one commit')
    expect(notMade.container.textContent).not.toContain('as one commit')
  })

  test('a pull request that was not opened links to GitHub’s page for opening it, and offers no retry', () => {
    // Act
    render(
      <SentNotice
        sent={{
          outcome: 'unopened',
          commit: 'c1',
          branch: 'inka/iwata',
          items: 2,
          base: 'main',
          compare: COMPARE,
          message: 'Validation Failed',
        }}
      />,
    )

    // Assert
    const said = screen.getByRole('alert').textContent?.replace(/\s+/g, ' ') ?? ''
    expect(said).toContain('The commit c1 of 2 held items is on inka/iwata, but its pull request into main was not opened: Validation Failed')
    expect(screen.getByRole('link', { name: 'open a pull request from inka/iwata' })).toHaveAttribute('href', COMPARE)
    expect(screen.queryByRole('button')).toBeNull()
  })

  test('a file the reviewer’s open pull request already changes sends to that pull request, opened in the application', () => {
    // Act
    render(
      <SentNotice
        sent={{
          outcome: 'elsewhere',
          path: 'argument/mission.inka',
          branch: 'inka/iwata',
          pull: { number: 4, url: 'https://github.com/owner/repo/pull/4', opened: false },
          page: '/owner/repo/pull/4',
        }}
      />,
    )

    // Assert
    const text = screen.getByRole('alert').textContent?.replace(/\s+/g, ' ') ?? ''
    expect(text).toContain('Nothing was sent: your open pull request #4 (inka/iwata) already changes argument/mission.inka')
    expect(screen.getByRole('link', { name: '#4' })).toHaveAttribute('href', 'https://github.com/owner/repo/pull/4')
    expect(screen.getByRole('link', { name: 'opened here' })).toHaveAttribute('href', '/owner/repo/pull/4')
  })

  test('work sent that the browser could not forget says where it is, and that sending again adds nothing', () => {
    // Act
    render(
      <SentNotice
        sent={{
          outcome: 'unforgotten',
          sent: { outcome: 'sent', commit: 'c1', branch: 'feature', items: 1 },
          message: 'the browser storage refused',
        }}
      />,
    )

    // Assert
    const text = screen.getByRole('alert').textContent?.replace(/\s+/g, ' ') ?? ''
    expect(text).toContain('Sent 1 held item as one commit, c1, onto feature.')
    expect(text).toContain('could not forget the work (the browser storage refused)')
    expect(text).toContain('sending it again adds nothing')
  })
})

describe('the requests of one sending', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  test('carry one token, taken once as the sending starts, however many they are', async () => {
    // Arrange
    let taken = 0
    const tokens = {
      access: async () => {
        taken += 1
        return `ghu_${taken}`
      },
    }
    const asked: (string | null)[] = []
    vi.stubGlobal('fetch', async (_url: string, init?: RequestInit) => {
      asked.push(new Headers(init?.headers).get('Authorization'))
      return new Response('{}')
    })

    // Act
    const request = await oneToken(tokens)()
    await request('https://api.github.com/a')
    await request('https://api.github.com/b', { method: 'POST', body: '{}' })

    // Assert
    expect(taken).toBe(1)
    expect(asked).toEqual(['Bearer ghu_1', 'Bearer ghu_1'])
  })
})

describe('the list of held work', () => {
  test('offers to send, and to undo', async () => {
    // Arrange
    const onSend = vi.fn()
    const onUndo = vi.fn()
    render(<HeldPanel state={{ work: { base: 'c0', items: [item] }, affected: [] }} onUndo={onUndo} onSend={onSend} />)

    // Act
    await userEvent.click(screen.getByRole('button', { name: 'Send as one commit' }))
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }))

    // Assert
    expect(onSend).toHaveBeenCalledTimes(1)
    // Asked to send what is listed, by its ids.
    expect(onSend).toHaveBeenCalledWith(['one'])
    expect(onUndo).toHaveBeenCalledWith(item)
  })

  test('S5: while a sending runs, neither a second sending nor an undo is offered', () => {
    // Act
    render(
      <HeldPanel state={{ work: { base: 'c0', items: [item] }, affected: [] }} onUndo={() => {}} onSend={() => {}} sending />,
    )

    // Assert
    expect(screen.getByRole('button', { name: 'Sending…' })).toBeDisabled()
    expect(screen.getByRole('button', { name: 'Undo' })).toBeDisabled()
  })
})
