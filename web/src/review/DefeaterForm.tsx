/**
 * The form a defeater is written in from a review: Raise defeater, Answer
 * defeater and Turn into defeater, as `inka review` asks for one — the id of
 * the new block, its text, and the phase of its `until:` — with a preview of
 * the text as the local view will render it.
 *
 * The block is a `fiat`; nothing else about it is asked. The phases offered
 * are the ones the page carries: from the current one on, whose names an
 * `until:` can be written with. Whether the id is free and the rest can be
 * written is the server's to say; a refusal is shown above the form, which
 * keeps what was typed.
 */

import { useId, useState } from 'react'

import { Markdown } from '../components/Markdown'
import type { Deadlines } from '../generated/Deadlines'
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
}

export function DefeaterForm({ name, on, initial = '', note, deadlines, onWrite, onCancel }: Props) {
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
        {text === '' ? <p className="decision__hint">Nothing is typed yet.</p> : <Markdown text={text} />}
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
      <div className="decision__actions">
        <button
          type="button"
          className="button"
          disabled={busy || named === '' || text === ''}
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
