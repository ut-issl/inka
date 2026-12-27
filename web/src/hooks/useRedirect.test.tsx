import { render, screen, waitFor } from '@testing-library/react'
import { HashRouter, type Navigator, type Path, Route, Router, Routes, useLocation } from 'react-router'
import { afterEach, describe, expect, test } from 'vitest'

import { Redirect } from './useRedirect'

/** A navigator that only notes the addresses it is asked to put in place of the one in force. */
function noting(): { navigator: Navigator; replaced: Array<Partial<Path>> } {
  const replaced: Array<Partial<Path>> = []
  const navigator: Navigator = {
    createHref: (to) => String(to),
    encodeLocation: (to) => ({ pathname: String(to), search: '', hash: '' }),
    go: () => {},
    push: () => {},
    replace: (to) => {
      replaced.push(typeof to === 'string' ? { pathname: to } : to)
    },
  }
  return { navigator, replaced }
}

function Where() {
  const { pathname, search, hash } = useLocation()
  return <p data-testid="where">{`${pathname}${search}${hash}`}</p>
}

afterEach(() => window.history.replaceState(null, '', '#/'))

describe('a redirect', () => {
  test('replaces the address it was rendered at', () => {
    // Arrange: what is on screen is of the address in force.
    window.history.replaceState(null, '', '#/review')
    const { navigator, replaced } = noting()

    // Act
    render(
      <Router location="/review" navigator={navigator}>
        <Redirect to="/review/a" />
      </Router>,
    )

    // Assert
    expect(replaced).toMatchObject([{ pathname: '/review/a' }])
  })

  test('is dropped when the reader has gone to another address since the render that asked for it', () => {
    // Arrange: the reader followed a link to the policy page, and the render
    // of the address before it is put on screen all the same.
    window.history.replaceState(null, '', '#/policy')
    const { navigator, replaced } = noting()

    // Act
    render(
      <Router location="/review" navigator={navigator}>
        <Redirect to="/review/a" />
      </Router>,
    )

    // Assert: the address the reader went to is left alone.
    expect(replaced).toEqual([])
    expect(window.location.hash).toBe('#/policy')
  })

  test.each([
    ['', '/review'],
    ['#', '/review'],
    ['#/', '/review'],
    ['#nowhere', '/review'],
    ['#/no where/%E3%81%82?x=1&y=a b#z', '/review'],
    ['#/nowhere?', '/review'],
  ])('is made from the address `%s`, however the router reads it', async (address, to) => {
    // Arrange
    window.history.replaceState(null, '', address === '' ? window.location.pathname : address)

    // Act
    render(
      <HashRouter>
        <Where />
        <Routes>
          <Route path="/review" element={<p>the review</p>} />
          <Route path="*" element={<Redirect to="/review" />} />
        </Routes>
      </HashRouter>,
    )

    // Assert
    await waitFor(() => expect(screen.getByTestId('where')).toHaveTextContent(to))
    expect(screen.getByText('the review')).toBeInTheDocument()
    expect(window.location.hash).toBe(`#${to}`)
  })
})
