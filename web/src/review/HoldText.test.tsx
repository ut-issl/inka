import { render, screen, within } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import { StoredText } from './HoldText'

describe('StoredText', () => {
  test('shows everything the hash of a stored view covers, each comment above what it is on', () => {
    render(
      <StoredText
        view={{
          kind: 'bind',
          description: 'the claim as it was',
          deadline: { until: 'M1', promote: 'bind' },
          comments: {
            block: 'on the block',
            supporters: 'on the list',
            defeaters: 'on the doubts',
            until: 'on the deadline',
            promote: 'on the promotion',
            test: 'on the test',
          },
          supporters: [{ description: 'a ground', comment: 'why this one' }],
          defeaters: [{ description: 'a doubt', comment: null }],
          interface_hash: 'sha256:abc',
          tags: [],
          items: [],
          references: [],
        }}
      />,
    )

    for (const text of [
      '// on the block',
      'the claim as it was',
      '// on the list',
      '// why this one',
      'a ground',
      '// on the doubts',
      'a doubt',
      '// on the deadline',
      'until: M1',
      '// on the promotion',
      'promote: bind',
      'comment on test:',
      '// on the test',
      'interface hash: sha256:abc',
    ]) {
      expect(screen.getByText(text)).toBeInTheDocument()
    }
    expect(within(screen.getByRole('list', { name: 'supporters' })).getByText('a ground')).toBeInTheDocument()
    expect(within(screen.getByRole('list', { name: 'defeaters' })).getByText('a doubt')).toBeInTheDocument()
  })

  test('draws every character that is not drawn as written as its code point, in every text of a stored view', () => {
    const { container } = render(
      <StoredText
        view={{
          kind: 'bind',
          description: 'the claim ‮as it was',
          deadline: { until: 'M‬1', promote: null },
          comments: { block: 'on the ⁦block', test: 'on the ‭test' },
          supporters: [{ description: 'a ⁧ground', comment: 'why ⁩this one' }],
          defeaters: [],
          interface_hash: 'sha256:abc',
          tags: [],
          items: [],
          references: [],
        }}
      />,
    )

    expect(container).toHaveTextContent('// on the <U+2066>block')
    expect(container).toHaveTextContent('the claim <U+202E>as it was')
    expect(container).toHaveTextContent('// why <U+2069>this one')
    expect(container).toHaveTextContent('a <U+2067>ground')
    expect(container).toHaveTextContent('until: M<U+202C>1')
    expect(container).toHaveTextContent('// on the <U+202D>test')
    expect(container.textContent).not.toMatch(/[‪-‮⁦-⁩]/)
    expect(screen.getAllByRole('img')).toHaveLength(6)
  })

  test('shows the items the stored view holds: kind, display name, comment, body, and the digest of the image of a figure', () => {
    render(
      <StoredText
        view={{
          kind: 'fiat',
          description: 'each reaction wheel is mounted as in Figure 1',
          deadline: null,
          comments: {},
          supporters: [],
          defeaters: [],
          interface_hash: null,
          tags: [],
          items: [
            {
              kind: 'term',
              name: 'reaction wheel',
              body: 'A **flywheel**.',
              comment: 'As the supplier named it.',
              image_hash: null,
              references: [],
            },
            {
              kind: 'figure',
              name: 'Figure 1',
              body: 'The layout as it was.',
              comment: null,
              image_hash: 'sha256:abc',
              references: [],
            },
          ],
          references: [0, 1],
        }}
      />,
    )

    const items = within(screen.getByRole('list', { name: 'items' })).getAllByRole('listitem')
    expect(items).toHaveLength(2)
    expect(items[0]).toHaveTextContent('// As the supplier named it.')
    expect(items[0]).toHaveTextContent('term: reaction wheel')
    expect(within(items[0]!).getByText('flywheel').tagName).toBe('STRONG')
    expect(items[1]).toHaveTextContent('figure: Figure 1')
    expect(items[1]).toHaveTextContent('The layout as it was.')
    expect(items[1]).toHaveTextContent('image: sha256:abc')
    // The stored view names no file: no image is asked for.
    expect(document.querySelector('img')).toBeNull()
  })

  test('shows no list of items for a stored view without any', () => {
    render(
      <StoredText
        view={{
          kind: 'fiat',
          description: 'a claim',
          deadline: null,
          comments: {},
          supporters: [],
          defeaters: [],
          interface_hash: null,
          tags: [],
          items: [],
          references: [],
        }}
      />,
    )

    expect(screen.queryByRole('list', { name: 'items' })).toBeNull()
  })
})
