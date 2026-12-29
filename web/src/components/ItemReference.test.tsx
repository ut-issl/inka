import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, test, vi } from 'vitest'

import { image, item, listed, reference, text } from '../test/items'
import { ItemReference, type ItemsHere, ItemsHereContext, PageItemsContext } from './ItemReference'

const rw = item('aocs::rw', 'term', 'reaction wheel', [text('A **flywheel**, see '), reference('layout', 'Figure 1'), text('.')], {
  comment: 'As the supplier names it.',
})
const layout = item('layout', 'figure', 'Figure 1', [text('The pyramid layout.')], {
  figure: image('figures/layout.svg'),
})

/** A reference drawn where every item of the page is known. */
function renderListed(id: string, name: string) {
  const items = new Map([rw, layout].map((one) => [one.id, listed(one)]))
  return render(
    <PageItemsContext.Provider value={{ page: null, items }}>
      <ItemReference item={id}>{name}</ItemReference>
    </PageItemsContext.Provider>,
  )
}

describe('ItemReference', () => {
  test('is the display name, linked to the item on the page that lists every item', () => {
    renderListed('aocs::rw', 'reaction wheel')

    expect(screen.getByRole('link', { name: 'reaction wheel' })).toHaveAttribute('href', '#/items/aocs%3A%3Arw')
    expect(screen.queryByRole('note')).toBeNull()
  })

  test('previews the kind, the display name, the id, the comment and the body of the item on hover', async () => {
    const user = userEvent.setup()
    renderListed('aocs::rw', 'reaction wheel')

    await user.hover(screen.getByRole('link', { name: 'reaction wheel' }))

    const preview = await screen.findByRole('note', { name: 'Preview of reaction wheel' })
    expect(preview).toHaveTextContent('term:reaction wheel')
    expect(preview).toHaveTextContent('aocs::rw')
    expect(preview).toHaveTextContent('// As the supplier names it.')
    expect(preview).toHaveTextContent('A flywheel, see Figure 1.')
    expect(preview.querySelector('strong')).toHaveTextContent('flywheel')
  })

  test('previews on keyboard focus too', async () => {
    const user = userEvent.setup()
    renderListed('aocs::rw', 'reaction wheel')

    await user.tab()

    expect(screen.getByRole('link', { name: 'reaction wheel' })).toHaveFocus()
    expect(await screen.findByRole('note', { name: 'Preview of reaction wheel' })).toBeInTheDocument()
  })

  test('a preview holds no link, no control and no image: it says where the image of a figure is shown', async () => {
    const user = userEvent.setup()
    renderListed('layout', 'Figure 1')

    await user.hover(screen.getByRole('link', { name: 'Figure 1' }))
    const preview = await screen.findByRole('note', { name: 'Preview of Figure 1' })

    expect(preview.querySelector('a, button, input, img')).toBeNull()
    expect(preview).toHaveTextContent('image: figures/layout.svg, shown with the item')
  })

  test('a reference to an item the page does not list is still a link, without a preview', async () => {
    const user = userEvent.setup()
    render(<ItemReference item="gone">a term</ItemReference>)

    await user.hover(screen.getByRole('link', { name: 'a term' }))

    expect(screen.getByRole('link', { name: 'a term' })).toHaveAttribute('href', '#/items/gone')
    expect(screen.queryByRole('note')).toBeNull()
  })

  test('leads to the item where it is shown on the view being read, and leaves the address', async () => {
    const user = userEvent.setup()
    const here: ItemsHere = new Map([[rw.id, { anchor: 'the-anchor', item: rw }]])
    render(
      <ItemsHereContext.Provider value={here}>
        <ItemReference item="aocs::rw">reaction wheel</ItemReference>
        <article id="the-anchor" tabIndex={-1}>
          the item in full
        </article>
      </ItemsHereContext.Provider>,
    )
    const shown = screen.getByRole('article')
    shown.scrollIntoView = vi.fn()
    const before = window.location.hash

    await user.click(screen.getByRole('link', { name: 'reaction wheel' }))

    expect(shown.scrollIntoView).toHaveBeenCalled()
    expect(shown).toHaveFocus()
    expect(window.location.hash).toBe(before)
  })
})
