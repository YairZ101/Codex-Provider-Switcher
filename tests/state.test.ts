import assert from 'node:assert/strict'
import test from 'node:test'
import { initialState, reduceDock } from '../src/state.ts'
import type { Choice, DockState } from '../src/types.ts'

const tick = (state: DockState) => reduceDock(state, { type: 'tick' })
const other: Choice = { id: 'gpt55', effort: 'Medium' }

test('provider drafts survive tabbing between providers but expire on close', () => {
  const start = initialState()
  let state = reduceDock(start, { type: 'settings' })
  state = reduceDock(state, { type: 'choose', choice: other })
  state = reduceDock(state, { type: 'provider', provider: 'openai' })
  state = reduceDock(state, { type: 'choose', choice: { id: 'sol', effort: 'High' } })
  state = reduceDock(state, { type: 'saveDefault' })
  state = reduceDock(state, { type: 'provider', provider: 'openrouter' })
  assert.deepEqual(state.choice, other)
  assert.deepEqual(state.preferences.defaults.openrouter, start.preferences.defaults.openrouter)
  assert.equal(state.preferences.defaults.openai.id, 'sol')
  state = reduceDock(state, { type: 'close' })
  assert.deepEqual(reduceDock(state, { type: 'settings' }).choice, start.choice)
})

test('quick switches ignore duplicate clicks and commit exactly once', () => {
  const start = initialState()
  assert.equal(reduceDock(start, { type: 'quick', provider: 'openai' }), start)
  const pending = reduceDock(start, { type: 'quick', provider: 'openrouter' })
  assert.equal(pending.panel, 'progress')
  assert.equal(pending.progress, 0)
  assert.equal(reduceDock(pending, { type: 'quick', provider: 'openrouter' }), pending)
  assert.equal(reduceDock(pending, { type: 'close' }), pending)
  assert.equal(reduceDock(pending, { type: 'settings' }), pending)
  assert.equal(reduceDock(pending, { type: 'provider', provider: 'openai' }), pending)
  assert.equal(reduceDock(pending, { type: 'saveDefault' }), pending)
  assert.equal(reduceDock(pending, { type: 'switch' }), pending)
  const verifying = tick(tick(pending))
  assert.deepEqual(verifying.current, start.current)
  assert.equal(verifying.message, 'Verifying history')
  const done = tick(verifying)
  assert.equal(done.panel, 'complete')
  assert.equal(done.branch, 1)
  assert.equal(done.progress, 100)
  assert.deepEqual(done.current, { id: 'kimi', effort: 'High' })
  const closed = tick(done)
  assert.equal(closed.panel, 'closed')
  assert.equal(tick(closed), closed)
})

test('one-time selections do not replace defaults and only a return simulates compaction', () => {
  const open = reduceDock(initialState(), { type: 'settings' })
  const custom = reduceDock(open, { type: 'choose', choice: other })
  const go = reduceDock(custom, { type: 'switch' })
  assert.equal(tick(go).message, 'Creating branch')
  const result = tick(tick(tick(go)))
  assert.deepEqual(result.current, other)
  assert.deepEqual(result.preferences, open.preferences)
  assert.deepEqual(reduceDock(result, { type: 'settings' }).choice, open.preferences.defaults.openai)
  const back = reduceDock(result, { type: 'quick', provider: 'openai' })
  assert.equal(tick(back).message, 'Summarizing a copy')
  const returned = tick(tick(tick(tick(back))))
  assert.equal(returned.branch, 2)
  assert.deepEqual(returned.current, open.current)
  assert.deepEqual(returned.choice, open.choice)
  assert.equal(reduceDock(returned, { type: 'close' }).panel, 'closed')
})

test('save only the selected default, without switching or dismissing the picker', () => {
  const settings = reduceDock(initialState(), { type: 'settings' })
  assert.deepEqual(settings.choice, settings.preferences.defaults.openrouter)
  const draft = reduceDock(settings, { type: 'choose', choice: other })
  assert.equal(reduceDock(draft, { type: 'settings' }), draft)
  const saved = reduceDock(draft, { type: 'saveDefault' })
  assert.deepEqual(saved, {
    ...draft, preferences: {
      ...draft.preferences, defaults: { ...draft.preferences.defaults, openrouter: other },
    },
  })
  const currentProvider = reduceDock(saved, { type: 'provider', provider: 'openai' })
  assert.deepEqual(currentProvider.choice, settings.preferences.defaults.openai)
  const newGPT: Choice = { id: 'sol', effort: 'Low' }
  const changed = reduceDock(currentProvider, { type: 'choose', choice: newGPT })
  const both = reduceDock(changed, { type: 'saveDefault' })
  assert.deepEqual(both.current, settings.current)
  assert.deepEqual(both.preferences.defaults, { openai: newGPT, openrouter: other })
  assert.deepEqual(initialState(both.preferences).preferences, both.preferences)
  assert.deepEqual(reduceDock(both, { type: 'provider', provider: 'openrouter' }).choice, other)
})

