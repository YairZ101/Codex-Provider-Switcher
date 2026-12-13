import assert from 'node:assert/strict'
import { test } from 'node:test'
import { button, setup } from './desktop-fixture.mjs'

test('Cancel releases the verified chat before another click or a delayed foreground lookup', async t => {
  const { router, flyout, settings, create, mocks, status, show, check, states, switches, calls,
    until, settle, repeated, ids } = await setup(t)
  const ambiguous = { ok: false, canIdentify: true, busy: false, draft: false }
  const sourceTitle = 'This chat title is intentionally longer than the available width of the dock'.repeat(2)
  mocks.status = () => ambiguous
  mocks.identify = () => ({ ...status, manual: true, sourceTitle })
  await show()
  await check('Check')
  await settings.click()
  await button(flyout, 'Use a copied chat link').click()
  await flyout.getByRole('textbox', { name: 'Chat link' }).fill('codex://threads/' + ids[0])
  await button(flyout, 'Verify link').click()
  await create.waitFor()
  await flyout.getByText(sourceTitle).waitFor()
  assert.equal(await flyout.locator('.live-verified code').innerText(), ids[0])
  const wraps = await flyout.getByText('Source', { exact: true }).evaluate(label =>
    label.getBoundingClientRect().height > parseFloat(getComputedStyle(label).lineHeight) + 1)
  assert.equal(wraps, false, 'Source label wraps beside a long chat title')
  const pending = Promise.withResolvers()
  let started = false
  mocks.status = () => { started = true; return pending.promise }
  try {
    await button(flyout, 'Cancel').click()
    await create.waitFor({ state: 'hidden' })
    await until(() => started, 'status not dispatched')
    await check('Checking')
    assert(await router.isDisabled())
    await repeated(router)
    await settle()
    const { panel, live } = states.at(-1)
    assert.equal(panel, 'closed')
    assert.equal(live.chat, undefined)
    assert.equal(live.sourceTitle, undefined)
    assert.equal(live.manualLink, undefined)
    assert.equal(live.identified, false)
    assert.equal(calls.filter(r => r.action === 'identify').length, 1)
    assert.equal(switches.length, 0)
  } finally {
    pending.resolve(ambiguous)
  }
  await check('Check')
  mocks.identify = () => ({ ...status, id: ids[1] })
  await router.click()
  await create.waitFor()
  assert.equal(await flyout.locator('.live-verified code').innerText(), ids[1])
  assert.deepEqual(calls.filter(r => r.action === 'identify'), [
    { action: 'identify', manualLink: 'codex://threads/' + ids[0] }, { action: 'identify' },
  ])
  assert.equal(switches.length, 0)
})
