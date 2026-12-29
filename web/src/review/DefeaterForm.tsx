/**
 * The form a defeater is written in from a review: Raise defeater, Answer
 * defeater and Turn into defeater, as `inka review` asks for one — the id of
 * the new block, its text, and the phase of its `until:` — with a preview of
 * the text as the local view will render it. A text with `{$` or `{@` in it
 * may name values or refer to items: the core puts in the values and the
 * display names, as it will in the block, and says of a name the project does
 * not define what `inka check` says; any other text is previewed here as it
 * is.
 *
 * The block is a `fiat`; nothing else about it is asked. The phases offered
 * are the ones the page carries: from the current one on, whose names an
 * `until:` can be written with. Whether the id is free and the rest can be
 * written is the server's to say; a refusal is shown above the form, which
 * keeps what was typed.
 */

import { useEffect, useId, useRef, useState } from 'react'

import { Markdown } from '../components/Markdown'
import type { Deadlines } from '../generated/Deadlines'
import type { Preview } from '../generated/Preview'
import { neutralize } from '../text/neutralize'

interface Props {
  /** The operation, as its button says it. */
  readonly name: 'Raise defeater' | 'Answer defeater' | 'Turn into defeater'
  /** What the defeater is written on, `<kind>:<id>`. */
  readonly on: string
  /** The text it starts with: the comment of the hold it is written from. */
  readonly initial?: string
  /** Something said before the text: why the comment of the hold is not taken as it. */
  readonly note?: string
  readonly deadlines: Deadlines
  readonly onWrite: (written: { id: string; description: string; until: string | null }) => Promise<void>
  readonly onCancel: () => void
  /** Asks the core how a text that may name values would read as a block. */
  readonly resolve?: (text: string) => Promise<Preview>
  /**
   * The reading of the project `resolve` asks of: the snapshot on screen.
   * A preview is of one reading, so when another one is given — the project
   * was read again — what was answered for the earlier one is no longer
   * shown, an answer still on its way for it is dropped, and the text is
   * asked about again. What is typed stays.
   */
  readonly reading?: unknown
  /** Why nothing can be written on the node now; the form keeps what was typed. */
  readonly blocked?: string
}

/** How long typing rests before a text that may name values is sent to be read. */
const SETTLE_MS = 250

export function DefeaterForm({
  name,
  on,
  initial = '',
  note,
  deadlines,
  onWrite,
  onCancel,
  resolve,
  reading,
  blocked,
}: Props) {
  const [id, setId] = useState('')
  const [description, setDescription] = useState(initial)
  const [until, setUntil] = useState('')
  const [busy, setBusy] = useState(false)
  const idId = useId()
  const textId = useId()
  const untilId = useId()
  const previewId = useId()
  const named = id.trim()
  const text = description.trim()

  // A text that may name values or refer to items is read by the core once
  // typing rests; until the first answer it is previewed as it is, and then
  // as the last answer has it.
  const mayNameValues = resolve !== undefined && (text.includes('{$') || text.includes('{@'))
  // An answer is kept with the reading it is of, and shown only while that
  // reading is the one on screen: the display name of an item, or a value,
  // may be another in the next one.
  const [answered, setAnswered] = useState<{ of: unknown; preview: Preview } | null>(null)
  const read = answered !== null && answered.of === reading ? answered.preview : null
  const resolveNow = useRef(resolve)
  resolveNow.current = resolve
  useEffect(() => {
    if (!mayNameValues) return
    let live = true
    const timer = setTimeout(() => {
      void resolveNow.current?.(text).then((preview) => {
        if (live) setAnswered({ of: reading, preview })
      })
    }, SETTLE_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [mayNameValues, text, reading])

  const write = async () => {
    setBusy(true)
    try {
      await onWrite({ id: named, description: text, until: until === '' ? null : until })
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="decision defeater-form" role="group" aria-label={name}>
      <p className="decision__hint">
        {name} on {neutralize(on)}: a new <code>fiat</code> block, written directly after it and listed in its{' '}
        <code>defeaters:</code>, with your hold on it.
      </p>
      <label className="decision__label" htmlFor={idId}>
        Id of the defeater
      </label>
      <input id={idId} type="text" value={id} onChange={(event) => setId(event.target.value)} />
      {note ? <p className="decision__hint">{neutralize(note)}</p> : null}
      <label className="decision__label" htmlFor={textId}>
        Text
      </label>
      <textarea
        id={textId}
        className="decision__comment"
        rows={4}
        value={description}
        onChange={(event) => setDescription(event.target.value)}
      />
      <section className="defeater-form__preview" aria-labelledby={previewId}>
        <p id={previewId} className="decision__label">
          Preview
        </p>
        {text === '' ? (
          <p className="decision__hint">Nothing is typed yet.</p>
        ) : !mayNameValues || read === null ? (
          <Markdown text={text} />
        ) : read.outcome === 'rendered' ? (
          <Markdown text={read.text} />
        ) : read.outcome === 'undefined' ? (
          // What the core says of each name, and the text as it is typed.
          <>
            {read.messages.map((message) => (
              <p key={message} className="decision__hint">
                {neutralize(message)}
              </p>
            ))}
            <Markdown text={text} />
          </>
        ) : (
          <p className="decision__hint">{neutralize(read.message)}</p>
        )}
      </section>
      {deadlines.passed.length > 0 ? (
        <p className="decision__hint">
          {neutralize(
            `not offered, since the project is past them: ${deadlines.passed.map((phase) => `\`${phase}\``).join(', ')}`,
          )}
        </p>
      ) : null}
      {deadlines.unnamable.length > 0 ? (
        <p className="decision__hint">
          {neutralize(
            `not offered, since an \`until:\` cannot be written with the name: ${deadlines.unnamable
              .map((phase) => `\`${phase}\``)
              .join(', ')}`,
          )}
        </p>
      ) : null}
      {deadlines.offered.length > 0 ? (
        <>
          <label className="decision__label" htmlFor={untilId}>
            until
          </label>
          <select id={untilId} value={until} onChange={(event) => setUntil(event.target.value)}>
            <option value="">none</option>
            {deadlines.offered.map((phase) => (
              <option key={phase} value={phase}>
                {neutralize(phase)}
              </option>
            ))}
          </select>
        </>
      ) : null}
      {blocked ? (
        <p className="decision__hint decision__hint--lines" role="status">
          {neutralize(blocked)}
        </p>
      ) : null}
      {/* On a narrow screen, the row of the step that stays at the bottom edge. */}
      <div className="decision__actions decision__actions--step">
        <button
          type="button"
          className="button"
          disabled={busy || named === '' || text === '' || blocked !== undefined}
          onClick={() => void write()}
        >
          Write defeater
        </button>
        <button type="button" className="button" disabled={busy} onClick={onCancel}>
          Cancel
        </button>
      </div>
    </div>
  )
}