test('quick action always uses saved default, even with an unsent selection', () => {
  const open = reduceDock(initialState({ defaults: { openrouter: other } }), { type: 'settings' })
  const custom = reduceDock(open, { type: 'choose', choice: { id: 'glm', effort: 'High' } })
  assert.deepEqual(reduceDock(custom, { type: 'close' }).choice, other)
  assert.deepEqual(reduceDock(custom, { type: 'quick', provider: 'openrouter' }).choice, other)
  const active = reduceDock(custom, { type: 'provider', provider: 'openai' })
  const quick = reduceDock(active, { type: 'quick', provider: 'openrouter' })
  assert.equal(quick.panel, 'progress')
  assert.deepEqual(quick.choice, other)
})

test('active provider model and effort changes require neither a branch nor compaction', () => {
  const open = reduceDock(initialState(), { type: 'settings' })
  const active = reduceDock(open, { type: 'provider', provider: 'openai' })
  assert.equal(reduceDock(active, { type: 'switch' }), active)
  for (const id of ['astra', 'sol']) {
    const choice: Choice = { id, effort: 'High' }
    const draft = reduceDock(active, { type: 'choose', choice })
    const applied = reduceDock(draft, { type: 'switch' })
    assert.deepEqual(applied.current, choice)
    assert.equal(applied.panel, 'complete')
    assert.equal(applied.branch, 0)
    assert.deepEqual(applied.preferences, open.preferences)
    assert.deepEqual(tick(applied).choice, open.choice)
  }
})

test('dock appearance updates immediately and is independent of unsaved model choices', () => {
  const open = reduceDock(initialState(), { type: 'settings' })
  const draft = reduceDock(open, { type: 'choose', choice: other })
  const themed = reduceDock(draft, { type: 'appearance', theme: 'dark', snap: false })
  assert.deepEqual(themed, { ...draft, preferences: { ...draft.preferences, theme: 'dark', snap: false } })
  const closed = reduceDock(themed, { type: 'close' })
  assert.deepEqual(closed.choice, open.choice)
  assert.deepEqual(initialState(closed.preferences).preferences, themed.preferences)
  assert.equal(reduceDock(closed, { type: 'saveDefault' }), closed)
  assert.equal(reduceDock(closed, { type: 'appearance', theme: 'light', snap: true }), closed)
})

test('favorites round trip without changing a selection', () => {
  const open = reduceDock(initialState(), { type: 'settings' })
  const custom = reduceDock(open, { type: 'choose', choice: other })
  const star = reduceDock(custom, { type: 'favorite', id: other.id })
  assert.deepEqual(star.choice, other)
  assert.deepEqual(initialState(star.preferences).preferences.favorites, ['kimi', 'glm', other.id])
  assert.deepEqual(reduceDock(star, { type: 'favorite', id: other.id }), custom)
})

test('invalid saved fields and stale choices cannot select an incompatible model', () => {
  const clean = initialState()
  assert.deepEqual(initialState(null), clean)
  const loaded = initialState({
    defaults: { openai: other, openrouter: { id: 'glm', effort: 'Ultra' } },
    theme: 'unknown', favorites: ['glm', 'unknown', 'glm', null], snap: 'false',
  })
  assert.deepEqual(loaded.preferences, { ...clean.preferences, favorites: ['glm'] })
  const open = reduceDock(loaded, { type: 'settings' })
  assert.equal(reduceDock(open, { type: 'choose', choice: open.current }), open)
  assert.equal(reduceDock(open, { type: 'choose', choice: { id: 'kimi', effort: 'Ultra' } }), open)
  const gpt = reduceDock(open, { type: 'provider', provider: 'openai' })
  assert.equal(reduceDock(gpt, { type: 'choose', choice: other }), gpt)
  assert.equal(reduceDock(loaded, { type: 'switch' }), loaded)
})

test('dragging can change the panel side during a simulation without losing progress', () => {
  const state = tick(reduceDock(initialState(), { type: 'quick', provider: 'openrouter' }))
  const moved = reduceDock(state, { type: 'side', right: true })
  assert.equal(moved.opensRight, true)
  assert.equal(reduceDock(moved, { type: 'side', right: true }), moved)
  assert.deepEqual(reduceDock(moved, { type: 'flip' }), state)
})
