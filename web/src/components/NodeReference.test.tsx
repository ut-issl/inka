import { act, fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import { node, snapshot } from '../test/factory'
import { NodeReference } from './NodeReference'

const target = snapshot([
  node('sensor', { mode: 'fiat', namespace: 'pointing', description: 'The star tracker meets **its accuracy**.' }),
]).nodes[0]!

function renderReference(defined = true) {
  render(
    <MemoryRouter>
      <NodeReference node={defined ? target : undefined} id="sensor" to="/review/sensor" />
    </MemoryRouter>,
  )
}

describe('NodeReference', () => {
  test('is a link to the node, readable without any hover', () => {
    renderReference()

    expect(screen.getByRole('link', { name: 'sensor' })).toHaveAttribute('href', '/review/sensor')
    expect(screen.queryByRole('note')).toBeNull()
  })

  test('previews the node’s mode, id, namespace, status and description on hover', async () => {
    const user = userEvent.setup()
    renderReference()

    await user.hover(screen.getByRole('link', { name: 'sensor' }))

    const preview = await screen.findByRole('note', { name: 'Preview of sensor' })
    expect(preview).toHaveTextContent('fiat:sensor')
    expect(preview).toHaveTextContent('pointing')
    expect(preview).toHaveTextContent('Not established')
    expect(preview).toHaveTextContent('The star tracker meets its accuracy.')
    expect(preview.querySelector('strong')).toHaveTextContent('its accuracy')
  })

  test('previews on keyboard focus too', async () => {
    const user = userEvent.setup()
    renderReference()

    await user.tab()

    expect(await screen.findByRole('note', { name: 'Preview of sensor' })).toBeInTheDocument()
  })

  test('a preview offers no decision and no control of its own', async () => {
    const user = userEvent.setup()
    renderReference()

    await user.hover(screen.getByRole('link', { name: 'sensor' }))
    const preview = await screen.findByRole('note')

    expect(preview.querySelector('button, input, textarea, form')).toBeNull()
  })

  test('a reference to a node the argument does not define is still a link, without a preview', async () => {
    const user = userEvent.setup()
    renderReference(false)

    await user.hover(screen.getByRole('link', { name: 'sensor' }))

    expect(screen.queryByRole('note')).toBeNull()
  })

  describe('the timer a click leaves behind', () => {
    afterEach(() => {
      vi.unstubAllGlobals()
      vi.useRealTimers()
    })

    // A click enters the link and then focuses it. The library starts a
    // timer for each and remembers the second alone, so the first is never
    // cancelled.
    function enterThenFocus(link: HTMLElement) {
      fireEvent.pointerEnter(link, { pointerType: 'mouse' })
      fireEvent.focus(link)
    }

    test('does not open the preview after the pointer and the focus have gone', () => {
      vi.useFakeTimers()
      renderReference()
      const link = screen.getByRole('link', { name: 'sensor' })

      enterThenFocus(link)
      fireEvent.pointerLeave(link, { pointerType: 'mouse' })
      fireEvent.blur(link)
      act(() => {
        vi.advanceTimersByTime(1000)
      })

      expect(screen.queryByRole('note')).toBeNull()
    })

    test('opens the preview while the pointer stays', () => {
      vi.useFakeTimers()
      renderReference()

      fireEvent.pointerEnter(screen.getByRole('link', { name: 'sensor' }), { pointerType: 'mouse' })
      act(() => {
        vi.advanceTimersByTime(1000)
      })

      expect(screen.getByRole('note', { name: 'Preview of sensor' })).toBeInTheDocument()
    })

    test('asks nothing of the page once the link is gone, also when the page itself is', () => {
      vi.useFakeTimers()
      const { unmount } = render(
        <MemoryRouter>
          <NodeReference node={target} id="sensor" to="/review/sensor" />
        </MemoryRouter>,
      )
      enterThenFocus(screen.getByRole('link', { name: 'sensor' }))
      unmount()

      // What a test run does when a file ends: the page is taken away while
      // the timer is still to fire. Updating a component then throws.
      let thrown: unknown
      vi.stubGlobal('window', undefined)
      try {
        vi.runAllTimers()
      } catch (error) {
        thrown = error
      } finally {
        // Put back before anything else runs: the test's own cleanup needs it.
        vi.unstubAllGlobals()
      }

      expect(thrown).toBeUndefined()
    })
  })
})
