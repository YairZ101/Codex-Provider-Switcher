import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { chromium } from 'playwright-core'

const preview = new URL('../Edge Dock Preview.html', import.meta.url).href
const button = (page, name) => page.getByRole('button', { name, exact: true })
let browser
before(async () => { browser = await chromium.launch({ channel: process.env.CPS_BROWSER || 'chrome' }) })
after(async () => { await browser?.close() })

async function workspace(t) {
  const ctx = await browser.newContext({ viewport: { width: 1080, height: 690 } })
  ctx.setDefaultTimeout(7500)
  const errors = []
  ctx.on('page', p => p.on('pageerror', error => errors.push(error.message)))
  ctx.on('request', r => { if (/^https?:/.test(r.url())) errors.push(r.url()) })
  t.after(async () => { await ctx.close(); assert.deepEqual(errors, []) })
  return ctx
}

test('offline round trip, settings and position persist on reload', async t => {
  const p = await (await workspace(t)).newPage()
  await p.goto(preview)
  await button(p, 'Settings').click()
  await p.locator('#destination-model').selectOption('glm')
  await p.locator('.edge-star').click()
  await button(p, 'Medium').click()
  await button(p, 'Switch now').click()
  await p.locator('.edge-status').waitFor()
  await p.locator('.edge-status').waitFor({ state: 'hidden' })
  assert.match(await p.locator('.browser-readout').innerText(), /GLM 5.4[\s\S]*Medium/)
  await p.locator('.edge-provider[data-provider=openai]').click()
  await p.getByText('Summarizing a copy').waitFor()
  await p.locator('.edge-status').waitFor({ state: 'hidden' })
  await button(p, 'Settings').click()
  assert.equal(await p.locator('#destination-model').inputValue(), 'kimi')
  await p.locator('#destination-model').selectOption('glm')
  await button(p, 'Medium').click()
  await p.getByRole('tab', { name: 'Dock' }).click()
  await button(p, 'Dark').click()
  await p.getByRole('switch').click()
  await p.getByRole('tab', { name: 'Models' }).click()
  await button(p, 'OpenAI').click()
  await button(p, 'OpenRouter').click()
  assert.equal(await p.locator('#destination-model').inputValue(), 'glm')
  assert.equal(await button(p, 'Medium').getAttribute('aria-pressed'), 'true')
  await button(p, 'Save as default').click()
  await p.getByText('Default saved').waitFor()
  assert.match(await p.locator('.browser-readout').innerText(), /GPT-6.2 Astra/)
  await button(p, 'Close').click()

  await p.locator('.edge-grip').click()
  const rail = p.locator('.edge-rail')
  const before = await rail.boundingBox()
  assert(before.x < 20)
  await p.mouse.move(before.x + 40, before.y + 16)
  await p.mouse.down()
  await p.mouse.move(256, 209, { steps: 10 })
  await p.mouse.up()
  const moved = await rail.boundingBox()
  assert(moved.x > 140)
  await p.reload()
  await rail.waitFor()
  assert.equal(await p.locator('.browser-preview').getAttribute('data-theme'), 'dark')
  assert(Math.abs((await rail.boundingBox()).x - moved.x) < 2)
  await button(p, 'Settings').click()
  assert.equal(await p.locator('#destination-model').inputValue(), 'glm')
  assert.equal(await p.locator('.edge-star').getAttribute('aria-pressed'), 'false')
  await p.getByRole('tab', { name: 'Dock' }).click()
  assert.equal(await p.getByRole('switch').isChecked(), false)
  await p.keyboard.press('Escape')
  await p.locator('.edge-panel').waitFor({ state: 'hidden' })
  await p.locator('.edge-provider[data-provider=openrouter]').click()
  await p.locator('.edge-status').waitFor({ state: 'hidden' })
  assert.match(await p.locator('.browser-readout').innerText(), /GLM 5.4[\s\S]*Medium/)
})

