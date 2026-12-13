import test from 'node:test'
import assert from 'node:assert/strict'
import { initialLive, liveKey, loadLivePreferences, readLivePreferences, reduceLive, switchRequest, type Result } from '../src/live.ts'
import type { DockState, Provider } from '../src/types.ts'

const pref = readLivePreferences(undefined, {
  gpt: 'gpt-test', gpt_effort: 'ultra', router: 'test/kimi', router_effort: 'high',
  compact: 'test/compact', compact_effort: 'low', favorites: ['openrouter|test/kimi'],
})!
const source = { ok: true, id: 'source', provider: 'openai' as const, model: 'gpt-test', effort: 'ultra', busy: false, draft: false }
const initialized = reduceLive(initialLive(), { type: 'init', preferences: pref })
function status(s: DockState, result: Result) {
  return reduceLive(s, { type: 'status', revision: s.live!.revision, result })
}
const idle = status(initialized, source)
const quick = { type: 'quick' as const, provider: 'openrouter' as const }
const confirm = { type: 'confirm' as const, remember: true, revision: idle.live!.revision }
const progress = reduceLive(reduceLive(idle, quick), confirm)
const dest = { ...source, provider: 'openrouter' as const, id: 'new', model: 'test/kimi', effort: 'high', opened: true }

function withCatalog(s: DockState, provider: Provider) {
  return reduceLive(s, { type: 'catalog', provider, result: { ok: true, models: [
    { id: 'gpt-test', name: 'GPT', efforts: ['ultra'] },
    { id: 'test/kimi', name: 'Kimi', efforts: ['low','high'] },
    { id: 'test/freeform', name: 'Automatic', efforts: [], defaultEffort: '' },
  ] } })
}

test('live defaults are imported once and never use the demo aliases', () => {
  assert.deepEqual(pref.favorites, ['test/kimi'])
  assert.deepEqual(readLivePreferences(pref), pref)
  assert.equal(readLivePreferences(undefined, { router: 'kimi', gpt: 'astra' }), undefined)
  assert.equal(readLivePreferences({ ...pref, summary: { id: 'not-qualified', effort: 'high' } }), undefined)
  assert.equal(JSON.stringify(pref).includes('source'), false)
})

function stored(values: Record<string, unknown>) {
  const keys = Object.keys(values)
  return { length: keys.length, key: (i: number) => keys[i] ?? null,
    getItem: (key: string) => keys.includes(key) ? JSON.stringify(values[key]) : null }
}

test('renaming the dock preserves validated preferences and gives the new key priority', () => {
  const saved = { ...pref, theme: 'dark', snap: false, oneClick: ['openrouter'] }
  const earlier = { 'cps-v2-live-preferences-1': saved, 'cps-demo-preferences': pref }
  assert.deepEqual(loadLivePreferences(stored(earlier)), saved)
  assert.deepEqual(loadLivePreferences(stored({ ...earlier, [liveKey]: pref })), pref)
})

test('ambiguous, invalid and demo settings cannot enable live switching', () => {
  assert.equal(loadLivePreferences(stored({ 'cps-demo-preferences': pref })), undefined)
  assert.equal(loadLivePreferences(stored({ 'cps-v2-live-preferences-1': { oneClick: ['openrouter'] } })), undefined)
  assert.equal(loadLivePreferences(stored({
    'cps-v1-live-preferences-1': pref, 'cps-v2-live-preferences-1': pref,
  })), undefined)
})

test('unknown, ambiguous, busy, draft and same-provider chats cannot start a switch', () => {
  for (const result of [{ ok: false }, { ...source, busy: true }, { ...source, draft: true }, dest]) {
    const s = status(idle, result)
    assert.equal(reduceLive(s, quick), s)
  }
  assert.equal(reduceLive(initialized, quick), initialized)
  assert.equal(reduceLive(idle, confirm), idle)
})

test('switch freezes the expected ID and model, and ignores a second click or in-flight status', () => {
  assert.equal(progress.panel, 'progress')
  assert.deepEqual(switchRequest(progress), { action: 'switch', id: 'source', source: 'openai', target: 'openrouter',
    model: 'test/kimi', effort: 'high', compactModel: 'test/compact', compactEffort: 'low' })
  for (const event of [quick, confirm, { type: 'status', result: dest, revision: progress.live!.revision }, { type: 'close' }] as const) {
    assert.equal(reduceLive(progress, event), progress)
  }
})

