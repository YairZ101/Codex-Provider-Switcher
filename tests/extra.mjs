import assert from 'node:assert/strict'
import { test } from 'node:test'
import { button, setup } from './desktop-fixture.mjs'

test('Repeated clicks, repeated confirms, Escape and tray settings while in flight submit just once; rejected transport never retries', async t => {
  const {rail,flyout,router,settings,create,repeated,switches,check,panels,until,settle} = await setup(t,{
    switch: () => work.promise,
  })
  const work = Promise.withResolvers()
  await repeated(router)
  await create.waitFor()
  assert.equal(switches.length,0)
  await repeated(create)
  await check('Working')
  await until(() => switches.length > 0,'switch never started')
  assert.equal(switches.length,1)
  assert(await settings.isDisabled())
  assert(await router.isDisabled())
  await repeated(router)
  await flyout.keyboard.press('Escape')
  await rail.evaluate(()=>window.deliver('dock-control','settings'))
  await settle()
  assert.equal(panels.at(-1),'progress')
  work.reject(Error('synthetic IPC loss'))
  await flyout.getByText(/No confirmed result/).waitFor()
  await button(flyout,'Close').click()
  await check('Ready')
  await settle()
  assert.equal(switches.length,1)
  assert(!panels.includes('complete'))
})

test('Busy, draft, no chat and unknown draft block provider, settings and copied link actions; Ready recovers',async t=>{
  const {flyout,router,gptButton,settings,mocks,status,show,check,repeated,switches,create,calls} = await setup(t)
  for(const [result,badge] of [
    [{...status,busy:true},'Busy'], [{...status,draft:true},'Draft'],
    [{ok:false,error:'No project'},'No chat'], [{...status,draft:undefined},'No chat'],
  ]) {
    mocks.status=()=>result
    await show()
    await check(badge)
    assert(await router.isDisabled())
    assert(await gptButton.isDisabled())
    await repeated(router)
    await settings.click()
    await flyout.locator('#destination-model').waitFor()
    assert(await button(flyout,'Switch now').isDisabled())
    assert.equal(await button(flyout,'Use a copied chat link').count(),0)
    await button(flyout,'Close').click()
    await flyout.locator('.edge-panel').waitFor({state:'hidden'})
  }
  mocks.status=()=>status
  await show()
  await check('Ready')
  await router.click()
  await create.waitFor()
  await button(flyout,'Cancel').click()
  assert.equal(switches.length,0)
  assert.equal(calls.filter(r=>r.action==='identify').length,0)
})

test('A stale poll arriving after a newer wake cannot revert Ready or dismiss a confirmation',async t=>{
  const {mocks,status,show,check,router,create,switches,until,settle,flyout} = await setup(t)
  const wait = Promise.withResolvers()
  let started=false
  mocks.status=()=>{started=true;return wait.promise}
  await show()
  await until(()=>started,'status not dispatched')
  mocks.status=()=>({...status,draft:true})
  await show()
  await check('Draft')
  wait.resolve(status)
  await settle()
  assert(await router.isDisabled())
  assert(await router.page().getByText('Draft',{exact:true}).isVisible())
  mocks.status=()=>status
  await show()
  await check('Ready')
  const slow=Promise.withResolvers()
  started=false
  mocks.status=()=>{started=true;return slow.promise}
  await show()
  await until(()=>started,'second status pending')
  await router.click()
  await create.waitFor()
  slow.resolve({...status,busy:true})
  await settle()
  assert(await create.isVisible())
  await flyout.keyboard.press('Escape')
  await create.waitFor({state:'hidden'})
  await check('Busy')
  assert.equal(switches.length,0)
})

test('Flyout reload, cancel, and Escape do not confirm a branch or persist remembered consent',async t=>{
  const {router,create,flyout,switches,settle} = await setup(t)
  const opt = flyout.getByRole('checkbox')
  await router.click()
  await create.waitFor()
  await opt.check()
  await flyout.reload()
  await create.waitFor()
  assert.equal(await opt.isChecked(),false)
  await opt.check()
  await flyout.keyboard.press('Escape')
  await create.waitFor({state:'hidden'})
  await router.click()
  await create.waitFor()
  assert.equal(await opt.isChecked(),false)
  await button(flyout,'Cancel').click()
  await settle()
  assert.equal(switches.length,0)
})

test('Known chat rejects wrong ID, malformed deeplinks and a mismatched reply from verification',async t=>{
  const {settings,flyout,mocks,status,calls,ids,switches,create} = await setup(t)
  await settings.click()
  await button(flyout,'Use a copied chat link').click()
  const input = flyout.getByRole('textbox',{name:'Chat link'})
  const verify = button(flyout,'Verify link')
  const link='codex://threads/'+ids[0]
  for(const value of ['codex://threads/'+ids[1], link+'?extra=1',link+'#fragment',link+'/path',ids[0], 'https://example.invalid/'+ids[0]]) {
    await input.fill(value)
    assert(await verify.isDisabled())
    await input.press('Enter')
  }
  assert.equal(calls.filter(r=>r.action==='identify').length,0)
  mocks.identify=()=>({...status,id:ids[1],manual:true,sourceTitle:'Other'})
  await input.fill('  '+link.toUpperCase()+'/ ')
  await verify.click()
  await flyout.getByText('The link could not be verified.').waitFor()
  assert.deepEqual(calls.filter(r=>r.action==='identify'),[{action:'identify',manualLink:link}])
  assert.equal(await create.count(),0)
  assert.equal(switches.length,0)
})

test('A confirmed approval is revocable, stored across reload and not replayed',async t=>{
  const {router,rail,flyout,create,mocks,status,ids,kimi,settings,switches,check,settle} = await setup(t)
  mocks.switch=()=>({...status,id:ids[1],provider:'openrouter',model:kimi,effort:'high',opened:false})
  await router.click()
  await flyout.getByRole('checkbox').check()
  await create.click()
  await flyout.getByText('Branch ready').waitFor()
  await button(flyout,'Dismiss').click()
  await rail.reload()
  await check('Ready')
  await settings.click()
  await flyout.getByRole('tab',{name:'Dock'}).click()
  await button(flyout,'Ask before every switch').click()
  await button(flyout,'Ask before every switch').waitFor({state:'hidden'})
  await button(flyout,'Close').click()
  await settle()
  await rail.reload()
  await check('Ready')
  await router.click()
  await create.waitFor()
  assert.equal(switches.length,1)
})
