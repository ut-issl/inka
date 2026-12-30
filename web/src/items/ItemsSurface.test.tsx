import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { HashRouter, Route, Routes } from 'react-router'
import { describe, expect, test, vi } from 'vitest'

import type { Snapshot } from '../generated/Snapshot'
import { viewOf } from '../model/view'
import { edge, node, snapshot } from '../test/factory'
import { image, item, listed, reference, text } from '../test/items'
import { ItemsSurface } from './ItemsSurface'

/**
 * `wheels` refers to the term `rw`, whose body refers to the figure
 * `layout`; `root` refers to `layout` itself. Nothing refers to `budget`.
 */
function page(): Snapshot {
  const built = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('wheels', { mode: 'fiat' }),
    edge('root', 'wheels'),
  ])
  built.items = [
    listed(item('budget', 'table', 'momentum budget', [text('Wheel 1 keeps 30 %.')])),
    listed(item('layout', 'figure', 'Figure 1', [text('The pyramid layout.')], { figure: image('figures/layout.svg') }), {
      referred_by: ['root'],
      reached_by: ['wheels'],
    }),
    listed(
      item('rw', 'term', 'reaction wheel', [text('A **flywheel**, mounted as in '), reference('layout', 'Figure 1'), text('.')], {
        comment: 'As the supplier names it.',
      }),
      { tags: ['aocs', 'hardware'], referred_by: ['wheels'] },
    ),
  ]
  return built
}

function renderAt(path: string, shown: Snapshot = page()) {
  window.history.replaceState(null, '', `#${path}`)
  const surface = <ItemsSurface snapshot={shown} nodes={viewOf(shown).nodes} />
  return render(
    <HashRouter>
      <Routes>
        <Route path="/items/:id?" element={surface} />
        <Route path="/review/:id" element={<p>a local view</p>} />
      </Routes>
    </HashRouter>,
  )
}

const shownItems = () =>
  within(screen.getByRole('list', { name: 'Items' }))
    .getAllByRole('article')
    .map((one) => one.getAttribute('aria-label'))

