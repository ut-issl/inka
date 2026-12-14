import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react'

import type { Snapshot } from '../generated/Snapshot'
import { DEFAULT_CHOICE, offered, type QueueChoice, sameChoice } from '../model/queueChoice'
import { rememberChoice, rememberedChoice } from '../model/remembered'

/** What the viewer chose for the queue, and how a control changes it. */
export interface Choosing {
  readonly choice: QueueChoice
  readonly choose: (choice: QueueChoice) => void
}

/** The choice of the page in hand, for the sidebars of both surfaces. */
export const QueueChoiceContext = createContext<Choosing>({ choice: DEFAULT_CHOICE, choose: () => {} })

export function useQueueChoice(): Choosing {
  return useContext(QueueChoiceContext)
}

/**
 * Holds the viewer's choice for the queue: the default until a page names
 * its project, then what was remembered for that project, once. A change is
 * remembered for the project and asks for the page again with it.
 */
export function useChoiceState(snapshot: Snapshot | undefined): Choosing {
  const [choice, setChoice] = useState<QueueChoice>(DEFAULT_CHOICE)
  const project = snapshot?.project
  const restoredFor = useRef<string | null>(null)
  useEffect(() => {
    if (snapshot === undefined || project === undefined || restoredFor.current === project) return
    restoredFor.current = project
    // Another project starts from its own choice, or from none: never from
    // the one of the project before it.
    const next = rememberedChoice(project, offered(snapshot)) ?? DEFAULT_CHOICE
    setChoice((current) => (sameChoice(current, next) ? current : next))
  }, [snapshot, project])
  const choose = useCallback(
    (next: QueueChoice) => {
      setChoice(next)
      rememberChoice(project, next)
    },
    [project],
  )
  return { choice, choose }
}