test('a single settings window supports both providers and same-provider changes', async t => {
  const p = await (await workspace(t)).newPage()
  await p.goto(preview)
  await button(p, 'Settings').click()
  assert.equal(await p.locator('.edge-rail button').count(), 4)
  assert.equal(await p.locator('.edge-tool').count(), 1)
  assert(await button(p, 'Save as default').isDisabled())
  await button(p, 'OpenAI').click()
  assert(await button(p, 'Switch now').isDisabled())
  await p.locator('#destination-model').selectOption('sol')
  assert(await button(p, 'Switch now').isEnabled())
  await button(p, 'Switch now').click()
  await p.getByText('Ultra reasoning · Applied').waitFor()
  assert.match(await p.locator('.browser-readout').innerText(), /GPT-6.2 Sol[\s\S]*Original chat/)
  await button(p, 'Settings').click()
  await button(p, 'OpenAI').click()
  assert.equal(await p.locator('#destination-model').inputValue(), 'astra')
  await p.getByRole('tab', { name: 'Models' }).press('ArrowRight')
  assert.equal(await p.getByRole('tab', { name: 'Dock' }).getAttribute('aria-selected'), 'true')
})

test('unavailable storage is disclosed instead of reporting a persistent save', async t => {
  const p = await (await workspace(t)).newPage()
  await p.addInitScript(() => { Storage.prototype.setItem = () => { throw new Error('Storage disabled') } })
  await p.goto(preview)
  await button(p, 'Settings').click()
  await p.locator('#destination-model').selectOption('glm')
  await button(p, 'Save as default').click()
  await p.getByText('Session default').waitFor()
  await p.getByRole('tab', { name: 'Dock' }).click()
  await p.getByText('Changes last for this session only.').waitFor()
})

test('floating preview shares the selection with its original tab', async t => {
  const p = await (await workspace(t)).newPage()
  await p.goto(preview)
  if (!await p.evaluate(() => 'documentPictureInPicture' in window)) {
    t.skip('Document Picture-in-Picture unavailable')
    return
  }
  await button(p, 'Float dock').click()
  const waitFor = selector => p.waitForFunction(
    s => !!window.documentPictureInPicture.window?.document.querySelector(s), selector)
  const click = selector => p.evaluate(
    s => window.documentPictureInPicture.window.document.querySelector(s).click(), selector)
  await waitFor('.edge-tool')
  await click('.edge-tool')
  await waitFor('#destination-model')
  await click('.edge-primary')
  await waitFor('.edge-status')
  await waitFor('.floating-summary')
  await button(p, 'Return dock').click()
  await p.locator('.edge-rail').waitFor()
  assert.match(await p.locator('.browser-readout').innerText(), /Kimi K3.1 Pro/)
})