describe('ItemsSurface', () => {
  test('lists every term, figure and table, also one nothing refers to', () => {
    renderAt('/items')

    expect(screen.getByRole('heading', { name: 'Terms, figures and tables' })).toBeInTheDocument()
    expect(shownItems()).toEqual(['table momentum budget', 'figure Figure 1', 'term reaction wheel'])
    const table = screen.getByRole('article', { name: 'table momentum budget' })
    expect(table).toHaveTextContent('No node refers to it.')
  })

  test('shows each item in full: its kind, display name, id, comment, body, tags and the image of a figure', async () => {
    renderAt('/items')

    const term = screen.getByRole('article', { name: 'term reaction wheel' })
    expect(within(term).getByRole('heading')).toHaveTextContent('term:reaction wheelrw')
    expect(term).toHaveTextContent('// As the supplier names it.')
    expect(within(term).getByText('flywheel').tagName).toBe('STRONG')
    expect(term).toHaveTextContent('#aocs #hardware')
    const figure = screen.getByRole('article', { name: 'figure Figure 1' })
    expect(await within(figure).findByRole('img', { name: 'Figure 1' })).toHaveAttribute(
      'src',
      `./api/files/figures/layout.svg?sha256=${'a'.repeat(64)}`,
    )
    expect(figure).toHaveTextContent('file: "figures/layout.svg"')
  })

  test('says the nodes that refer to an item apart from those that reach it through other items, each a link to the node', () => {
    renderAt('/items')

    const figure = screen.getByRole('article', { name: 'figure Figure 1' })
    const direct = within(figure).getByRole('list', { name: 'Referred to by' })
    const through = within(figure).getByRole('list', { name: 'Reached through other items by' })
    expect(within(direct).getByRole('link', { name: 'root' })).toHaveAttribute('href', '#/review/root')
    expect(within(through).getByRole('link', { name: 'wheels' })).toHaveAttribute('href', '#/review/wheels')
    const term = screen.getByRole('article', { name: 'term reaction wheel' })
    expect(within(term).queryByRole('list', { name: 'Reached through other items by' })).toBeNull()
  })

  test('a node of an item leads to the local view of that node', async () => {
    const user = userEvent.setup()
    renderAt('/items')
    const term = screen.getByRole('article', { name: 'term reaction wheel' })

    await user.click(within(term).getByRole('link', { name: 'wheels' }))

    expect(await screen.findByText('a local view')).toBeInTheDocument()
    expect(window.location.hash).toBe('#/review/wheels')
  })

  test('the address of an item goes to it, and gives it the keyboard', () => {
    const scrolled = vi.spyOn(Element.prototype, 'scrollIntoView')
    renderAt('/items/layout')

    const figure = screen.getByRole('article', { name: 'figure Figure 1' })
    expect(figure).toHaveFocus()
    expect(scrolled).toHaveBeenCalled()
    scrolled.mockRestore()
  })

  test('a reference in a body leads to the item it names on this page', async () => {
    const user = userEvent.setup()
    renderAt('/items')
    const term = screen.getByRole('article', { name: 'term reaction wheel' })

    await user.click(within(term).getByRole('link', { name: 'Figure 1' }))

    expect(window.location.hash).toBe('#/items/layout')
    await waitFor(() => expect(screen.getByRole('article', { name: 'figure Figure 1' })).toHaveFocus())
  })

  test('narrows the list to one kind, and says how many of each there are', async () => {
    const user = userEvent.setup()
    renderAt('/items')
    const kinds = screen.getByRole('group', { name: 'Kind' })
    expect(within(kinds).getAllByRole('button').map((button) => button.textContent)).toEqual([
      'All (3)',
      'Terms (1)',
      'Figures (1)',
      'Tables (1)',
    ])

    await user.click(within(kinds).getByRole('button', { name: 'Figures (1)' }))

    expect(shownItems()).toEqual(['figure Figure 1'])
    expect(within(kinds).getByRole('button', { name: 'Figures (1)' })).toHaveAttribute('aria-pressed', 'true')
    await user.click(within(kinds).getByRole('button', { name: 'All (3)' }))
    expect(shownItems()).toHaveLength(3)
  })

  test('an item asked for by its address is shown whatever kind the list is narrowed to', async () => {
    const user = userEvent.setup()
    renderAt('/items')
    await user.click(screen.getByRole('button', { name: 'Terms (1)' }))

    await user.click(within(screen.getByRole('article', { name: 'term reaction wheel' })).getByRole('link', { name: 'Figure 1' }))

    await waitFor(() => expect(screen.getByRole('article', { name: 'figure Figure 1' })).toHaveFocus())

    // The address is the figure's now. Narrowed to the terms again, the
    // same reference leads to the same address: the figure is shown again.
    await user.click(screen.getByRole('button', { name: 'Terms (1)' }))
    expect(screen.queryByRole('article', { name: 'figure Figure 1' })).toBeNull()
    expect(window.location.hash).toBe('#/items/layout')
    await user.click(within(screen.getByRole('article', { name: 'term reaction wheel' })).getByRole('link', { name: 'Figure 1' }))

    expect(window.location.hash).toBe('#/items/layout')
    await waitFor(() => expect(screen.getByRole('article', { name: 'figure Figure 1' })).toHaveFocus())
  })

  test('a reference to the item the address already names goes to it again', async () => {
    const user = userEvent.setup()
    renderAt('/items/layout')
    const figure = screen.getByRole('article', { name: 'figure Figure 1' })
    await user.click(screen.getByRole('button', { name: 'All (3)' }))
    expect(figure).not.toHaveFocus()

    await user.click(within(screen.getByRole('article', { name: 'term reaction wheel' })).getByRole('link', { name: 'Figure 1' }))

    await waitFor(() => expect(figure).toHaveFocus())
  })

  test('a click with a modifier on a reference to the item the address names leaves the page as it is', async () => {
    const user = userEvent.setup()
    renderAt('/items/layout')
    await user.click(screen.getByRole('button', { name: 'Terms (1)' }))
    const term = screen.getByRole('article', { name: 'term reaction wheel' })
    // The browser opens the link elsewhere; here it is kept from leaving the test.
    const kept = (event: MouseEvent) => event.preventDefault()
    document.addEventListener('click', kept)

    for (const modifier of ['Control', 'Meta', 'Shift', 'Alt']) {
      await user.keyboard(`{${modifier}>}`)
      await user.click(within(term).getByRole('link', { name: 'Figure 1' }))
      await user.keyboard(`{/${modifier}}`)
    }
    document.removeEventListener('click', kept)

    // The list stays narrowed, and the keyboard stays where it was.
    expect(shownItems()).toEqual(['term reaction wheel'])
    expect(screen.getByRole('button', { name: 'Terms (1)' })).toHaveAttribute('aria-pressed', 'true')

    // A plain click on the same reference still goes to the item.
    await user.click(within(term).getByRole('link', { name: 'Figure 1' }))
    await waitFor(() => expect(screen.getByRole('article', { name: 'figure Figure 1' })).toHaveFocus())
  })

  test('narrowing the list by hand leaves the keyboard on the control, also when the item of the address stays listed', async () => {
    const user = userEvent.setup()
    renderAt('/items/layout')
    const figure = screen.getByRole('article', { name: 'figure Figure 1' })
    expect(figure).toHaveFocus()

    // The list goes from three items to one, and the figure is still in it.
    await user.click(screen.getByRole('button', { name: 'Figures (1)' }))

    expect(shownItems()).toEqual(['figure Figure 1'])
    expect(screen.getByRole('button', { name: 'Figures (1)' })).toHaveFocus()
    // The next stop of the keyboard is the next control, not inside the item.
    await user.tab()
    expect(screen.getByRole('button', { name: 'Tables (1)' })).toHaveFocus()
    await user.click(screen.getByRole('button', { name: 'All (3)' }))
    expect(screen.getByRole('button', { name: 'All (3)' })).toHaveFocus()
  })

  test('says that the argument has no item of an address that names none', () => {
    renderAt('/items/gone')

    expect(screen.getByRole('alert')).toHaveTextContent('The argument has no item named gone.')
    expect(shownItems()).toHaveLength(3)
  })

  test('says that an argument defines none', () => {
    const empty = page()
    empty.items = []
    renderAt('/items', empty)

    expect(screen.getByText('The argument defines no term, figure or table.')).toBeInTheDocument()
    expect(screen.queryByRole('list', { name: 'Items' })).toBeNull()
  })
})
