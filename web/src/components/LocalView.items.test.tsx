import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, test, vi } from 'vitest'

import { edge, node, snapshot } from '../test/factory'
import { image, item, reference, referring, text } from '../test/items'
import { LocalView } from './LocalView'

/**
 * `wheels` refers to the term `rw` and to the table `budget`; the body of
 * `rw` refers to the figure `layout`, which `wheels` reaches through it.
 */
const page = snapshot([
  node('root', { mode: 'objective', root: true, description: 'the satellite points' }),
  node('wheels', { mode: 'fiat' }),
  edge('root', 'wheels'),
])
const rw = item('rw', 'term', 'reaction wheel', [text('A **flywheel**, mounted as in '), reference('layout', 'Figure 1'), text('.')], {
  comment: 'As the supplier names it.',
  references: [1],
})
const layout = item('layout', 'figure', 'Figure 1', [text('The pyramid layout.')], {
  figure: image('figures/layout.svg'),
})
const budget = item('budget', 'table', 'momentum budget', [text('Wheel 1 keeps  30 %.\n\nWheel 2 keeps 25 %.')])
const description = [text('Each '), reference('rw', 'reaction wheel'), text(' closes the '), reference('budget', 'momentum budget')]
const wheels = referring(page.nodes.find((one) => one.id === 'wheels')!, description, [rw, layout, budget])
const root = page.nodes.find((one) => one.id === 'root')!
root.local.children!.entries[0]!.description = wheels.local.description
root.local.children!.entries[0]!.pieces = wheels.local.pieces

