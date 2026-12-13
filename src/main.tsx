import { useEffect, useReducer, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { emitTo } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { initialState, reduceDock } from './state'
import { initialLive, liveKey, loadLivePreferences, providers, readLivePreferences, reduceLive, switchRequest } from './live'
import type { Result } from './live'
import { Rail, Flyout } from './Views'
import type { Action, DockState, ViewProps } from './types'
import './styles.css'
import './live.css'
import { BrowserPreview } from './BrowserPreview'

const desktop = isTauri()
function diagnostic(message: string) {
  if (desktop) void invoke('preview_status', { message }).catch(() => {})
}
const settingsKey = 'cps-demo-preferences'
function readPreferences() {
  try { return JSON.parse(localStorage.getItem(settingsKey) ?? 'null') }
  catch { return undefined }
}

function report(error: unknown) {
  console.error('Codex Provider Switcher', error)
  diagnostic(String(error))
  if (desktop) {
    const alert = document.getElementById('connection-warning')
    if (alert) {
      alert.textContent = 'Dock offline'
      alert.title = String(error)
      alert.hidden = false
    }
  }
}

function useEscape(send: (action: Action) => void) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.defaultPrevented) send({ type: 'close' })
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [send])
}

// Keep capture through pointerup. Starting a native drag after the first move
// can miss the whole gesture when the user releases the mouse quickly.
function grip(flip: () => void): ViewProps['onGripDown'] {
  return e => {
    if (!e.isPrimary || e.button !== 0) return
    const node: HTMLElement = e.currentTarget
    const { pointerId, clientX, clientY, screenX, screenY } = e
    let moved = false
    let frame = 0
    const move = () => {
      frame = 0
      void invoke('drag_rail', { offsetX: clientX, offsetY: clientY }).catch(report)
    }
    const displaced = (p: PointerEvent) => Math.hypot(p.screenX - screenX, p.screenY - screenY) >= 4
    const events = new AbortController()
    const { signal } = events
    const finish = () => {
      cancelAnimationFrame(frame)
      events.abort()
      if (node.hasPointerCapture(pointerId)) node.releasePointerCapture(pointerId)
    }
    node.setPointerCapture(pointerId)
    node.addEventListener('pointermove', p => {
      if (p.pointerId !== pointerId) return
      moved ||= displaced(p)
      if (moved && !frame) frame = requestAnimationFrame(move)
    }, { signal })
    node.addEventListener('pointerup', p => {
      if (p.pointerId !== pointerId) return
      finish()
      if (moved || displaced(p)) move()
      else flip()
    }, { signal })
    node.addEventListener('pointercancel', finish, { signal })
    node.addEventListener('lostpointercapture', finish, { signal })
  }
}

// The flyout is a view of the rail's state. It never advances timers or writes preferences.
function sendToRail(action: Action) {
  emitTo('rail', 'dock-action', action).catch(report)
}
function DetailWindow() {
  const [state, setState] = useState(initialLive())
  useEscape(sendToRail)
  useEffect(() => {
    let first = true
    const listener = getCurrentWindow().listen<DockState>('dock-state', event => {
      if (first) { diagnostic('Received initial dock state'); first = false }
      setState(event.payload)
    })
    listener.then(() => emitTo('rail', 'dock-ready')).catch(report)
    return () => { void listener.then(stop => stop()) }
  }, [])
  return (
    <main className="view-root" data-theme={state.preferences.theme}>
      <Flyout state={state} models={state.live!.catalog} dispatch={sendToRail} onGripDown={() => {}} />
    </main>
  )
}

function DemoController() {
  const [state, dispatch] = useReducer(reduceDock, undefined, () => initialState(readPreferences()))
  useEscape(dispatch)
  useEffect(() => {
    try {
      localStorage.setItem(settingsKey, JSON.stringify(state.preferences))
      dispatch({ type: 'storage', sessionOnly: false })
    } catch {
      dispatch({ type: 'storage', sessionOnly: true })
    }
  }, [state.preferences])
  useEffect(() => {
    if (state.panel !== 'progress' && state.panel !== 'complete') return
    const id = setTimeout(() => dispatch({ type: 'tick' }), state.panel === 'progress' ? 450 : 1650)
    return () => clearTimeout(id)
  }, [state.panel, state.progress])

  return <BrowserPreview state={state} dispatch={dispatch} />
}

async function engine(request: Record<string, unknown>): Promise<Result> {
  try {
    const result = await invoke<Result>('engine', { request })
    if (typeof result?.ok === 'boolean') return result
  } catch { /* An uncertain outcome must never cause a retry. */ }
  return { ok: false, error: request.action === 'switch'
    ? 'No confirmed result. Check Codex for a new branch before retrying.'
    : 'Cannot reach the switching engine. Check the dock installation.' }
}

