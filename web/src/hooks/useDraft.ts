import { useCallback, useState } from 'react'

import { rememberDraft, rememberedDraft } from '../model/remembered'

/**
 * The comment of a decision on `target`, kept as a draft under the view hash
 * `hash` while it is written: it is there again when the target is opened
 * again under the same content, and never under another.
 */
export function useDraft(project: string | undefined, target: string, hash: string) {
  const key = `${project ?? ''}\n${target}\n${hash}`
  const [draft, setDraft] = useState(() => ({ key, comment: rememberedDraft(project, target, hash) }))
  // Another target or another content reads its own draft.
  const current = draft.key === key ? draft : { key, comment: rememberedDraft(project, target, hash) }
  if (current !== draft) setDraft(current)
  const setComment = useCallback(
    (comment: string) => {
      setDraft({ key, comment })
      rememberDraft(project, target, hash, comment)
    },
    [project, target, hash, key],
  )
  return { comment: current.comment, setComment }
}
