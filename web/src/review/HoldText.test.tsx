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
})