test('failed or mismatched results never report success or remember the decision', () => {
  for (const result of [{ ok: false }, { ...dest, id: source.id }, { ...dest, provider: source.provider },
    { ...dest, model: 'test/wrong' }, { ...dest, effort: 'low' }]) {
    const s = reduceLive(progress, { type: 'finished', result })
    assert.equal(s.panel, 'notice')
    assert.equal(s.live?.chat?.id, source.id)
    assert.deepEqual(s.preferences.oneClick, [])
  }
})

test('a verified result does not override the visible chat and permissions are directional', () => {
  const result = reduceLive(progress, { type: 'finished', result: dest })
  assert.equal(result.panel, 'complete')
  assert.equal(result.live?.chat, undefined)
  assert.deepEqual(result.preferences.oneClick, ['openrouter'])
  const observed = status(reduceLive(result, { type: 'done' }), dest)
  assert.equal(observed.live?.chat?.id, dest.id)
  assert.equal(reduceLive(observed, { type: 'quick', provider: 'openai' }).panel, 'confirm')
  const s = reduceLive(reduceLive(observed, { type: 'settings' }), { type: 'resetApprovals' })
  assert.deepEqual(s.preferences.oneClick, [])
  const unopened = reduceLive(progress, { type: 'finished', result: { ...dest, opened: false } })
  assert.equal(unopened.panel, 'notice')
  assert.equal(unopened.live?.chat?.id, source.id)
})

test('catalog filtering, no-effort models and independent summary preferences', () => {
  let s = withCatalog(reduceLive(idle, { type: 'settings' }), 'openrouter')
  assert.equal(s.live?.catalog.length, 2)
  const choice = { id: 'test/freeform', effort: '' }
  assert.equal(reduceLive(s, { type: 'choose', choice: { ...choice, effort: 'high' } }), s)
  s = reduceLive(reduceLive(s, { type: 'summary', choice }), { type: 'saveSummary' })
  assert.deepEqual(s.preferences.summary, choice)
  assert.equal(s.preferences.defaults.openrouter.id, 'test/kimi')
  s = reduceLive(reduceLive(s, { type: 'choose', choice }), { type: 'saveDefault' })
  assert.deepEqual(s.preferences.defaults.openrouter, choice)
  assert.equal(status(s, dest).panel, 'closed')
})

test('a chat without a unique title needs a real link lookup, then explicit branch approval', () => {
  const unknown = { ok: false, canIdentify: true, busy: false, draft: false }
  const saved = { ...idle, preferences: { ...pref, oneClick: ['openrouter' as const] } }
  const ambiguous = status(saved, unknown)
  const check = reduceLive(ambiguous, quick)
  assert.equal(check.panel, 'progress')
  assert.deepEqual(switchRequest(check), { action: 'identify' })
  const review = reduceLive(check, { type: 'finished', result: source })
  assert.equal(review.panel, 'confirm')
  assert.equal(status(review, dest), review)
  const confirmed = reduceLive(review, { type: 'confirm', remember: false, revision: review.live!.revision })
  assert.equal(confirmed.panel, 'progress')
  const request = switchRequest(confirmed)
  assert.equal(request.action, 'switch')
  assert.equal(request.identified, true)
  assert.equal(request.id, source.id)
  assert.equal(reduceLive(check, { type: 'finished', result: dest }).panel, 'notice')
  for (const result of [{ ...unknown, busy: true }, { ...unknown, draft: true }]) {
    const blocked = status(saved, result)
    assert.equal(reduceLive(blocked, quick), blocked)
  }
})

