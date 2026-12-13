import { useState } from 'react'
import {
  Aperture, ChevronDown, GripHorizontal, Layers, Magnet, Monitor, Moon, Settings2,
  Split, Star, Sun, X, RefreshCw,
} from 'lucide-react'
import type { Choice, Model, Preferences, Provider, Theme, ViewProps } from './types'

import { available, localLink, providers } from './live'
const names = { openai: 'OpenAI', openrouter: 'OpenRouter' }
const themes = [
  { value: 'system', label: 'System', icon: Monitor },
  { value: 'light', label: 'Light', icon: Sun },
  { value: 'dark', label: 'Dark', icon: Moon },
] as const

function modelFor(models: Model[], choice: Choice): Model {
  const found = models.find(model => model.id === choice.id)
  if (!found) throw new Error('Unknown preview model')
  return found
}

function optionsFor(models: Model[], provider: Provider, preferences: Preferences) {
  const favorite = (model: Model) => Number(preferences.favorites.includes(model.id))
  return models.filter(model => model.provider === provider).sort((a, b) => favorite(b) - favorite(a))
}

function previewLabel(provider: Provider, models: Model[], preferences: Preferences) {
  const choice = preferences.defaults[provider]
  return 'Simulate switching to ' + names[provider] + ' · ' + modelFor(models, choice).name + ' · ' + choice.effort
}

function Mark({ provider, small = false }: { provider: Provider; small?: boolean }) {
  const Icon = provider === 'openai' ? Aperture : Split
  return (
    <span className={'edge-mark' + (small ? ' edge-mark--small' : '')} data-provider={provider} aria-hidden="true">
      <Icon />
    </span>
  )
}

function effortLabel(raw: string) {
  if (raw === 'xhigh') return 'Extra high'
  return raw ? raw.charAt(0).toUpperCase() + raw.slice(1) : 'Automatic'
}

function nameFor(models: Model[], c: Choice) {
  return models.find(m => m.id === c.id)?.name || c.id || 'Model unavailable'
}

function Demo() {
  return <span className="edge-demo" title="Local simulation only. No real chats or credits are used.">Demo</span>
}

export function Rail({ state, models, dispatch, onGripDown }: ViewProps) {
  const { current, preferences, panel, live } = state
  const active = live ? live.chat?.provider : modelFor(models, current).provider
  const pending = panel === 'progress' ? live?.selected ?? modelFor(models, state.choice).provider : null
  const badge = pending ? 'Working' : !live?.ready ? 'Starting' : live.waiting ?? (live.chat ? 'Ready' : live.canIdentify ? 'Check' : 'No chat')
  return (
    <nav className="edge edge-rail" aria-label={live ? 'Codex Provider Switcher' : 'Codex Provider Switcher demo'}>
      <button type="button" className="edge-grip"
        title="Drag to move · Click to swap sides" aria-label="Drag to move the dock or activate to swap sides"
        onPointerDown={onGripDown}
        onClick={event => { if (event.detail === 0) dispatch({ type: 'flip' }) }}>
        <GripHorizontal size={21} aria-hidden="true" />
      </button>
      {providers.map(provider => {
        const selected = active === provider
        const label = selected
          ? 'Active · ' + names[provider] + ' · ' + nameFor(models, current) + ' · ' + effortLabel(current.effort)
          : live ? live.issue || 'Switch to ' + names[provider] + ' · ' + nameFor(models, preferences.defaults[provider])
            + ' · ' + effortLabel(preferences.defaults[provider].effort)
          : previewLabel(provider, models, preferences)
        const unavailable = selected || pending !== null || !!live && ((!!live.issue && !live.canIdentify) || !['closed', 'settings'].includes(panel))
        return (
          <button type="button" className="edge-provider" key={provider} data-provider={provider}
            data-pending={pending === provider} aria-label={label} title={label}
            aria-pressed={selected} aria-disabled={unavailable}
            onClick={() => { if (!unavailable) dispatch({ type: 'quick', provider }) }}>
            <Mark provider={provider} />
            <span>{names[provider]}</span>
          </button>
        )
      })}
      {live ? <span className="edge-demo live-badge" title={live.issue || 'Main Codex profile'}
        data-ready={!live.issue}>{badge}</span> : <Demo />}
      <button type="button" className="edge-tool" aria-label="Settings" title="Settings"
        aria-expanded={panel === 'settings'} disabled={pending !== null}
        onClick={() => dispatch({ type: panel === 'settings' ? 'close' : 'settings' })}>
        <Settings2 size={17} aria-hidden="true" />
      </button>
    </nav>
  )
}

