import { render, screen } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import { expectInert, PAYLOADS } from '../test/hostile'
import { shownText } from '../text/shown'
import { Markdown } from './Markdown'

describe('Markdown', () => {
  test('renders CommonMark: emphasis, code and lists', () => {
    render(<Markdown text={'The margin is **at least** `0.05 deg`:\n\n- one\n- two'} />)

    expect(screen.getByText('at least').tagName).toBe('STRONG')
    expect(screen.getByText('0.05 deg').tagName).toBe('CODE')
    expect(screen.getAllByRole('listitem')).toHaveLength(2)
  })

  test('shows raw HTML as the text it is, never interpreting it', () => {
    const { container } = render(<Markdown text={'before <script>alert(1)</script> <b>bold</b> after'} />)

    expect(container.querySelector('script')).toBeNull()
    expect(container.querySelector('b')).toBeNull()
    expect(container).toHaveTextContent('<script>alert(1)</script>')
    expect(container).toHaveTextContent('<b>bold</b>')
  })

  test('shows a block of raw HTML as text too', () => {
    const { container } = render(<Markdown text={'<div onclick="steal()">\nhidden?\n</div>'} />)

    expect(container.querySelector('[onclick]')).toBeNull()
    expect(container).toHaveTextContent('<div onclick="steal()">')
  })

  test('loads no image: shows its alternative text and its destination', () => {
    const { container } = render(<Markdown text={'![the plot](https://example.com/plot.png)'} />)

    expect(container.querySelector('img')).toBeNull()
    expect(screen.getByText('the plot')).toBeInTheDocument()
    expect(screen.getByText('https://example.com/plot.png')).toBeInTheDocument()
  })

  test('shows where a link leads beside its text', () => {
    render(<Markdown text={'see [the standard](https://example.com/std) for why'} />)

    const link = screen.getByRole('link', { name: 'the standard' })
    expect(link).toHaveAttribute('href', 'https://example.com/std')
    expect(link).toHaveAttribute('rel', expect.stringContaining('noopener'))
    expect(screen.getByText('https://example.com/std')).toBeInTheDocument()
  })

  test('never makes a link out of a script destination, and still shows where it pointed', () => {
    const { container } = render(<Markdown text={'[click](javascript:alert(1))'} />)

    expect(container.querySelector('a')).toBeNull()
    expect(screen.getByText('click')).toBeInTheDocument()
    expect(screen.getByText('javascript:alert(1)')).toBeInTheDocument()
  })

  test('shows a destination that is not followed, such as a local file, as text', () => {
    const { container } = render(<Markdown text={'[report](file:///tmp/report.pdf)'} />)

    expect(container.querySelector('a')).toBeNull()
    expect(screen.getByText('file:///tmp/report.pdf')).toBeInTheDocument()
  })

  test('shows the destination of an image that is not followed, too', () => {
    render(<Markdown text={'![scan](file:///tmp/scan.png)'} />)

    expect(screen.getByText('file:///tmp/scan.png')).toBeInTheDocument()
  })

  test('shows the title of a link and of an image as visible text', () => {
    const { container } = render(
      <Markdown
        text={'[report](https://example.com/report "draft, not accepted") ![plot](https://example.com/p.png "run 3")'}
      />,
    )

    expect(screen.getByText('“draft, not accepted”')).toBeInTheDocument()
    expect(screen.getByText('“run 3”')).toBeInTheDocument()
    expect(container.querySelector('[title]')).toBeNull()
  })

  test('draws controls written as character references, which parsing turns into the characters, as stand-ins', () => {
    const { container } = render(<Markdown text={'abc&#x202e;def&#x202c; [x&#x202e;y](https://example.com "t&#x202e;u")'} />)

    expect(container.textContent).not.toMatch(/[\u202A-\u202E\u2066-\u2069]/)
    expect(container.textContent).toContain('abc<U+202E>def<U+202C>')
    expect(screen.getByRole('link')).toHaveTextContent('x<U+202E>y')
    expect(container.querySelector('.md-title')).toHaveTextContent('“t<U+202E>u”')
    expect(screen.getAllByRole('img', { name: 'control character U+202E' })).toHaveLength(3)
  })

  test.each(PAYLOADS)('never lets %s act: it runs nothing and loads nothing', (_name, payload) => {
    const { container } = render(<Markdown text={`before\n\n${payload}\n\nafter`} />)

    expectInert(container)
    expect(container).toHaveTextContent('before')
    expect(container).toHaveTextContent('after')
  })

  test('shows raw HTML whole, so nothing a payload says is hidden', () => {
    const payload = '<img src="https://outside.invalid/x.png" onerror="steal()">'
    const { container } = render(<Markdown text={payload} />)

    expect(container.textContent).toBe(payload)
  })

  test('follows only a destination that leads somewhere, and hands it neither the page nor where it came from', () => {
    const { container } = render(
      <Markdown text={PAYLOADS.map(([, payload]) => payload).join('\n\n') + '\n\n[out](https://outside.invalid/)'} />,
    )

    const links = [...container.querySelectorAll('a')]
    expect(links.length).toBeGreaterThan(0)
    for (const link of links) {
      expect(link.getAttribute('href')).toMatch(/^https:\/\/outside\.invalid\//)
      expect(link).toHaveAttribute('target', '_blank')
      expect(link.relList.contains('noopener')).toBe(true)
      expect(link.relList.contains('noreferrer')).toBe(true)
    }
  })

  test('draws control and bidirectional characters as stand-ins, the elements the source shows', () => {
    const text = 'abc\u202edef\u001b[31m'
    const { container } = render(<Markdown text={text} />)
    const source = render(<pre>{shownText(text)}</pre>).container

    expect(container.textContent).toBe('abc<U+202E>def<U+001B>[31m')
    const html = (from: Element) => [...from.querySelectorAll('.stand-in')].map((standIn) => standIn.outerHTML)
    expect(html(container)).toEqual(html(source))
    expect(html(container)).toHaveLength(2)
  })

  test.each([
    ['a null character', '\u0000', 'U+0000'],
    ['a form feed at the end of a line', '\u000c', 'U+000C'],
    ['a carriage return', '\r', 'U+000D'],
    ['a delete', '\u007f', 'U+007F'],
    ['a next line', '\u0085', 'U+0085'],
    ['an isolate', '\u2067', 'U+2067'],
  ])('keeps %s, which parsing would fold, replace or take for a line ending', (_name, character, code) => {
    const { container } = render(<Markdown text={`one${character}\ntwo`} />)

    expect(container.textContent).toBe(`one<${code}>\ntwo`)
    expect(screen.getByRole('img', { name: `control character ${code}` })).toBeInTheDocument()
  })

  test('draws the stand-ins inside code, emphasis, a heading and raw HTML', () => {
    const { container } = render(
      <Markdown text={'# h\u202e\n\n`c\u001bd` **b\u2066** <b>\u202d</b>\n\n```\nfenced\u0007\n```'} />,
    )

    expect(container.querySelector('h1')).toHaveTextContent('h<U+202E>')
    expect(container.querySelector('p code')).toHaveTextContent('c<U+001B>d')
    expect(container.querySelector('strong')).toHaveTextContent('b<U+2066>')
    expect(container.querySelector('b')).toBeNull()
    expect(container).toHaveTextContent('<b><U+202D></b>')
    expect(container.querySelector('pre code')).toHaveTextContent('fenced<U+0007>')
    expect(container.querySelectorAll('.stand-in')).toHaveLength(5)
  })

  test('does not take a code point typed in a description for a stand-in, nor an element written to look like one', () => {
    const forged = '<span class="stand-in" role="img" aria-label="control character U+202E">forged</span>'
    const { container } = render(<Markdown text={`typed <U+202E> and ${forged}`} />)

    expect(container.querySelector('.stand-in')).toBeNull()
    expect(screen.queryByRole('img')).toBeNull()
    expect(container.textContent).toBe(`typed <U+202E> and ${forged}`)
  })

  test('shows a destination that holds such a character with its stand-in, and does not follow it', () => {
    const { container } = render(<Markdown text={'[pay](https://example.com/\u202egpj.exe "t\u001b") ![a\u202elt](https://example.com/\u0007.png)'} />)

    expect(container.querySelector('a')).toBeNull()
    expect(screen.getByText('pay')).toHaveClass('md-unlinked')
    const [link, image] = [...container.querySelectorAll('.md-destination')]
    expect(link).toHaveTextContent('https://example.com/<U+202E>gpj.exe')
    expect(image).toHaveTextContent('https://example.com/<U+0007>.png')
    expect(container.querySelector('.md-title')).toHaveTextContent('“t<U+001B>”')
    expect(container.querySelector('.md-image__alt')).toHaveTextContent('a<U+202E>lt')
    expect(container.querySelectorAll('.stand-in')).toHaveLength(4)
    expect(container.textContent).not.toMatch(/[\uE000-\uF8FF]|[\u{F0000}-\u{FFFFD}]|%EE|%F3/u)
  })

  test('shows two descriptions that differ only in such a character differently', () => {
    const one = render(<Markdown text={'accept this\u202e'} />).container.innerHTML
    const other = render(<Markdown text={'accept this'} />).container.innerHTML
    const another = render(<Markdown text={'accept this\u202d'} />).container.innerHTML

    expect(one).not.toBe(other)
    expect(one).not.toBe(another)
  })

  test('shows private-use characters a description holds as the text they are', () => {
    const text = 'a\ue000\u{f202e}b'
    const { container } = render(<Markdown text={text} />)

    expect(container.textContent).toBe(text)
    expect(container.querySelector('.stand-in')).toBeNull()
  })
})
