import { useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { PointerEvent } from 'react'
import { Aperture, ArrowRightLeft, GripHorizontal, PictureInPicture2, Settings2, Split } from 'lucide-react'
import { Rail, Flyout } from './Views'
import { models } from './state'
import type { Action, DockState } from './types'
import './browser.css'

interface Props {
  state: DockState
  dispatch: (action: Action | { type: 'side'; right: boolean }) => void
}

interface Point { x: number; y: number }
interface Drag { id: number; start: Point; origin: Point; moved: boolean }

const positionKey = 'cps-browser-position'
const railWidth = 90
const railHeight = 229
const gap = 14
const viewport = () => ({ w: window.innerWidth, h: window.innerHeight })
const clamp = (n: number, max: number) => Math.max(0, Math.min(n, max))

const pip = (window as Window & {
  documentPictureInPicture?: {
    requestWindow: (options: { width: number; height: number }) => Promise<Window>
  }
}).documentPictureInPicture

// Store a fraction of the available travel so either edge stays attached on resize.
function savedPosition(): Point {
  try {
    const p = JSON.parse(localStorage.getItem(positionKey) ?? 'null')
    if (Number.isFinite(p?.x) && Number.isFinite(p?.y)) return { x: clamp(p.x, 1), y: clamp(p.y, 1) }
  } catch { /* Local storage may be unavailable for an offline file. */ }
  return { x: 1, y: 0.5 }
}

function fraction(value: number, max: number, snap: boolean) {
  if (!max) return 0
  const pos = clamp(value, max)
  if (snap && Math.min(pos, max - pos) <= 14) return pos < max / 2 ? 0 : 1
  return pos / max
}

export function BrowserPreview({ state, dispatch }: Props) {
  const [{ w, h }, resize] = useState(viewport)
  const [position, setPosition] = useState(savedPosition)
  const [floating, setFloating] = useState<Window | null>(null)
  const [floatError, setFloatError] = useState(false)
  const dragging = useRef<Drag | null>(null)
  const xMax = Math.max(0, w - railWidth - 20)
  const yMax = Math.max(0, h - railHeight - 26)
  const x = Math.round(position.x * xMax)
  const y = Math.round(position.y * yMax)
  const right = x < xMax / 2
  const status = state.panel === 'progress' || state.panel === 'complete'
  const open = state.panel !== 'closed'
  const panelWidth = Math.min(status ? 274 : 310, w - 20)
  const panelHeight = Math.min(status ? 88 : 370, h - 26)
  const narrow = Math.max(x, xMax - x) < panelWidth + gap
  const vertical = narrow && Math.max(y, yMax - y) >= panelHeight + gap
  const overlay = open && narrow && !vertical
  const panelX = narrow ? (w - panelWidth) / 2 : 10 + x + (right ? railWidth + gap : -panelWidth - gap)
  const panelY = vertical ? 13 + y + (y < yMax / 2 ? railHeight + gap : -panelHeight - gap)
    : overlay ? (h - panelHeight) / 2
    : 13 + clamp(y + (railHeight - panelHeight) / 2, h - panelHeight - 26)

  useLayoutEffect(() => {
    const onResize = () => resize(viewport())
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  }, [])
  useLayoutEffect(() => {
    if (state.opensRight !== right) dispatch({ type: 'side', right })
  }, [right, state.opensRight, dispatch])

  function commit(next: Point) {
    setPosition(next)
    try { localStorage.setItem(positionKey, JSON.stringify(next)) } catch { /* Session only. */ }
  }
  function send(action: Action) {
    if (action.type === 'flip') commit({ x: right ? 1 : 0, y: position.y })
    else dispatch(action)
  }
  function onGripDown(e: PointerEvent<HTMLElement>) {
    if (!e.isPrimary || e.button !== 0 || dragging.current) return
    e.currentTarget.setPointerCapture(e.pointerId)
    dragging.current = { id: e.pointerId, start: { x: e.clientX, y: e.clientY }, origin: position, moved: false }
  }
  function handleDrag(e: PointerEvent, end: boolean) {
    const drag = dragging.current
    if (!drag || drag.id !== e.pointerId) return
    const dx = e.clientX - drag.start.x
    const dy = e.clientY - drag.start.y
    if (Math.hypot(dx, dy) >= 4) drag.moved = true
    if (end) dragging.current = null
    if (!drag.moved) {
      if (end) send({ type: 'flip' })
      return
    }
    const snap = end && state.preferences.snap
    const next = {
      x: fraction(drag.origin.x * xMax + dx, xMax, snap),
      y: fraction(drag.origin.y * yMax + dy, yMax, snap),
    }
    if (end) commit(next)
    else setPosition(next)
  }
  function cancelDrag(e: PointerEvent) {
    if (dragging.current?.id !== e.pointerId) return
    setPosition(dragging.current.origin)
    dragging.current = null
  }

  const active = models.find(model => model.id === state.current.id)!
  const isGPT = active.provider === 'openai'
  const Icon = isGPT ? Aperture : Split
  const props = { state, models, dispatch: send, onGripDown }
  async function toggleFloat() {
    if (floating) { floating.close(); setFloating(null); return }
    if (!pip) return
    try {
      const target = await pip.requestWindow({ width: 454, height: 408 })
      target.document.title = 'Edge Dock · Preview'
      for (const style of document.querySelectorAll('style, link[rel="stylesheet"]')) {
        target.document.head.append(style.cloneNode(true))
      }
      target.addEventListener('pagehide', () => setFloating(null), { once: true })
      target.addEventListener('keydown', e => { if (e.key === 'Escape') dispatch({ type: 'close' }) })
      setFloating(target)
      setFloatError(false)
    } catch { setFloatError(true) }
  }
  const readoutY = h * (w <= 550 && h >= 620 ? 0.18 : 0.5)
  const covered = overlay || (Math.abs(x - xMax / 2) < Math.min(225, 75 + w * 0.18)
    && Math.abs(y + 13 + railHeight / 2 - readoutY) < 196)
    || (open && panelX < w / 2 + 170 && panelX + panelWidth > w / 2 - 170
      && panelY < readoutY + 65 && panelY + panelHeight > readoutY - 65)

  return (
    <main className="browser-preview" data-theme={state.preferences.theme}
      onPointerMove={e => handleDrag(e, false)} onPointerUp={e => handleDrag(e, true)}
      onPointerCancel={cancelDrag} onLostPointerCapture={cancelDrag}
      onPointerDown={e => { if (e.target === e.currentTarget && open) send({ type: 'close' }) }}>
      <header className="browser-brand">
        <ArrowRightLeft size={17} /> Codex Provider Switcher
        <span>Offline preview</span>
        {pip && <button className="float-control" type="button" onClick={toggleFloat}>
          <PictureInPicture2 size={15} />{floating ? 'Return dock' : 'Float dock'}
        </button>}
        {floatError && <small role="alert">Floating window unavailable in this browser.</small>}
      </header>
      <div className="browser-readout" data-provider={active.provider} data-covered={covered}
        role="status" aria-label="Simulated active model">
        <div><Icon size={20} /> {isGPT ? 'OpenAI' : 'OpenRouter'}</div>
        <strong>{active.name}</strong>
        <small>{state.current.effort} reasoning · {state.branch ? 'Branch ' + state.branch : 'Original chat'}</small>
      </div>
      <footer className="browser-help">
        <span><GripHorizontal size={17} /> Drag to move or click to swap sides</span>
        <span><Settings2 size={16} /> Choose a model or set a default</span>
      </footer>
      {!floating && <div className="browser-rail" style={{ left: 10 + x, top: 13 + y }}>
        <Rail {...props} />
      </div>}
      {floating && createPortal(
        <main className="floating-dock" data-theme={state.preferences.theme} data-left={right}>
          <Rail {...props} onGripDown={e => { if (e.button === 0) send({ type: 'flip' }) }} />
          {open ? <Flyout {...props} /> :
            <section className="floating-summary" data-provider={active.provider}>
              <Icon size={28} />
              <strong>{active.name}</strong>
              <span>{state.current.effort} reasoning · Demo</span>
              <p>Click a provider to switch. Drag the window title bar to move the dock.</p>
            </section>}
        </main>, floating.document.body)}
      {!floating && open && <>
        {overlay && <div className="browser-shade" onClick={() => send({ type: 'close' })} />}
        <div className="browser-panel" style={{ left: panelX, top: panelY, width: panelWidth }}>
          <Flyout {...props} />
        </div>
      </>}
    </main>
  )
}
