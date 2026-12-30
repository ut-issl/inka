import { render, screen } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import type { Piece } from '../generated/Piece'
import { expectInert, PAYLOADS } from '../test/hostile'
import { shownText } from '../text/shown'
import { Markdown } from './Markdown'

const text = (written: string): Piece => ({ kind: 'text', text: written })
const reference = (item: string, name: string): Piece => ({ kind: 'reference', item, text: name })

/** Renders a description handed over in pieces: its text is the pieces joined. */
function renderPieces(pieces: Piece[]) {
  return render(<Markdown text={pieces.map((piece) => piece.text).join('')} pieces={pieces} />)
}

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

  describe('a description handed over in pieces', () => {
    test('shows a reference as the display name, linked to the item', () => {
      const { container } = renderPieces([text('Each '), reference('aocs::rw', 'reaction wheel'), text(' keeps its margin')])

      const link = screen.getByRole('link', { name: 'reaction wheel' })
      expect(link).toHaveAttribute('href', '#/items/aocs%3A%3Arw')
      expect(container.textContent).toBe('Each reaction wheel keeps its margin')
    })

    test('links every place a reference stands, and no text that only reads as a display name', () => {
      renderPieces([reference('rw', 'wheel'), text(' and a wheel and a '), reference('rw', 'wheel')])

      expect(screen.getAllByRole('link', { name: 'wheel' })).toHaveLength(2)
    })

    test('keeps the Markdown written around a reference', () => {
      renderPieces([text('- **'), reference('rw', 'wheel'), text('** in `'), reference('layout', 'Figure 1'), text('`')])

      expect(screen.getByRole('listitem')).toBeInTheDocument()
      expect(screen.getByRole('link', { name: 'wheel' }).closest('strong')).not.toBeNull()
      expect(screen.getByRole('link', { name: 'Figure 1' }).closest('code')).not.toBeNull()
    })

    test('inside the text of a Markdown link, a reference is the display name only', () => {
      const { container } = renderPieces([text('see [the '), reference('layout', 'Figure 1'), text(' drawing](https://example.com/layout)')])

      // One link, the one written around the reference.
      const links = screen.getAllByRole('link')
      expect(links).toHaveLength(1)
      expect(links[0]).toHaveAttribute('href', 'https://example.com/layout')
      expect(links[0]).toHaveTextContent('the Figure 1 drawing')
      expect(container.querySelector('.item-reference')).toBeNull()
    })

    test('in a destination, a title and an alternative text, a reference is the display name as text', () => {
      const { container } = renderPieces([
        text('[x](https://example.com/'),
        reference('rw', 'wheel'),
        text(' "about '),
        reference('rw', 'wheel'),
        text('") ![the '),
        reference('layout', 'Figure 1'),
        text('](https://example.com/p.png)'),
      ])

      expect(screen.getByRole('link')).toHaveAttribute('href', 'https://example.com/wheel')
      expect(screen.getByText('https://example.com/wheel')).toBeInTheDocument()
      expect(screen.getByText('“about wheel”')).toBeInTheDocument()
      expect(screen.getByText('the Figure 1')).toBeInTheDocument()
      expect(container.querySelector('.item-reference')).toBeNull()
      expect(container.textContent).not.toMatch(/[\uE000-\uF8FF]/u)
    })

    test('inside raw HTML, which is shown as text, a reference is the display name as text', () => {
      const { container } = renderPieces([text('<b title="'), reference('rw', 'wheel'), text('">bold</b>')])

      expect(container.querySelector('b')).toBeNull()
      expect(container.textContent).toBe('<b title="wheel">bold</b>')
    })

    test('shows a display name as the text it is: Markdown and HTML in it are not interpreted', () => {
      const name = '**bold** <img src=x onerror=steal()> [out](https://outside.invalid/)'
      const { container } = renderPieces([text('see '), reference('odd', name)])

      const link = screen.getByRole('link')
      expect(link).toHaveAttribute('href', '#/items/odd')
      expect(link.textContent).toBe(name)
      expect(container.querySelector('strong, img')).toBeNull()
      expectInert(container)
    })

    test('draws control and bidirectional characters in a display name as stand-ins, wherever the name is drawn', () => {
      const name = 'wh\u202Eeel'
      const { container } = renderPieces([
        text('see '),
        reference('rw', name),
        text(', [the '),
        reference('rw', name),
        text(' set](https://example.com/'),
        reference('rw', name),
        text(' "of '),
        reference('rw', name),
        text('")'),
      ])

      // In the link to the item, in the text of a Markdown link, in its destination and in its title.
      expect(screen.getByRole('link', { name: /^wh.*eel$/ })).toHaveTextContent('wh<U+202E>eel')
      expect(container.querySelector('.md-unlinked')).toHaveTextContent('the wh<U+202E>eel set')
      expect(container.querySelector('.md-destination')).toHaveTextContent('https://example.com/wh<U+202E>eel')
      expect(container.querySelector('.md-title')).toHaveTextContent('“of wh<U+202E>eel”')
      expect(screen.getAllByRole('img', { name: 'control character U+202E' })).toHaveLength(4)
      // No character is dropped, and no mark of either kind is left on screen.
      expect(container.textContent).not.toMatch(/[\u202E\uE000-\uF8FF\u{F0000}-\u{FFFFD}]/u)
      // A destination that holds a stand-in is not followed.
      expect(container.querySelectorAll('a')).toHaveLength(1)
    })

    test('draws the stand-ins of the text beside a reference, and of a display name where references are names only', () => {
      const pieces = [text('a\u202Db '), reference('rw', 'wh\u202Eeel'), text(' c\u0007d &#x202C;')]
      const { container, unmount } = renderPieces(pieces)

      expect(container.textContent).toBe('a<U+202D>b wh<U+202E>eel c<U+0007>d <U+202C>')
      expect(screen.getByRole('link')).toHaveTextContent('wh<U+202E>eel')
      unmount()

      const names = render(<Markdown text={pieces.map((piece) => piece.text).join('')} pieces={pieces} references="names" />)
      expect(names.container.textContent).toBe('a<U+202D>b wh<U+202E>eel c<U+0007>d <U+202C>')
      expect(names.container.querySelector('a')).toBeNull()
    })

    test('text cannot write a reference: private use characters in it are shown as they are', () => {
      // The characters a stand-in is made of, written and named by character references.
      const forged = '\uE100\uE000\uE000\uE000\uE000 &#xE101;&#xE000;&#xE000;&#xE000;&#xE000; &#57602;\uE000\uE000\uE000\uE000'
      const { container } = renderPieces([reference('rw', 'wheel'), text(` ${forged}`)])

      expect(screen.getAllByRole('link')).toHaveLength(1)
      expect(container.textContent).toBe(
        'wheel \uE100\uE000\uE000\uE000\uE000 \uE101\uE000\uE000\uE000\uE000 \uE102\uE000\uE000\uE000\uE000',
      )
    })

    test.each(PAYLOADS)('never lets %s act beside a reference', (_name, payload) => {
      const { container } = renderPieces([text('before '), reference('rw', 'wheel'), text(`\n\n${payload}\n\nafter`)])

      // The link to the item is the page's own, and leads nowhere outside it.
      expect(screen.getByRole('link', { name: 'wheel' })).toHaveAttribute('href', '#/items/rw')
      expectInert(container)
      expect(container).toHaveTextContent('after')
    })

    test('a reference in the label of a link and in its definition match, as they do in the text', () => {
      // `[x][{@rw}]` with `[{@rw}]: https://example.org`: one label, written twice.
      const pieces = [text('see [x]['), reference('rw', 'wheel'), text(']\n\n['), reference('rw', 'wheel'), text(']: https://example.org')]
      const { unmount } = render(<Markdown text={pieces.map((piece) => piece.text).join('')} />)
      const expanded = screen.getByRole('link', { name: 'x' }).getAttribute('href')
      unmount()

      const { container } = renderPieces(pieces)

      // The same link as the expanded text gives, and no other.
      expect(expanded).toBe('https://example.org')
      expect(screen.getByRole('link', { name: 'x' })).toHaveAttribute('href', 'https://example.org')
      expect(screen.getAllByRole('link')).toHaveLength(1)
      expect(container.textContent).not.toMatch(/[\uE000-\uF8FF]/u)
    })

    test('where references are names only, each is its display name as text, without a link', () => {
      const pieces = [text('Each *spare* '), reference('rw', '**wheel**'), text(' of [the set](https://example.com/set)')]
      const { container } = render(
        <Markdown text={pieces.map((piece) => piece.text).join('')} pieces={pieces} references="names" />,
      )

      // The display name is not read as Markdown, as where it is a link; the text around it is.
      expect(container.textContent).toContain('Each spare **wheel** of the set')
      expect(container.querySelector('strong')).toBeNull()
      expect(container.querySelector('em')).toHaveTextContent('spare')
      expect(container.querySelector('.item-reference')).toBeNull()
      // A Markdown link is still one.
      expect(screen.getByRole('link', { name: 'the set' })).toHaveAttribute('href', 'https://example.com/set')
    })

    test('where no link is followed, a Markdown link is its text, its title and its destination, as text', () => {
      const pieces = [text('see [the '), reference('rw', 'wheel'), text(' set](https://example.com/set "all four") and <https://example.com/auto>')]
      const { container } = render(
        <Markdown text={pieces.map((piece) => piece.text).join('')} pieces={pieces} references="names" anchors={false} />,
      )

      expect(container.querySelector('a')).toBeNull()
      expect(screen.getByText('the wheel set')).toHaveClass('md-unlinked')
      expect(screen.getByText('“all four”')).toBeInTheDocument()
      expect(screen.getByText('https://example.com/set')).toBeInTheDocument()
      expect(screen.getAllByText('https://example.com/auto')).toHaveLength(2)
    })

    test.each(PAYLOADS)('never lets %s act where no link is followed', (_name, payload) => {
      const { container } = render(<Markdown text={`before\n\n${payload}\n\nafter`} anchors={false} />)

      expectInert(container)
      expect(container.querySelector('a')).toBeNull()
      expect(container).toHaveTextContent('after')
    })

    test('pieces that are not the text are not drawn: the text is, without links', () => {
      const { container } = render(
        <Markdown text="the text as it is hashed" pieces={[text('another '), reference('rw', 'text')]} />,
      )

      expect(container.textContent).toBe('the text as it is hashed')
      expect(screen.queryByRole('link')).toBeNull()
    })

    test('a description without a reference is rendered as it always was', () => {
      const { container } = renderPieces([text('The margin is **at least** `0.05 deg`')])

      expect(screen.getByText('at least').tagName).toBe('STRONG')
      expect(container.querySelector('a')).toBeNull()
    })
  })

  describe('a table in the syntax of GitHub Flavored Markdown', () => {
    const BUDGET = '| wheel | margin | note |\n| :-- | --: | :-: |\n| 1 | 30 % | **spare** |\n| 2 | 25 % | `ok` |'

    test('is drawn as a table, with a head, a body and a cell for each column', () => {
      const { container } = render(<Markdown text={`The budget:\n\n${BUDGET}\n\nAs measured.`} />)

      const table = screen.getByRole('table')
      expect(table.querySelectorAll('thead tr')).toHaveLength(1)
      expect(table.querySelectorAll('tbody tr')).toHaveLength(2)
      expect(screen.getAllByRole('columnheader').map((cell) => cell.textContent)).toEqual(['wheel', 'margin', 'note'])
      expect(screen.getAllByRole('cell').map((cell) => cell.textContent)).toEqual(['1', '30 %', 'spare', '2', '25 %', 'ok'])
      // Markdown inside a cell is read as anywhere.
      expect(screen.getByText('spare').tagName).toBe('STRONG')
      expect(screen.getByText('ok').tagName).toBe('CODE')
      // The text around it is as it was, and no `|` of the table is left as text.
      expect(container).toHaveTextContent('The budget:')
      expect(container).toHaveTextContent('As measured.')
      expect(container.textContent).not.toContain('|')
    })

    test('lays each column out as it is aligned, by a class and never by a style of its own', () => {
      const { container } = render(<Markdown text={`${BUDGET}\n\n| plain |\n| --- |\n| cell |`} />)

      const [budget, plain] = screen.getAllByRole('table')
      const classes = (row: Element) => [...row.children].map((cell) => cell.className)
      expect(classes(budget!.querySelector('thead tr')!)).toEqual(['md-align-left', 'md-align-right', 'md-align-center'])
      for (const row of budget!.querySelectorAll('tbody tr')) {
        expect(classes(row)).toEqual(['md-align-left', 'md-align-right', 'md-align-center'])
      }
      // A column that says nothing of its alignment has no class.
      expect(classes(plain!.querySelector('thead tr')!)).toEqual([''])
      // The policy of the page allows no style attribute, and none is written.
      expect(container.querySelector('[style], [align]')).toBeNull()
    })

    test('stands in a box of its own, which is what scrolls when the table is wide', () => {
      const wide = `| ${Array.from({ length: 40 }, (_, index) => `column ${index}`).join(' | ')} |\n|${' --- |'.repeat(40)}\n`
      const { container } = render(<Markdown text={wide} />)

      const box = container.querySelector('.md-table')
      expect(box).not.toBeNull()
      expect(box!.firstElementChild).toBe(screen.getByRole('table'))
      expect(box!.parentElement).toHaveClass('md')
      expect(screen.getAllByRole('columnheader')).toHaveLength(40)
    })

    test('lines with a `|` that are no table stay the paragraph they are', () => {
      const { container } = render(<Markdown text={'a | b\nc | d'} />)

      expect(container.querySelector('table')).toBeNull()
      expect(container.textContent).toBe('a | b\nc | d')
    })

    test('a reference in a cell is the link to its item, and its display name stays in its cell', () => {
      // The display name holds what would end a cell, start a row and escape, were it read as part of the table.
      const name = 'wheel | spare \\| x'
      const pieces = [
        text('| item | margin |\n| --- | --- |\n| '),
        reference('rw', name),
        text(' | 30 % |\n| the '),
        reference('layout', 'Figure 1'),
        text(' | 25 % |'),
      ]
      const { container } = renderPieces(pieces)

      // Two columns in every row: the name forged none.
      for (const row of container.querySelectorAll('tr')) expect(row.children).toHaveLength(2)
      const cells = screen.getAllByRole('cell')
      expect(cells.map((cell) => cell.textContent)).toEqual([name, '30 %', 'the Figure 1', '25 %'])
      const link = screen.getByRole('link', { name })
      expect(link).toHaveAttribute('href', '#/items/rw')
      expect(cells[0]).toContainElement(link)
      expect(cells[2]).toContainElement(screen.getByRole('link', { name: 'Figure 1' }))
      expect(container.textContent).not.toMatch(/[\uE000-\uF8FF]/u)
    })

    test('where references are names only, or no link is followed, a cell is drawn as any other text is', () => {
      const pieces = [text('| item |\n| --- |\n| '), reference('rw', '**wheel**'), text(' of [the set](https://example.com/set) |')]
      const written = pieces.map((piece) => piece.text).join('')
      const names = render(<Markdown text={written} pieces={pieces} references="names" />)

      expect(screen.getByRole('cell')).toHaveTextContent('**wheel** of the set')
      expect(names.container.querySelector('.item-reference, strong')).toBeNull()
      expect(screen.getByRole('link', { name: 'the set' })).toHaveAttribute('href', 'https://example.com/set')
      names.unmount()

      const inert = render(<Markdown text={written} pieces={pieces} references="names" anchors={false} />)
      expect(screen.getByRole('cell')).toHaveTextContent('**wheel** of the set')
      expect(screen.getByRole('cell')).toHaveTextContent('https://example.com/set')
      expect(inert.container.querySelector('a')).toBeNull()
    })

    test('a character that is not drawn as written is its stand-in in a cell, in the text and in a display name', () => {
      const pieces = [text('| a\u202Eb | c |\n| --- | --- |\n| '), reference('rw', 'wh\u202Deel'), text(' | d\u0007 &#x202C; |')]
      const { container } = renderPieces(pieces)

      expect(screen.getAllByRole('columnheader').map((cell) => cell.textContent)).toEqual(['a<U+202E>b', 'c'])
      expect(screen.getAllByRole('cell').map((cell) => cell.textContent)).toEqual(['wh<U+202D>eel', 'd<U+0007> <U+202C>'])
      expect(screen.getByRole('link')).toHaveTextContent('wh<U+202D>eel')
      expect(container.querySelectorAll('.stand-in')).toHaveLength(4)
      expect(container.textContent).not.toMatch(/[\u202A-\u202E\uE000-\uF8FF\u{F0000}-\u{FFFFD}]/u)
    })

    test.each(PAYLOADS)('never lets %s act in a cell: it runs nothing and loads nothing', (_name, payload) => {
      // Each line of the payload in a cell of its own row, and the whole of it in one cell.
      const rows = payload
        .split('\n')
        .map((line) => `| ${line} | beside |`)
        .join('\n')
      const { container } = render(
        <Markdown text={`| payload | other |\n| --- | --- |\n${rows}\n| ${payload.replaceAll('\n', ' ')} | whole |\n\nafter`} />,
      )

      expectInert(container)
      expect(screen.getByRole('table')).toBeInTheDocument()
      expect(container).toHaveTextContent('beside')
      expect(container).toHaveTextContent('whole')
      expect(container).toHaveTextContent('after')
    })

    test('draws every cell a row writes, also those beyond the columns of the head', () => {
      const { container } = render(<Markdown text={'| a | b |\n| --- | --: |\n| 1 | 2 | beyond | further |\n| 3 | 4 |'} />)

      // Nothing written is left out, and every row has the cells of the widest.
      expect(container).toHaveTextContent('beyond')
      expect(container).toHaveTextContent('further')
      const rows = [...container.querySelectorAll('tr')].map((row) => [...row.children].map((cell) => cell.textContent))
      expect(rows).toEqual([
        ['a', 'b', '', ''],
        ['1', '2', 'beyond', 'further'],
        ['3', '4', '', ''],
      ])
      // The head is filled with header cells, and a column the delimiter row does not name has no alignment.
      expect(screen.getAllByRole('columnheader')).toHaveLength(4)
      const second = container.querySelectorAll('tbody tr')[0]!
      expect([...second.children].map((cell) => cell.className)).toEqual(['', 'md-align-right', '', ''])
    })

    test('fills a row that writes fewer cells than the head with empty ones', () => {
      const { container } = render(<Markdown text={'| a | b | c |\n| --- | --- | --- |\n| 1 |\n| 2 | 3 |'} />)

      const rows = [...container.querySelectorAll('tbody tr')].map((row) => [...row.children].map((cell) => cell.textContent))
      expect(rows).toEqual([
        ['1', '', ''],
        ['2', '3', ''],
      ])
    })

    test('a reference and a character that is not drawn as written are drawn in a cell beyond the head as in any cell', () => {
      const pieces = [text('| a |\n| --- |\n| 1 | '), reference('rw', 'wh\u202Eeel | x'), text(' | c\u0007d |')]
      const { container } = renderPieces(pieces)

      const cells = screen.getAllByRole('cell')
      expect(cells.map((cell) => cell.textContent)).toEqual(['1', 'wh<U+202E>eel | x', 'c<U+0007>d'])
      expect(cells[1]).toContainElement(screen.getByRole('link'))
      expect(screen.getByRole('link')).toHaveAttribute('href', '#/items/rw')
      expect(container.querySelectorAll('.stand-in')).toHaveLength(2)
    })

    test.each(PAYLOADS)('never lets %s act in a cell beyond the head, where it is shown', (_name, payload) => {
      const line = payload.replaceAll('\n', ' ')
      const { container } = render(<Markdown text={`| a |\n| --- |\n| 1 | ${line} | shown beyond |\n\nafter`} />)

      expectInert(container)
      expect(container.querySelectorAll('tbody tr')).toHaveLength(1)
      expect(container.querySelector('tbody tr')!.children.length).toBeGreaterThanOrEqual(3)
      expect(container).toHaveTextContent('shown beyond')
      expect(container).toHaveTextContent('after')
    })

    test('the box of a table takes the keyboard and has a name, so that a wide table is scrolled without a pointer', () => {
      render(<Markdown text={'| a |\n| --- |\n| 1 |'} />)

      const box = screen.getByRole('region', { name: 'Table' })
      expect(box).toHaveClass('md-table')
      expect(box).toHaveAttribute('tabindex', '0')
      expect(box).toContainElement(screen.getByRole('table'))
    })

    test('shows raw HTML in a cell whole, as the text it is', () => {
      const payload = '<img src="https://outside.invalid/x.png" onerror="steal()">'
      render(<Markdown text={`| a |\n| --- |\n| ${payload} |`} />)

      expect(screen.getByRole('cell').textContent).toBe(payload)
      expect(screen.getByRole('cell').querySelector('img')).toBeNull()
    })
  })

  describe('the rest of GitHub Flavored Markdown', () => {
    test('a bare URL is not made a link: the text does not show it as one', () => {
      const { container } = render(<Markdown text={'see https://example.com/page and www.example.com'} />)

      expect(container.querySelector('a')).toBeNull()
      expect(container.textContent).toBe('see https://example.com/page and www.example.com')
    })

    test('strikethrough is not taken: the tildes are text', () => {
      const { container } = render(<Markdown text={'~~gone~~ and ~one~'} />)

      expect(container.querySelector('del, s')).toBeNull()
      expect(container.textContent).toBe('~~gone~~ and ~one~')
    })

    test('a task list is a list whose items start with the brackets as text', () => {
      const { container } = render(<Markdown text={'- [ ] to do\n- [x] done'} />)

      expect(container.querySelector('input')).toBeNull()
      expect(screen.getAllByRole('listitem').map((item) => item.textContent)).toEqual(['[ ] to do', '[x] done'])
    })

    test('a footnote is not taken: its mark and its definition are text', () => {
      const { container } = render(<Markdown text={'a claim[^1]\n\n[^1]: the note'} />)

      expect(container.querySelector('sup, section, a')).toBeNull()
      expect(container).toHaveTextContent('a claim[^1]')
      expect(container).toHaveTextContent('[^1]: the note')
    })

    test('none of them is taken inside a cell either', () => {
      const { container } = render(<Markdown text={'| a |\n| --- |\n| ~~gone~~ https://example.com [^1] |'} />)

      expect(screen.getByRole('cell').textContent).toBe('~~gone~~ https://example.com [^1]')
      expect(container.querySelector('a, del, sup')).toBeNull()
    })
  })
})
