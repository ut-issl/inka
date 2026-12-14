import { act, renderHook } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import type { Snapshot } from '../generated/Snapshot'
import { DEFAULT_CHOICE } from '../model/queueChoice'
import { rememberChoice } from '../model/remembered'
import { node, snapshot } from '../test/factory'
import { useChoiceState } from './useQueueChoice'

function page(project: string): Snapshot {
  const built = snapshot([node('a', { mode: 'objective', root: true })])
  built.project = project
  return built
}

describe('the choice for the queue', () => {
  test('is restored for each project, and another project without one starts from none', async () => {
    rememberChoice('one', { ...DEFAULT_CHOICE, states: ['blocked'] })
    const { result, rerender } = renderHook(({ shown }: { shown: Snapshot }) => useChoiceState(shown), {
      initialProps: { shown: page('one') },
    })
    await act(async () => {})
    expect(result.current.choice.states).toEqual(['blocked'])

    rerender({ shown: page('two') })
    await act(async () => {})
    expect(result.current.choice).toEqual(DEFAULT_CHOICE)
  })
})
