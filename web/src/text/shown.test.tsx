import { render, screen } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import { shownText } from './shown'

describe('text from the argument, as the page draws it', () => {
  test('is the string itself when every character is drawn as written', () => {
    expect(shownText('a\tb\nc 👩‍🚀')).toBe('a\tb\nc 👩‍🚀')
  })

  test('draws a bidirectional override as its code point, in an element of its own', () => {
    const { container } = render(<p>{shownText('abc‮def')}</p>)

    const standIn = screen.getByRole('img', { name: 'control character U+202E' })
    expect(standIn).toHaveTextContent('<U+202E>')
    expect(standIn).toHaveClass('stand-in')
    expect(container.textContent).toBe('abc<U+202E>def')
  })

  test('draws an escape character as its code point, so the sequence it starts is read and not run', () => {
    const { container } = render(<p>{shownText('safe\u001b[31mred\u0007')}</p>)

    expect(container.textContent).toBe('safe<U+001B>[31mred<U+0007>')
    expect(screen.getAllByRole('img').map((standIn) => standIn.getAttribute('aria-label'))).toEqual([
      'control character U+001B',
      'control character U+0007',
    ])
  })

  test('lets no such character reach the page', () => {
    const { container } = render(<p>{shownText('\u0000a\u001b\u007f\u0085‪‮⁦⁩\r')}</p>)

    expect(container.textContent).not.toMatch(/[\0-\x08\x0B-\x1F\x7F-\x9F‪-‮⁦-⁩]/)
    expect(screen.getAllByRole('img')).toHaveLength(9)
  })

  test('does not take the code point typed in the argument for a stand-in', () => {
    const { container } = render(<p>{shownText('typed <U+202E> here')}</p>)

    expect(container.textContent).toBe('typed <U+202E> here')
    expect(screen.queryByRole('img')).toBeNull()
  })

  test('shows two texts that differ only in such a character differently', () => {
    const withOverride = render(<p>{shownText('accept‮')}</p>).container.innerHTML
    const without = render(<p>{shownText('accept')}</p>).container.innerHTML
    const withAnother = render(<p>{shownText('accept‭')}</p>).container.innerHTML

    expect(withOverride).not.toBe(without)
    expect(withOverride).not.toBe(withAnother)
  })
})