test('native rail and flyout confirm a real-ID round trip and surface the next engine failure', async t => {
  const ctx = await workspace(t)
  const views = {}
  const operations = []
  const unexpected = []
  const switches = []
  const panels = []
  const ids = [
    '7e56fad2-d823-4bf1-8c60-f8fbdfe28035',
    '776f6003-84da-4a72-b035-6b81d8f430f5',
    '8c841665-4380-4fc7-a0b8-2b36bdcb3866',
  ]
  const gpt = 'gpt-6.2-astra'
  const kimi = 'moonshotai/kimi-k3.1-pro'
  const glm = 'z-ai/glm-5.4'
  const preferences = {
    gpt, gpt_effort: 'ultra', router: kimi, router_effort: 'high',
    compact: kimi, compact_effort: 'high', favorites: [],
  }
  const high = ['low', 'medium', 'high']
  const ultra = [...high, 'ultra']
  const catalogs = {
    openai: [
      { id: gpt, name: 'GPT-6.2 Astra', efforts: ultra, defaultEffort: 'ultra' },
      { id: 'gpt-6.2-sol', name: 'GPT-6.2 Sol', efforts: ultra, defaultEffort: 'ultra' },
    ],
    openrouter: [
      { id: kimi, name: 'Kimi K3.1 Pro', efforts: high, defaultEffort: 'high' },
      { id: glm, name: 'GLM 5.4', efforts: high, defaultEffort: 'high' },
    ],
  }
  let status = {
    ok: true, id: ids[0], provider: 'openai', model: gpt, effort: 'ultra', busy: false, draft: false,
  }
  // Hold each request until the UI has rendered progress. The test controls
  // completion, so a slow machine cannot skip past a transient progress state.
  let finish
  let ambiguous = false
  const lookups = []
  let linkRequired = false
  async function engine(request) {
    switch (request.action) {
      case 'preferences': return { ok: true, preferences }
      case 'status': return ambiguous ? { ok: false, canIdentify: true, busy: false, draft: false } : status
      case 'identify':
        lookups.push(request)
        if (request.manualLink) return { ...status, manual: true, sourceTitle: 'Sample chat' }
        if (linkRequired) return { ok: false, linkRequired: true, error: 'The Copy menu did not open.' }
        return status
      case 'catalog': return { ok: true, models: catalogs[request.provider] }
      case 'switch': {
        switches.push(request)
        const pending = new Promise(resolve => { finish = resolve })
        await views.rail.evaluate(() => window.deliver('engine-progress', 'Verifying history'))
        await pending
        if (switches.length >= 3) return { ok: false, error: 'Chat changed during switching.' }
        status = {
          ...status, id: ids[switches.length], provider: request.target,
          model: request.model, effort: request.effort,
        }
        return { ...status, opened: true }
      }
      default:
        unexpected.push(request)
        return { ok: false, error: 'Unexpected mock request' }
    }
  }
  for (const [label, width, height] of [['rail', 110, 255], ['flyout', 338, 408]]) {
    const page = await ctx.newPage()
    views[label] = page
    await page.setViewportSize({ width, height })
    await page.exposeFunction('bridge', async (command, args) => {
      if (command === 'engine' && label === 'rail') return engine(args.request)
      if (command === 'plugin:event|emit_to') {
        if (args.event === 'dock-state') panels.push(args.payload.panel)
        return views[args.target.label]?.evaluate(a => window.deliver?.(a.event, a.payload), args)
      }
      if (command === 'arrange') {
        operations.push(args.mode + ' ' + args.panel)
        return args.mode === 'flip'
      }
      if (command === 'drag_rail') operations.push(command)
      else if (command !== 'preview_status') unexpected.push(command)
    })
    await page.addInitScript(label => {
      window.isTauri = true
      const handlers = []
      const listeners = {}
      window.deliver = (event, payload) => listeners[event]?.({ event, payload, id: 1 })
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label }, currentWebview: { label } },
        transformCallback: fn => handlers.push(fn) - 1,
        invoke: async (command, args) => {
          if (command === 'plugin:event|listen') {
            if (args.target.label !== label) throw new Error('Wrong listener target')
            listeners[args.event] = handlers[args.handler]
            return args.handler
          }
          return window.bridge(command, args)
        },
      }
    }, label)
    await page.goto(preview)
  }
  const { rail, flyout } = views
  const provider = id => rail.locator('.edge-provider[data-provider=' + id + ']')
  const active = id => rail.locator('.edge-provider[data-provider=' + id + '][aria-pressed=true]')
  async function selectModel(name) {
    const select = flyout.locator('#destination-model')
    await select.locator('option').filter({ hasText: name }).waitFor({ state: 'attached' })
    await select.selectOption({ label: name })
    await select.locator('option:checked').filter({ hasText: name }).waitFor({ state: 'attached' })
  }
  async function confirm(count) {
    const create = button(flyout, 'Create branch')
    await create.waitFor()
    assert.equal(switches.length, count)
    const remember = flyout.getByRole('checkbox', { name: 'Remember for this direction' })
    assert.equal(await remember.isChecked(), false)
    await remember.check()
    await create.click()
  }
  async function complete(index, source, target, model, effort) {
    await flyout.getByText('Verifying history').waitFor()
    assert.equal(switches.length, index + 1)
    assert.deepEqual(switches[index], {
      action: 'switch', source, target, id: ids[index], model, effort,
      compactModel: kimi, compactEffort: 'high',
    })
    assert.equal(await provider(source).getAttribute('aria-pressed'), 'true')
    finish()
  }

  await active('openai').waitFor()
  await button(rail, 'Settings').click()
  await button(flyout, 'OpenAI').click()
  await selectModel('GPT-6.2 Sol')
  assert(await button(flyout, 'Switch now').isDisabled())
  await button(flyout, 'OpenRouter').click()
  await selectModel('GLM 5.4')
  await button(flyout, 'Medium').click()
  await flyout.locator('.edge-segments [aria-pressed=true]').filter({ hasText: 'Medium' }).waitFor()
  await button(flyout, 'Switch now').click()
  await confirm(0)
  await complete(0, 'openai', 'openrouter', glm, 'medium')
  await active('openrouter').waitFor()
  await flyout.locator('.edge-status').waitFor({ state: 'hidden' })
  await rail.evaluate(() => window.deliver('dock-control', 'settings'))
  await flyout.getByText('A copy is summarized before switching.').waitFor()
  await button(flyout, 'Close').click()
  await flyout.locator('.edge-panel').waitFor({ state: 'hidden' })
  await provider('openai').click()
  await confirm(1)
  await complete(1, 'openrouter', 'openai', gpt, 'ultra')
  await active('openai').waitFor()
  await flyout.locator('.edge-status').waitFor({ state: 'hidden' })

  // Remembering consent skips only this direction's disclosure. The one-off
  // GLM choice must not have replaced the Kimi default. Fail this switch.
  panels.length = 0
  await provider('openrouter').click()
  await complete(2, 'openai', 'openrouter', kimi, 'high')
  await flyout.getByText('Chat changed during switching.').waitFor()
  assert.equal(await provider('openai').getAttribute('aria-pressed'), 'true')
  assert.equal(await provider('openrouter').getAttribute('aria-pressed'), 'false')
  assert(!panels.includes('complete'))
  await button(flyout, 'Close').click()
  await flyout.getByText('Chat changed during switching.').waitFor({ state: 'hidden' })
  ambiguous = true
  await rail.evaluate(() => window.deliver('dock-control', 'show'))
  await rail.getByText('Check', { exact: true }).waitFor()
  assert.equal(lookups.length, 0)
  await provider('openrouter').click()
  await button(flyout, 'Create branch').waitFor()
  assert.deepEqual(lookups, [{ action: 'identify' }])
  assert.equal(switches.length, 3)
  assert.equal(await flyout.getByRole('checkbox').count(), 0)
  await button(flyout, 'Cancel').click()
  await flyout.locator('.live-decision').waitFor({ state: 'hidden' })

  // An ambiguous chat whose Copy menu is unavailable needs an explicit,
  // single-use link. Previously remembered consent must not apply here.
  linkRequired = true
  const manualLink = 'codex://threads/' + ids[2]
  const input = flyout.getByRole('textbox', { name: 'Chat link' })
  const verify = button(flyout, 'Verify link')
  const create = button(flyout, 'Create branch')
  async function checkNoSavedLink() {
    for (const page of [rail, flyout]) {
      const saved = await page.evaluate(id => [localStorage, sessionStorage].some(storage => {
        const text = JSON.stringify(storage)
        return text.includes(id) || text.includes('codex://threads/')
      }), ids[2])
      assert.equal(saved, false)
    }
  }
  async function verifyManually() {
    const before = lookups.length
    await rail.evaluate(() => window.deliver('dock-control', 'show'))
    await rail.getByText('Check', { exact: true }).waitFor()
    await provider('openrouter').click()
    await flyout.getByText('The Copy menu did not open.').waitFor()
    await flyout.getByText('Paste chat link', { exact: true }).waitFor()
    assert.equal(await input.inputValue(), '')
    await input.fill('codex://threads/invalid')
    assert(await verify.isDisabled())
    assert.deepEqual(lookups.slice(before), [{ action: 'identify' }])
    await input.fill(manualLink)
    await verify.click()
    await create.waitFor()
    await flyout.getByText('Sample chat').waitFor()
    assert.deepEqual(lookups.slice(before), [{ action: 'identify' }, { action: 'identify', manualLink }])
    assert.equal(await flyout.getByRole('checkbox').count(), 0)
    assert.equal(switches.length, 3)
  }
  await rail.getByText('Check', { exact: true }).waitFor()
  await button(rail, 'Settings').click()
  await button(flyout, 'Use a copied chat link').click()
  await input.waitFor()
  assert.equal(lookups.length, 1)
  await button(flyout, 'Cancel').click()
  await input.waitFor({ state: 'hidden' })
  await verifyManually()
  await button(flyout, 'Cancel').click()
  await create.waitFor({ state: 'hidden' })
  await checkNoSavedLink()
  await verifyManually()
  await create.click()
  await flyout.getByText('Verifying history').waitFor()
  assert.equal(switches.length, 4)
  assert.deepEqual(switches[3], {
    action: 'switch', identified: true, manualLink, source: 'openai', target: 'openrouter',
    id: ids[2], model: kimi, effort: 'high', compactModel: kimi, compactEffort: 'high',
  })
  finish()
  await flyout.getByText('Chat changed during switching.').waitFor()
  await button(flyout, 'Close').click()
  await flyout.getByText('Chat changed during switching.').waitFor({ state: 'hidden' })
  await checkNoSavedLink()
  assert(!panels.includes('complete'))
  await rail.locator('.edge-grip').click()
  await rail.mouse.move(50, 27)
  await rail.mouse.down()
  await rail.mouse.move(66, 36, { steps: 5 })
  await rail.mouse.up()
  assert(operations.some(s => s.startsWith('flip ')))
  assert(operations.includes('drag_rail'))
  assert.equal(switches.length, 4)
  assert.deepEqual(unexpected, [])
})