interface ModelSelectProps {
  models: Model[]
  value: Choice
  label: string
  onChange: (choice: Choice) => void
  id?: string
}

function ModelSelect({ models, value, label, onChange, id }: ModelSelectProps) {
  return (
    <span className="edge-select">
      <select value={value.id} title={value.id} aria-label={label} id={id} onChange={event => {
        const model = models.find(item => item.id === event.target.value)
        if (!model) return
        const effort = model.efforts.includes(value.effort) ? value.effort : (model.defaultEffort ?? model.efforts[0] ?? '')
        onChange({ id: model.id, effort })
      }}>
        {!models.some(m => m.id === value.id) && <option value={value.id} disabled>Choose an available model</option>}
        {models.map(m => <option key={m.id} value={m.id}>{m.name}</option>)}
      </select>
      <ChevronDown size={14} aria-hidden="true" />
    </span>
  )
}

const demoTabs = [
  { id: 'models', name: 'Models', icon: Layers },
  { id: 'dock', name: 'Dock', icon: Settings2 },
] as const

function SettingsPanel({ state, models, dispatch }: ViewProps) {
  const { live } = state
  const tabs = live ? [demoTabs[0], { id: 'summary', name: 'Summary', icon: Layers } as const, demoTabs[1]] : demoTabs
  const [tab, setTab] = useState<'models' | 'summary' | 'dock'>('models')
  const [justSaved, setJustSaved] = useState(false)
  const { current, preferences } = state
  const summary = tab === 'summary'
  const choice = summary ? live!.summary! : state.choice
  const provider = summary ? 'openrouter' : live?.selected ?? modelFor(models, choice).provider
  const source = live ? live.chat?.provider : modelFor(models, current).provider
  const saved = summary ? preferences.summary! : preferences.defaults[provider]
  const destination = models.find(m => m.id === choice.id && m.provider === provider)
  const valid = available(models, provider, choice)
  const loading = !!live?.loading.includes(provider)
  const error = live?.errors[provider]
  const blocked = !!live && (!valid || (!!live.issue && !live.canIdentify) || source === provider || loading)
  const choices = optionsFor(models, provider, preferences)
  const isDefault = saved.id === choice.id && saved.effort === choice.effort
  const isCurrent = !summary && current.id === choice.id && current.effort === choice.effort
  const favorite = preferences.favorites.includes(choice.id)
  const starLabel = (favorite ? 'Remove from favorites' : 'Add to favorites') + ' · ' + nameFor(models, choice)
  const compaction = source === 'openrouter' && provider === 'openai'

  function choose(choice: Choice) {
    setJustSaved(false)
    dispatch({ type: summary ? 'summary' : 'choose', choice })
  }

  return (
    <section className="edge edge-panel" data-live={!!live} data-target={provider} aria-label="Settings">
      <header className="edge-header">
        <div className="edge-tabs" role="tablist" aria-label="Settings sections">
          {tabs.map(({ id, name, icon: Icon }) => (
            <button type="button" key={id} role="tab" id={'tab-' + id} aria-selected={tab === id}
              aria-controls="settings-content" tabIndex={tab === id ? 0 : -1}
              onClick={() => { setTab(id); setJustSaved(false) }}
              onKeyDown={event => {
                if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
                event.preventDefault()
                const i = tabs.findIndex(t => t.id === tab)
                const next = event.key === 'Home' ? 'models' : event.key === 'End' ? 'dock'
                  : tabs[(i + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length].id
                setJustSaved(false)
                setTab(next)
                event.currentTarget.ownerDocument.getElementById('tab-' + next)?.focus()
              }}>
              {!live && <Icon size={15} aria-hidden="true" />}{name}
            </button>
          ))}
        </div>
        {live ? tab !== 'dock' && <button className="edge-icon" aria-label="Refresh models" title="Refresh models"
          disabled={!!live.loading.length} onClick={() => dispatch({ type: 'refresh' })}>
          <RefreshCw size={14} className={live.loading.length ? 'live-spin' : ''} />
        </button> : <Demo />}
        <button type="button" className="edge-icon" title="Close" aria-label="Close"
          onClick={() => dispatch({ type: 'close' })}>
          <X size={16} aria-hidden="true" />
        </button>
      </header>
      <div id="settings-content" className="edge-pane" role="tabpanel" aria-labelledby={'tab-' + tab}>
        {tab !== 'dock' ? <>
          {summary ? <p className="live-summary">OpenRouter summarizes a temporary copy when you return to OpenAI.</p> :
          <div className="edge-providers" role="group" aria-label="Provider">
            {providers.map(id => (
              <button type="button" key={id} aria-pressed={id === provider} data-provider={id}
                onClick={() => {
                  if (id === provider) return
                  setJustSaved(false)
                  dispatch({ type: 'provider', provider: id })
                }}>
                <Mark provider={id} small />{names[id]}
              </button>
            ))}
          </div>}
          {loading || error || !choices.length ? <div className="live-loading" role="status">
            {loading ? 'Loading ' + names[provider] + ' models…' : error || 'No models available. Refresh to try again.'}
          </div> : <>
          <div className="edge-field">
            <div className="edge-label">
              <label htmlFor="destination-model">Model</label>
              {isCurrent && <small className="edge-active">Currently active</small>}
            </div>
            <div className="edge-choice">
              <ModelSelect id="destination-model" label="Model" value={choice}
                models={choices} onChange={choose} />
              {!summary && <button type="button" className="edge-icon edge-star" disabled={!destination} aria-label={starLabel} title={starLabel}
                aria-pressed={favorite} onClick={() => dispatch({ type: 'favorite', id: choice.id })}>
                <Star size={16} aria-hidden="true" />
              </button>}
            </div>
          </div>
          <div className="edge-field">
            <div className="edge-label" id="reasoning-label">Reasoning</div>
            {!destination?.efforts.length ? <div className="live-auto">{destination ? 'Automatic' : 'Choose a model first'}</div>
            : destination.efforts.length > 4 || destination.efforts.some(e => e.length > 8) ?
              <span className="edge-select live-effort">
                <select aria-label="Reasoning" value={choice.effort} onChange={e => choose({ id: choice.id, effort: e.target.value })}>
                  {!valid && <option value={choice.effort} disabled>Choose a level</option>}
                  {destination.efforts.map(e => <option key={e} value={e}>{effortLabel(e)}</option>)}
                </select>
                <ChevronDown size={14} aria-hidden="true" />
              </span>
            : <div className="edge-segments" role="group" aria-labelledby="reasoning-label">
              {destination.efforts.map(effort => (
                <button type="button" key={effort} aria-pressed={choice.effort === effort}
                  onClick={() => choose({ id: choice.id, effort })}>{effortLabel(effort)}</button>
              ))}
            </div>}
          </div>
          <div className="edge-default" role="status" aria-live="polite">
            <span>{state.sessionOnly ? 'Session default' : justSaved && isDefault ? 'Default saved' : 'Default'}</span>
            <strong title={saved.id}>{nameFor(models, saved)} · {effortLabel(saved.effort)}</strong>
          </div>
          <div className="edge-hint">
            {live ? !valid ? 'Choose an available model and reasoning level.'
              : summary ? 'Summary requests use OpenRouter credits.'
              : source === provider ? 'Change the active model in Codex.'
              : blocked ? live.issue
              : <>{compaction ? 'A copy is summarized before switching.' : 'The original chat stays in Codex.'}
                  <button type="button" className="live-use-link" onClick={() => dispatch({ type: 'useLink' })}>Use a copied chat link</button>
                </>
              : compaction ? 'Returning to OpenAI simulates compaction.'
              : isCurrent ? 'This model and reasoning level are in use.'
              : 'Switch now leaves your default unchanged.'}
          </div>
          <footer className="edge-actions">
            {summary ? <button className={isDefault ? 'edge-save' : 'edge-primary'} disabled={isDefault || !valid} style={{ gridColumn: '1 / -1' }}
              onClick={() => { dispatch({ type: 'saveSummary' }); setJustSaved(true) }}>
              {isDefault ? 'Current summary default' : 'Save summary default'}
            </button> : <>
            <button type="button" className="edge-save" disabled={isDefault || !valid}
              title={isDefault ? 'Already the default for ' + names[provider] : 'Save for future ' + names[provider] + ' switches'}
              onClick={() => { dispatch({ type: 'saveDefault' }); setJustSaved(true) }}>
              Save as default
            </button>
            <button type="button" className="edge-primary" disabled={isCurrent || blocked}
              title={isCurrent ? 'Already active' : (live ? 'Switch to ' : 'Simulate switching to ') + nameFor(models, choice)}
              onClick={() => dispatch({ type: 'switch' })}>Switch now</button>
            </>}
          </footer>
          </>}
        </> : <>
          <div className="edge-label" id="theme-label">Appearance</div>
          <div className="edge-themes" role="group" aria-labelledby="theme-label">
            {themes.map(({ value, label, icon: Icon }) => (
              <button type="button" key={value} aria-pressed={preferences.theme === value}
                onClick={() => dispatch({ type: 'appearance', theme: value, snap: preferences.snap })}>
                <span className="edge-swatch" data-scheme={value} aria-hidden="true"><i /><i /><i /></span>
                <span><Icon size={14} aria-hidden="true" />{label}</span>
              </button>
            ))}
          </div>
          <label className="edge-magnet">
            <Magnet size={16} aria-hidden="true" />Snap to screen edges
            <input role="switch" type="checkbox" checked={preferences.snap}
              onChange={e => dispatch({ type: 'appearance', theme: preferences.theme, snap: e.target.checked })} />
          </label>
          {live && preferences.oneClick?.length ? <button className="live-revoke edge-save"
            onClick={() => dispatch({ type: 'resetApprovals' })}>Ask before every switch</button> :
          <div className="edge-grip-help">
            <GripHorizontal size={19} aria-hidden="true" />
            <span>Drag the grip to move the dock. Click it to swap sides.</span>
          </div>}
          <p className="edge-autosave">{state.sessionOnly ? 'Changes last for this session only.' : 'Dock preferences save automatically.'}</p>
        </>}
      </div>
    </section>
  )
}

function Status({ state, models }: ViewProps) {
  const pending = state.panel === 'progress'
  const model = state.live
    ? { provider: state.live.selected, name: nameFor(models, state.choice) }
    : modelFor(models, pending ? state.choice : state.current)
  const percent = Math.max(0, Math.min(100, state.progress))
  return (
    <section className="edge edge-status" data-live={!!state.live} data-target={model.provider} role="status" aria-live="polite">
      <div className="edge-row">
        <Mark provider={model.provider} />
        <span className="edge-copy">
          <strong>{model.name}</strong>
          <small>{state.message}</small>
        </span>
        {!state.live && <Demo />}
      </div>
      {pending && state.live ? <div className="edge-track live-track" role="progressbar" aria-label="Switching provider"><span /></div>
      : pending &&
        <div className="edge-track" role="progressbar" aria-label="Simulated switch" aria-valuenow={percent}>
          <span style={{ width: percent + '%' }} />
        </div>
      }
    </section>
  )
}

export function Flyout(props: ViewProps) {
  switch (props.state.panel) {
    case 'link': return <LinkRecovery {...props} />
    case 'confirm':
    case 'notice': return <Decision {...props} />
    case 'settings': return <SettingsPanel {...props} />
    case 'progress':
    case 'complete': return <Status {...props} />
    case 'closed': return null
  }
}

function Decision({ state, models, dispatch }: ViewProps) {
  const [remember, setRemember] = useState(false)
  const { selected, noticeTitle } = state.live!
  const confirm = state.panel === 'confirm'
  const summary = state.preferences.summary!
  const close = () => dispatch({ type: 'close' })
  return (
    <section className="edge edge-panel live-decision" data-notice={!confirm} data-target={selected} role="dialog" aria-labelledby="decision">
      <header className="edge-header">
        <Mark provider={selected} small />
        <h2 id="decision">{confirm ? 'Switch to ' + names[selected] : noticeTitle}</h2>
        <button className="edge-icon" aria-label="Close" onClick={close}><X size={16} /></button>
      </header>
      <div className="edge-pane">
        {confirm ? <>
          <div className="live-target">
            <strong title={state.choice.id}>{nameFor(models, state.choice)}</strong>
            <small>{effortLabel(state.choice.effort)} reasoning · New branch</small>
          </div>
          <p>{selected === 'openrouter'
            ? 'The new branch carries this chat’s history. Future prompts and context go to OpenRouter and its model provider and may use paid credits.'
            : 'OpenRouter will summarize a temporary copy using ' + nameFor(models, summary) + '. This can use credits and leave details out of GPT’s working context.'}</p>
          {state.live!.identified ? <div className="live-verified">
            <div className="live-source" title={state.live!.sourceTitle}>
              <span>Source</span><strong>{state.live!.sourceTitle || names[state.live!.chat!.provider]}</strong>
            </div>
            <code>{state.live!.chat!.id}</code>
          </div> : <>
          <p>The original chat stays in Codex.</p>
          <label className="live-remember">
            <input type="checkbox" checked={remember} onChange={e => setRemember(e.target.checked)} />
            Remember for this direction
          </label></>}
          <footer className="edge-actions">
            <button className="edge-save" onClick={close}>Cancel</button>
            <button className="edge-primary" onClick={() => dispatch({ type: 'confirm', remember, revision: state.live!.revision })}>Create branch</button>
          </footer>
        </> : <>
          <p role="alert">{state.message}</p>
          <button className="edge-primary" onClick={close}>Dismiss</button>
        </>}
      </div>
    </section>
  )
}

function LinkRecovery({ state, dispatch }: ViewProps) {
  const [input, setInput] = useState('')
  const link = localLink(input)
  const expected = state.live!.chat?.id
  const mismatch = !!link && !!expected && link !== 'codex://threads/' + expected
  const close = () => dispatch({ type: 'close' })
  return (
    <section className="edge edge-panel live-decision live-recovery" data-target={state.live!.selected}
      role="dialog" aria-labelledby="paste-heading">
      <header className="edge-header">
        <Mark provider={state.live!.selected} small />
        <h2 id="paste-heading">Paste chat link</h2>
        <button className="edge-icon" aria-label="Close" onClick={close}><X size={16} /></button>
      </header>
      <form className="edge-pane" onSubmit={e => {
        e.preventDefault()
        if (link && !mismatch) dispatch({ type: 'verifyLink', link, revision: state.live!.revision })
      }}>
        <p role="status">{state.message}</p>
        <p>In the same Codex chat, open <b>… → Copy → Copy deeplink</b>. Paste the link below.</p>
        <label htmlFor="chat-link">Chat link</label>
        <input id="chat-link" value={input} placeholder="codex://threads/…" maxLength={70} spellCheck={false}
          autoComplete="off" autoCapitalize="off" onChange={event => setInput(event.target.value)}
          aria-invalid={!!input && (!link || mismatch)} aria-describedby="link-hint" />
        <small id="link-hint">{mismatch ? 'That link points to a different chat.'
          : input && !link ? 'Use the full local link from Copy deeplink.'
          : 'You’ll review the chat before switching.'}</small>
        <footer className="edge-actions">
          <button type="button" className="edge-save" onClick={close}>Cancel</button>
          <button type="submit" className="edge-primary" disabled={!link || mismatch}>Verify link</button>
        </footer>
      </form>
    </section>
  )
}
