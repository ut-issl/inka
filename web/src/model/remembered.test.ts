import { describe, expect, test } from 'vitest'

import { node, view } from '../test/factory'
import {
  forgetDraft,
  pruneDrafts,
  rememberDraft,
  rememberedDraft,
  rememberedExpanded,
  rememberedKey,
  rememberedSearch,
  rememberedViewport,
  rememberChoice,
  rememberedChoice,
  rememberExpanded,
  rememberSearch,
  rememberViewport,
} from './remembered'

const HASH = `sha256:${'0'.repeat(64)}`
const OTHER = `sha256:${'1'.repeat(64)}`

function nodes(...ids: string[]) {
  return view(ids.map((id) => node(id))).nodes
}

describe('remembered view state', () => {
  test('restores the expanded nodes, dropping the ids the page no longer has', () => {
    rememberExpanded('p', new Set(['a', 'gone', 'b']))

    expect(rememberedExpanded('p', nodes('a', 'b', 'new'))).toEqual(new Set(['a', 'b']))
  })

  test('remembers nothing for a page that names no project', () => {
    rememberExpanded(undefined, new Set(['a']))
    rememberSearch(undefined, 'pointing')

    expect(window.localStorage.length).toBe(0)
    expect(rememberedExpanded(undefined, nodes('a'))).toBeUndefined()
    expect(rememberedSearch(undefined)).toBe('')
  })

  test('keeps the state of one project apart from another’s', () => {
    rememberSearch('one', 'pointing')
    rememberViewport('one', { x: 10, y: 20, zoom: 0.5 })

    expect(rememberedSearch('two')).toBe('')
    expect(rememberedViewport('two')).toBeUndefined()
    expect(rememberedSearch('one')).toBe('pointing')
    expect(rememberedViewport('one')).toEqual({ x: 10, y: 20, zoom: 0.5 })
  })

  test('ignores what cannot be what it remembered', () => {
    window.localStorage.setItem(rememberedKey('p', 'graph.expanded'), '{not json')
    window.localStorage.setItem(rememberedKey('p', 'graph.viewport'), JSON.stringify({ x: 0, y: 0, zoom: 0 }))
    window.localStorage.setItem(rememberedKey('p', 'search'), JSON.stringify(42))

    expect(rememberedExpanded('p', nodes('a'))).toBeUndefined()
    expect(rememberedViewport('p')).toBeUndefined()
    expect(rememberedSearch('p')).toBe('')
  })

  test('forgets an emptied search', () => {
    rememberSearch('p', 'pointing')
    rememberSearch('p', '')

    expect(window.localStorage.getItem(rememberedKey('p', 'search'))).toBeNull()
  })
})

describe('the choice for the queue', () => {
  test('is restored for its project, without what the page no longer offers', () => {
    rememberChoice('p', { states: ['on-hold', 'stale'], tags: ['mass', 'gone'], namespaces: ['power'], order: 'sideways' })

    expect(rememberedChoice('p', { tags: ['mass'], namespaces: ['power'] })).toEqual({
      states: ['on-hold'],
      tags: ['mass'],
      namespaces: ['power'],
      order: 'leaves-up',
    })
    expect(rememberedChoice('q', { tags: [], namespaces: [] })).toBeUndefined()
  })
})

describe('draft comments', () => {
  test('are offered only under the view hash they were written for', () => {
    rememberDraft('p', 'a', HASH, 'looks right')

    expect(rememberedDraft('p', 'a', HASH)).toBe('looks right')
    expect(rememberedDraft('p', 'a', OTHER)).toBe('')
    expect(rememberedDraft('p', 'b', HASH)).toBe('')
  })

  test('are forgotten when the decision on their target and hash is recorded', () => {
    rememberDraft('p', 'a', HASH, 'looks right')
    rememberDraft('p', 'b', HASH, 'not yet')

    forgetDraft('p', 'a', HASH)

    expect(rememberedDraft('p', 'a', HASH)).toBe('')
    expect(rememberedDraft('p', 'b', HASH)).toBe('not yet')
  })

  test('may be kept for any target id, `__proto__` included', () => {
    rememberDraft('p', '__proto__', HASH, 'an odd id')

    expect(rememberedDraft('p', '__proto__', HASH)).toBe('an odd id')
    expect(rememberedDraft('p', 'toString', HASH)).toBe('')
  })

  test('are pruned when their hash is no longer the current hash of their target', () => {
    const page = nodes('a', 'b')
    page.get('a')!.view_hash = HASH
    page.get('b')!.view_hash = OTHER
    rememberDraft('p', 'a', HASH, 'still current')
    rememberDraft('p', 'b', HASH, 'written for an older text')
    rememberDraft('p', 'gone', HASH, 'its node was removed')

    pruneDrafts('p', page)

    expect(rememberedDraft('p', 'a', HASH)).toBe('still current')
    expect(rememberedDraft('p', 'b', HASH)).toBe('')
    expect(rememberedDraft('p', 'gone', HASH)).toBe('')
  })
})