describe('the items of a local view', () => {
  test('shows every item the target refers to, in the order of the walk, as contract content', () => {
    render(<LocalView node={wheels} />)

    const contract = screen.getByRole('region', { name: 'Contract content' })
    const items = within(contract).getByRole('list', { name: 'items' })
    const shown = within(items).getAllByRole('article')
    // The term, the figure its body refers to, then the table.
    expect(shown.map((one) => one.getAttribute('aria-label'))).toEqual([
      'term reaction wheel',
      'figure Figure 1',
      'table momentum budget',
    ])
  })

  test('shows of each item its kind, its display name, its id, its comment and its body, rendered as a description is', () => {
    render(<LocalView node={wheels} />)

    const term = screen.getByRole('article', { name: 'term reaction wheel' })
    expect(within(term).getByRole('heading')).toHaveTextContent('term:reaction wheelrw')
    expect(within(term).getByText('// As the supplier names it.')).toBeInTheDocument()
    expect(within(term).getByText('flywheel').tagName).toBe('STRONG')
    expect(term).toHaveTextContent('A flywheel, mounted as in Figure 1.')
    const figure = screen.getByRole('article', { name: 'figure Figure 1' })
    expect(figure).toHaveTextContent('The pyramid layout.')
    expect(figure).toHaveTextContent('file: "figures/layout.svg"')
  })

  test('folds nothing of an item behind a click: only the source of a body takes one', () => {
    render(<LocalView node={wheels} />)

    const items = screen.getByRole('list', { name: 'items' })
    expect(items.querySelector('details, [hidden], [aria-expanded="false"]')).toBeNull()
    expect(within(items).getAllByRole('button').map((button) => button.textContent)).toEqual(['Source', 'Source', 'Source'])
  })

  test('the source of a body is the text as it is hashed, spacing and all', async () => {
    const user = userEvent.setup()
    render(<LocalView node={wheels} />)
    const table = screen.getByRole('article', { name: 'table momentum budget' })

    await user.click(within(table).getByRole('button', { name: 'Source' }))

    expect(table.querySelector('pre')!.textContent).toBe('Wheel 1 keeps  30 %.\n\nWheel 2 keeps 25 %.')
  })

  test('the source of a description shows the expanded text as it is hashed, without links', async () => {
    const user = userEvent.setup()
    render(<LocalView node={wheels} />)
    const subject = screen.getByRole('region', { name: 'Contract content' }).querySelector('.local__subject')!

    await user.click(within(subject as HTMLElement).getByRole('button', { name: 'Source' }))

    expect(subject.querySelector('pre')!.textContent).toBe('Each reaction wheel closes the momentum budget')
    expect(subject.querySelector('a')).toBeNull()
  })

  test('a reference in the description leads to the item on the view', async () => {
    const user = userEvent.setup()
    render(<LocalView node={wheels} />)
    const subject = screen.getByRole('region', { name: 'Contract content' }).querySelector('.local__subject') as HTMLElement
    const table = screen.getByRole('article', { name: 'table momentum budget' })
    table.scrollIntoView = vi.fn()

    await user.click(within(subject).getByRole('link', { name: 'momentum budget' }))

    expect(table.scrollIntoView).toHaveBeenCalled()
    expect(table).toHaveFocus()
  })

  test('a reference in the body of an item leads to the item it reaches, shown on the view too', async () => {
    const user = userEvent.setup()
    render(<LocalView node={wheels} />)
    const term = screen.getByRole('article', { name: 'term reaction wheel' })
    const figure = screen.getByRole('article', { name: 'figure Figure 1' })

    await user.click(within(term).getByRole('link', { name: 'Figure 1' }))

    expect(figure).toHaveFocus()
  })

  test('a reference in the description of a listed node leads to the page of the items: its items are not on this view', async () => {
    const user = userEvent.setup()
    render(<LocalView node={root} />)
    const before = window.location.hash
    const supporters = screen.getByRole('list', { name: 'supporters' })
    const link = within(supporters).getByRole('link', { name: 'reaction wheel' })

    expect(link).toHaveAttribute('href', '#/items/rw')
    expect(screen.queryByRole('list', { name: 'items' })).toBeNull()
    await user.click(link)
    expect(window.location.hash).toBe('#/items/rw')
    window.location.hash = before
  })

  test('draws a character that is not drawn as written as its stand-in, in every text of an item', () => {
    const odd = item('odd', 'figure', 'Lay\u202Eout', [text('The \u202Dlayout.')], {
      comment: 'as \u2066named',
      figure: image('figures/lay\u202Eout.svg'),
    })
    const node = referring(page.nodes.find((one) => one.id === 'wheels')!, [reference('odd', 'Lay\u202Eout')], [odd])
    render(<LocalView node={node} />)

    // The name of the card, an attribute, holds the stand-in as text.
    const card = screen.getByRole('article', { name: 'figure Lay<U+202E>out' })
    expect(within(card).getByRole('heading')).toHaveTextContent('figure:Lay<U+202E>outodd')
    expect(card).toHaveTextContent('// as <U+2066>named')
    expect(card).toHaveTextContent('The <U+202D>layout.')
    expect(card).toHaveTextContent('file: "figures/lay<U+202E>out.svg"')
    expect(card.textContent).not.toMatch(/[\u202A-\u202E\u2066-\u2069]/)
    // And so does the link to it in the description.
    const subject = screen.getByRole('region', { name: 'Contract content' }).querySelector('.local__subject') as HTMLElement
    expect(within(subject).getByRole('link')).toHaveTextContent('Lay<U+202E>out')
  })

  test('draws a table written in the body of an item as a table, and shows its rows as written in the source', async () => {
    const user = userEvent.setup()
    const written = '| wheel | margin |\n| ----- | -----: |\n| 1     | 30 %   |'
    const rows = item('rows', 'table', 'margins', [text(written)])
    const node = referring(page.nodes.find((one) => one.id === 'wheels')!, [reference('rows', 'margins')], [rows])
    render(<LocalView node={node} />)
    const card = screen.getByRole('article', { name: 'table margins' })

    expect(within(card).getAllByRole('columnheader').map((cell) => cell.textContent)).toEqual(['wheel', 'margin'])
    expect(within(card).getAllByRole('cell').map((cell) => cell.textContent)).toEqual(['1', '30 %'])
    expect(within(card).getAllByRole('cell')[1]).toHaveClass('md-align-right')

    // The source is the text as it is hashed: nothing of it is drawn.
    await user.click(within(card).getByRole('button', { name: 'Source' }))
    expect(card.querySelector('pre')!.textContent).toBe(written)
    expect(within(card).queryByRole('table')).toBeNull()
  })

  test('a node that refers to no item shows no list of items', () => {
    render(<LocalView node={root} />)

    expect(screen.queryByText('items:')).toBeNull()
  })
})