type Mode = 'present' | 'settle' | 'flip' | 'reset' | 'show' | 'track'
function Controller() {
  const [state, dispatch] = useReducer(reduceLive, undefined, initialLive)
  const live = state.live!
  const switching = useRef(false)
  const latest = useRef(state)
  latest.current = state
  const [ready, setReady] = useState(false)
  useEscape(dispatch)

  useEffect(() => {
    let saved
    try { saved = loadLivePreferences(localStorage) } catch { /* Fall back to the native import. */ }
    if (saved) dispatch({ type: 'init', preferences: saved })
    else void engine({ action: 'preferences' }).then(r => dispatch({ type: 'init',
      preferences: r.ok ? readLivePreferences(undefined, r.preferences) : undefined, error: r.error }))
  }, [])
  useEffect(() => {
    if (!live.ready) return
    try {
      localStorage.setItem(liveKey, JSON.stringify(state.preferences))
      dispatch({ type: 'storage', sessionOnly: false })
    } catch { dispatch({ type: 'storage', sessionOnly: true }) }
  }, [live.ready, state.preferences])
  useEffect(() => {
    if (!live.refresh) return
    for (const provider of providers) {
      void engine({ action: 'catalog', provider }).then(result => dispatch({ type: 'catalog', provider, result }))
    }
  }, [live.refresh])
  // Poll sequentially. A dismissal revokes outstanding lookups in the reducer
  // even when a result gets queued before this effect has been cleaned up.
  const [wake, setWake] = useState(0)
  const canPoll = live.ready && ready && !['confirm', 'progress', 'link'].includes(state.panel)
  useEffect(() => {
    if (!canPoll) return
    let cancelled = false
    let timer = 0
    async function check() {
      const result = await engine({ action: 'status' })
      if (cancelled) return
      dispatch({ type: 'status', result, revision: live.revision })
      timer = window.setTimeout(check, 2600)
    }
    void check()
    return () => { cancelled = true; clearTimeout(timer) }
  }, [canPoll, wake, live.revision])
  useEffect(() => {
    if (state.panel !== 'progress' || switching.current) return
    switching.current = true
    void engine(switchRequest(state)).then(result => {
      switching.current = false
      dispatch({ type: 'finished', result })
    })
  }, [state.panel])
  useEffect(() => {
    if (state.panel !== 'complete') return
    const id = setTimeout(() => dispatch({ type: 'done' }), 2100)
    return () => clearTimeout(id)
  }, [state.panel])

  function publish() {
    return emitTo('flyout', 'dock-state', latest.current).catch(report)
  }
  function arrange(mode: Mode) {
    const { panel, preferences } = latest.current
    return invoke<boolean>('arrange', { mode, panel, snap: preferences.snap })
      .then(right => dispatch({ type: 'side', right })).catch(report)
  }
  function send(action: Action) {
    if (action.type === 'flip') void arrange('flip')
    else dispatch(action)
  }

  useEffect(() => {
    let settle = 0
    let frame = 0
    const rail = getCurrentWindow()
    const listeners = Promise.all([
      rail.listen<string>('engine-progress', e => dispatch({ type: 'progress', message: e.payload })),
      rail.listen<Action>('dock-action', e => send(e.payload)),
      rail.listen('dock-ready', publish),
      rail.listen<string>('dock-control', e => {
        switch (e.payload) {
          case 'close': dispatch({ type: 'close' }); break
          case 'settings': void arrange('show'); dispatch({ type: 'settings' }); break
          case 'show': setWake(v => v + 1); void arrange('show'); break
          case 'reset': void arrange(e.payload); break
          case 'moved':
            if (!frame && latest.current.panel !== 'closed') {
              frame = requestAnimationFrame(() => { frame = 0; void arrange('track') })
            }
            clearTimeout(settle)
            settle = window.setTimeout(() => void arrange('settle'), 210)
            break
        }
      }),
    ])
    listeners.then(() => {
      diagnostic('Dock event listeners ready')
      setReady(true)
    }).catch(report)
    return () => {
      clearTimeout(settle)
      cancelAnimationFrame(frame)
      void listeners.then(stops => stops.forEach(stop => stop()))
    }
  }, [])
  useEffect(() => {
    if (ready) void publish()
  }, [ready, state])
  useEffect(() => {
    if (ready) void arrange('present')
  }, [ready, state.panel, state.preferences.snap])

  return (
    <main className="view-root" data-theme={state.preferences.theme}>
      <Rail state={state} models={state.live!.catalog} dispatch={send} onGripDown={grip(() => send({ type: 'flip' }))} />
    </main>
  )
}
const detail = desktop && getCurrentWindow().label === 'flyout'
diagnostic('React entry ready')
createRoot(document.getElementById('root')!).render(!desktop ? <DemoController /> : detail ? <DetailWindow /> : <Controller />)
