// The preview of the form a defeater is written in, held to the reading of
// the project it was answered for.

import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import type { Deadlines } from '../generated/Deadlines'
import type { Preview } from '../generated/Preview'
import { DefeaterForm } from './DefeaterForm'

const DEADLINES: Deadlines = { offered: [], passed: [], unnamable: [], ahead: [] }

/** The form on a reading of the project, with `resolve` to ask about a text. */
function form(reading: object, resolve: (text: string) => Promise<Preview>) {
  return (
    <DefeaterForm
      name="Raise defeater"
      on="fiat:leaf"
      deadlines={DEADLINES}
      onWrite={() => Promise.resolve()}
      onCancel={() => undefined}
      resolve={resolve}
      reading={reading}
    />
  )
}

const rendered = (text: string): Preview => ({ outcome: 'rendered', text })

test('a new reading of the project asks about the text again and shows the display name it has there', async () => {
  // Arrange: the item `motor` is named "old motor" in the first reading.
  const user = userEvent.setup()
  const first = vi.fn(() => Promise.resolve(rendered('Each old motor')))
  const view = render(form({ reading: 1 }, first))
  await user.type(screen.getByLabelText('Text'), 'Each {{@motor}')
  const preview = screen.getByRole('region', { name: 'Preview' })
  await waitFor(() => expect(preview).toHaveTextContent('Each old motor'))

  // Act: the project is read again, and the item has another display name.
  const second = vi.fn(() => Promise.resolve(rendered('Each new motor')))
  view.rerender(form({ reading: 2 }, second))

  // Assert: the answer of the earlier reading is gone at once — the text is
  // shown as typed until the new one answers — and then the new name; the
  // draft is as it was typed.
  expect(preview).not.toHaveTextContent('old motor')
  expect(preview).toHaveTextContent('Each {@motor}')
  await waitFor(() => expect(preview).toHaveTextContent('Each new motor'))
  expect(second).toHaveBeenCalledWith('Each {@motor}')
  expect(first).toHaveBeenCalledTimes(1)
  expect(screen.getByLabelText('Text')).toHaveValue('Each {@motor}')
})

test('an answer that arrives for an earlier reading of the project is not shown', async () => {
  // Arrange: the first reading is asked, and has not answered yet.
  const user = userEvent.setup()
  let answerFirst: (preview: Preview) => void = () => undefined
  const first = vi.fn(() => new Promise<Preview>((resolve) => (answerFirst = resolve)))
  const view = render(form({ reading: 1 }, first))
  await user.type(screen.getByLabelText('Text'), 'Each {{@motor}')
  await waitFor(() => expect(first).toHaveBeenCalledTimes(1))

  // Act: the project is read again and answers; then the earlier answer
  // arrives.
  const second = vi.fn(() => Promise.resolve(rendered('Each new motor')))
  view.rerender(form({ reading: 2 }, second))
  const preview = screen.getByRole('region', { name: 'Preview' })
  await waitFor(() => expect(preview).toHaveTextContent('Each new motor'))
  await act(async () => {
    answerFirst(rendered('Each old motor'))
    await Promise.resolve()
  })

  // Assert
  expect(preview).toHaveTextContent('Each new motor')
  expect(preview).not.toHaveTextContent('old motor')
  expect(screen.getByLabelText('Text')).toHaveValue('Each {@motor}')
})

test('the same reading given again asks nothing more', async () => {
  // Arrange
  const user = userEvent.setup()
  const reading = { reading: 1 }
  const resolve = vi.fn(() => Promise.resolve(rendered('Each old motor')))
  const view = render(form(reading, resolve))
  await user.type(screen.getByLabelText('Text'), 'Each {{@motor}')
  const preview = screen.getByRole('region', { name: 'Preview' })
  await waitFor(() => expect(preview).toHaveTextContent('Each old motor'))

  // Act: the form is drawn again on the reading it had.
  view.rerender(form(reading, resolve))
  await new Promise((settle) => setTimeout(settle, 350))

  // Assert
  expect(resolve).toHaveBeenCalledTimes(1)
  expect(preview).toHaveTextContent('Each old motor')
})
