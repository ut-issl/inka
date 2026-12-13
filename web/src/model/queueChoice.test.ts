import { describe, expect, test } from 'vitest'

import { edge, node, snapshot } from '../test/factory'
import { DEFAULT_CHOICE, filters, offered, pageUrl, sameChoice } from './queueChoice'

describe('a choice for the queue', () => {
  test('asks for the page as it is when nothing is chosen', () => {
    expect(pageUrl('./api/page', DEFAULT_CHOICE)).toBe('./api/page')
  })

  test('is sent with the request for the page, each kind a list', () => {
    const url = pageUrl('./api/page', {
      states: ['on-hold', 'blocked'],
      tags: ['mass'],
      namespaces: ['power', '::'],
      order: 'roots-down',
    })
    const query = new URLSearchParams(url.split('?')[1])
    expect(query.get('state')).toBe('on-hold,blocked')
    expect(query.get('tag')).toBe('mass')
    expect(query.get('namespace')).toBe('power,::')
    expect(query.get('order')).toBe('roots-down')
  })

  test('the order alone is no filter', () => {
    expect(filters({ ...DEFAULT_CHOICE, order: 'id' })).toBe(false)
    expect(filters({ ...DEFAULT_CHOICE, tags: ['mass'] })).toBe(true)
    expect(sameChoice(DEFAULT_CHOICE, { ...DEFAULT_CHOICE })).toBe(true)
    expect(sameChoice(DEFAULT_CHOICE, { ...DEFAULT_CHOICE, order: 'id' })).toBe(false)
  })

  test('offers the tags and namespaces the nodes carry, each once', () => {
    const page = snapshot([
      node('a', { mode: 'objective', root: true, namespace: '', tags: ['mission'] }),
      node('power::b', { namespace: 'power', tags: ['mass', 'mission'] }),
      edge('a', 'power::b'),
    ])
    expect(offered(page)).toEqual({ tags: ['mass', 'mission'], namespaces: ['::', 'power'] })
  })
})