test('direct link checks require an exact matching ID and ignore prior one-click consent', () => {
  const id = '00000000-0000-4000-8000-000000000009'
  const otherId = '00000000-0000-4000-8000-000000000008'
  const manualLink = 'codex://threads/' + id
  const prefs = { ...pref, oneClick: ['openrouter' as const] }
  const known = status({ ...idle, preferences: prefs }, { ...source, id })
  const settings = withCatalog(reduceLive(known, { type: 'settings' }), 'openrouter')
  const ask = reduceLive(settings, { type: 'useLink' })
  assert.equal(ask.panel, 'link')
  for (const link of ['https://example.com', id, manualLink + '?q', 'codex://threads/' + otherId]) {
    assert.equal(reduceLive(ask, { type: 'verifyLink', link, revision: ask.live!.revision }).panel, 'link')
  }
  const checking = reduceLive(ask, { type: 'verifyLink', link: ' ' + manualLink + '/ ', revision: ask.live!.revision })
  assert.deepEqual(switchRequest(checking), { action: 'identify', manualLink })
  for (const result of [{ ...source, id }, { ...source, id: otherId, manual: true, sourceTitle: 'Sample' }]) {
    assert.equal(reduceLive(checking, { type: 'finished', result }).panel, 'notice')
  }
  const review = reduceLive(checking, { type: 'finished', result: { ...source, id, manual: true, sourceTitle: 'Sample' } })
  assert.equal(review.panel, 'confirm')
  assert.equal(reduceLive(review, { type: 'close' }).live?.manualLink, undefined)
  assert.equal(reduceLive(review, { type: 'close' }).live?.sourceTitle, undefined)
  const approved = reduceLive(review, { ...confirm, revision: review.live!.revision })
  assert.equal(approved.panel, 'progress')
  assert.equal(switchRequest(approved).manualLink, manualLink)
  assert(!JSON.stringify(review.preferences).includes(id))
})

test('a failed copy after automatic confirmation still requires a new review', () => {
  const s = reduceLive(progress, { type: 'finished', result: { ok: false, linkRequired: true, error: 'Clipboard busy' } })
  assert.equal(s.panel, 'link')
  assert.equal(s.live?.remember, false)
  assert.equal(s.live?.chat?.id, source.id)
  assert.equal(reduceLive(s, confirm), s)
  assert.equal(reduceLive(s, quick), s)
  assert.equal(status(s, dest), s)
})

test('dismissing a verified source invalidates the old status and any queued confirmation', () => {
  const ambiguous = { ok: false, canIdentify: true, busy: false, draft: false }
  const checking = reduceLive(status(idle, ambiguous), quick)
  const review = reduceLive(checking, { type: 'finished', result: source })
  const revision = review.live!.revision
  for (const type of ['close', 'settings'] as const) {
    const cancelled = reduceLive(review, { type })
    assert.equal(cancelled.live!.chat, undefined)
    assert.equal(cancelled.live!.identified, false)
    assert.equal(cancelled.live!.canIdentify, false)
    assert.equal(cancelled.live!.waiting, 'Checking')
    assert.equal(cancelled.current.id, '')
    assert.equal(reduceLive(cancelled, quick), cancelled)
    assert.equal(reduceLive(cancelled, { type: 'status', result: source, revision }), cancelled)
    const retry = reduceLive(status(cancelled, ambiguous), quick)
    assert.equal(retry.panel, 'progress')
    assert.deepEqual(switchRequest(retry), { action: 'identify' })
    const next = reduceLive(retry, { type: 'finished', result: { ...source, id: 'different' } })
    assert.equal(next.panel, 'confirm')
    assert.equal(reduceLive(next, { ...confirm, revision }), next)
    const approved = reduceLive(next, { ...confirm, revision: next.live!.revision })
    assert.equal(approved.panel, 'progress')
    assert.equal(switchRequest(approved).id, 'different')
    assert.equal(approved.live!.remember, false)
  }
})

test('a delayed link submission cannot enter a newly opened paste dialog', () => {
  const settings = withCatalog(reduceLive(idle, { type: 'settings' }), 'openrouter')
  const ambiguous = { ok: false, canIdentify: true, busy: false, draft: false }
  const first = reduceLive(status(settings, ambiguous), { type: 'useLink' })
  assert.equal(first.panel, 'link')
  const dismissed = reduceLive(first, { type: 'close' })
  const reopened = reduceLive(status(dismissed, ambiguous), { type: 'settings' })
  const second = reduceLive(reopened, { type: 'useLink' })
  const link = 'codex://threads/00000000-0000-4000-8000-000000000033'
  assert.equal(second.panel, 'link')
  assert.equal(reduceLive(second, { type: 'verifyLink', revision: first.live!.revision, link }), second)
  const verifying = reduceLive(second, { type: 'verifyLink', revision: second.live!.revision, link })
  assert.deepEqual(switchRequest(verifying), { action: 'identify', manualLink: link })
})
