import { render, screen } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import type { ViewDifference } from '../generated/ViewDifference'
import { Difference } from './Difference'

const NOTHING: ViewDifference = {
  description: null,
  deadline: null,
  comments: [],
  supporters: { removed: [], added: [] },
  defeaters: { removed: [], added: [] },
  interface_hash: null,
  items: null,
}

describe('Difference', () => {
  test('shows a description that changed only in a character that is not drawn as written, with its code point', () => {
    // Arrange: the accepted text, and the same text with an override.
    const changed: ViewDifference = {
      ...NOTHING,
      description: {
        before: 'taken as given',
        now: 'taken as‮ given',
        lines: {
          kind: 'lines',
          lines: [
            { change: 'removed', text: 'taken as given' },
            { change: 'added', text: 'taken as‮ given' },
          ],
        },
      },
    }

    // Act
    const { container } = render(<Difference changed={changed} />)

    // Assert: the two lines read differently, and the override is not on the page.
    const lines = [...container.querySelectorAll('.difference__line')].map((line) => line.textContent)
    expect(lines).toEqual(['- taken as given\n', '+ taken as<U+202E> given\n'])
    expect(screen.getByRole('img', { name: 'control character U+202E' })).toHaveClass('stand-in')
    expect(container.textContent).not.toContain('‮')
  })

  test('draws the stand-ins in a comment, a phase and the entries of a list', () => {
    const changed: ViewDifference = {
      ...NOTHING,
      deadline: { before: { until: 'M1', promote: null }, now: { until: 'M‬1', promote: null } },
      comments: [
        {
          anchor: 'block',
          before: null,
          now: 'a ⁦note',
          lines: { kind: 'lines', lines: [{ change: 'added', text: 'a ⁦note' }] },
        },
      ],
      supporters: {
        removed: [{ description: 'a ⁧ground', comment: 'why ⁩this one' }],
        added: [{ kind: 'fiat', id: 'ground', description: 'a ground‭', comment: 'now ‪this' }],
      },
    }

    const { container } = render(<Difference changed={changed} />)

    expect(container).toHaveTextContent('until: was M1, is now M<U+202C>1')
    expect(container).toHaveTextContent('+ a <U+2066>note')
    expect(container.querySelector('.difference__line--removed')).toHaveTextContent(
      '- "a <U+2067>ground" (comment: why <U+2069>this one)',
    )
    expect(container.querySelector('li.difference__line--added')).toHaveTextContent(
      '+ fiat:ground "a ground<U+202D>" (comment: now <U+202A>this)',
    )
    expect(container.textContent).not.toMatch(/[‪-‮⁦-⁩]/)
    expect(screen.getAllByRole('img')).toHaveLength(6)
  })
})
