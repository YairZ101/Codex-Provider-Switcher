import assert from 'node:assert/strict'
import { after, before } from 'node:test'
import { chromium } from 'playwright-core'

const preview = new URL('../Edge Dock Preview.html', import.meta.url).href
export const button = (page, name) => page.getByRole('button', { name, exact: true })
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

export async function setup(t, overrides={}) {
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

  const calls = []
  const states = []
  const mocks = {
    preferences: () => ({ok:true, preferences}),
    status: () => status,
    catalog: r => ({ok:true, models:catalogs[r.provider]}),
    identify: r => ({...status, manual:!!r.manualLink, sourceTitle:'QA chat'}),
    switch: () => ({ok:false, error:'QA branch error'}),
    ...overrides,
  }
  async function engine(request) {
    calls.push(request)
    if (request.action === 'switch') switches.push(request)
    if (!mocks[request.action]) throw Error('Unexpected request: ' + request.action)
    return mocks[request.action](request)
  }
  const until = async (check, msg) => {
    const start = Date.now()
    while(!check()) {
      if (Date.now() - start > 5500) throw Error(msg)
      await new Promise(resolve => setTimeout(resolve, 25))
    }
  }
  for (const [label, width, height] of [['rail', 110, 255], ['flyout', 338, 408]]) {
    const page = await ctx.newPage()
    views[label] = page
    await page.setViewportSize({ width, height })
    await page.exposeFunction('bridge', async (command, args) => {
      if (command === 'engine' && label === 'rail') return engine(args.request)
      if (command === 'plugin:event|emit_to') {
        if (args.event === 'dock-state') {panels.push(args.payload.panel); states.push(args.payload)}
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
  const show = () => rail.evaluate(() => window.deliver('dock-control','show'))
  const check = badge => rail.getByText(badge,{exact:true}).waitFor()
  const create = button(flyout,'Create branch')
  const router = provider('openrouter')
  const gptButton = provider('openai')
  const settings = button(rail,'Settings')
  const repeated = el => el.evaluate(e => { for(let i=0;i<8;i++) e.click() })
  const settle = async () => {
    await rail.evaluate(() => new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))))
    await flyout.evaluate(() => new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))))
  }
  await check('Ready')
  t.after(() => assert.deepEqual(unexpected,[]))
  return {status, calls, switches, mocks, catalogs, states, panels, until, rail, flyout, router, gptButton, settings, show, check, create, repeated, settle, ids, kimi, gpt}
}
