import type { Action, Choice, DockState, Model, Preferences, Provider } from './types.ts'

export const providers: Provider[] = ['openai', 'openrouter']
export const other = (p: Provider): Provider => p === 'openai' ? 'openrouter' : 'openai'
const empty = { id: '', effort: '' }
export const liveKey = 'cps-live-preferences-1'

// The dock saves validated settings under liveKey after initialization.
// Only import from a single, unambiguous earlier installation.
export function loadLivePreferences(storage: Pick<Storage, 'getItem' | 'length' | 'key'>) {
  let raw = storage.getItem(liveKey)
  if (raw === null) {
    let previous: string | undefined
    for (let i = 0; i < storage.length; i++) {
      const key = storage.key(i)
      if (!key || !/^cps-v[1-9]\d*-live-preferences-1$/.test(key)) continue
      if (previous) return
      previous = key
    }
    if (previous) raw = storage.getItem(previous)
  }
  if (raw !== null) return readLivePreferences(JSON.parse(raw))
}

export interface Result {
  ok: boolean
  error?: string
  id?: string
  provider?: Provider
  model?: string
  effort?: string
  busy?: boolean
  draft?: boolean
  opened?: boolean
  linkRequired?: boolean
  manual?: boolean
  sourceTitle?: string
  canIdentify?: boolean
  preferences?: Record<string, unknown>
  models?: Omit<Model, 'provider'>[]
}

function validId(id: unknown, p: Provider): id is string {
  return typeof id === 'string' && id.length > 0 && id.length <= 400 && id.includes('/') === (p === 'openrouter')
}

function choice(value: unknown, p: Provider) {
  const c = value as Choice | undefined
  return c && validId(c.id, p) && typeof c.effort === 'string' && c.effort.length <= 40
    ? { id: c.id, effort: c.effort } : undefined
}

// Preferences are the only persisted data. Never store a thread ID, chat title or switch request.
export function readLivePreferences(saved?: Partial<Preferences>, imported?: Record<string, unknown>): Preferences | undefined {
  const read = (key: string, p: Provider) => choice({ id: imported?.[key], effort: imported?.[key + '_effort'] }, p)
  const openai = choice(saved?.defaults?.openai, 'openai') ?? read('gpt', 'openai')
  const openrouter = choice(saved?.defaults?.openrouter, 'openrouter') ?? read('router', 'openrouter')
  const summary = choice(saved?.summary, 'openrouter') ?? read('compact', 'openrouter')
  if (!openai || !openrouter || !summary) return
  const fav = saved?.favorites ?? imported?.favorites
  return {
    defaults: { openai, openrouter }, summary,
    oneClick: providers.filter(p => Array.isArray(saved?.oneClick) && saved.oneClick.includes(p)),
    favorites: Array.isArray(fav) ? [...new Set(fav.filter(id => typeof id === 'string')
      .map(id => id.replace(/^(openrouter|openai)\|/, '')))] : [],
    theme: saved?.theme === 'dark' || saved?.theme === 'light' ? saved.theme : 'system',
    snap: typeof saved?.snap === 'boolean' ? saved.snap : true,
  }
}

export function initialLive(): DockState {
  return {
    current: empty, choice: empty, branch: 0, drafts: {}, sessionOnly: false, panel: 'closed',
    progress: 0, message: '', opensRight: false,
    preferences: { defaults: { openai: empty, openrouter: empty }, favorites: [], theme: 'system', snap: true },
    live: { ready: false, revision: 0, selected: 'openrouter', issue: 'Connecting to the switcher…',
      catalog: [], loading: [], errors: {}, refresh: 0 },
  }
}

export function available(models: Model[], p: Provider, c: Choice) {
  const model = models.find(m => m.id === c.id && m.provider === p)
  return !!model && (model.efforts.length ? model.efforts.includes(c.effort) : c.effort === '')
}

export function localLink(raw: string): string | undefined {
  const match = /^codex:\/\/threads\/([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})\/?$/i.exec(raw.trim())
  if (match) return 'codex://threads/' + match[1].toLowerCase()
}

export function switchRequest(s: DockState) {
  const { chat, selected } = s.live!
  const compact = s.preferences.summary!
  const manual = s.live!.manualLink ? { manualLink: s.live!.manualLink } : {}
  if (!chat) return { action: 'identify', ...manual }
  return { action: 'switch', id: chat.id, source: chat.provider, target: selected, ...manual,
    ...(s.live!.identified ? { identified: true } : {}),
    model: s.choice.id, effort: s.choice.effort, compactModel: compact.id, compactEffort: compact.effort }
}

type Event = Action
  | { type: 'init'; preferences?: Preferences; error?: string }
  | { type: 'side'; right: boolean }
  | { type: 'storage'; sessionOnly: boolean }
  | { type: 'status'; result: Result; revision: number }
  | { type: 'finished'; result: Result }
  | { type: 'catalog'; provider: Provider; result: Result }
  | { type: 'progress'; message: string }
  | { type: 'done' }

export function reduceLive(s: DockState, event: Event): DockState {
  const l = s.live!
  const prefs = s.preferences
  const { chat, selected, catalog } = l
  const target = chat ? other(chat.provider) : 'openrouter'
  const clean = { ...l, identified: false, manualLink: undefined, sourceTitle: undefined }
  const reset = { ...s, drafts: {}, choice: prefs.defaults[target], message: '',
    live: { ...clean, selected: target, summary: prefs.summary, remember: false } }
  // Cancel, Escape, tray dismissal and opening Settings during review all
  // release the source immediately. The next click needs a fresh status.
  const dismiss = (): DockState => ({
    ...reset, panel: 'closed', current: empty,
    live: { ...reset.live, revision: l.revision + 1, chat: undefined, canIdentify: false,
      waiting: 'Checking', issue: 'Checking the active chat…' },
  })
  const notice = (message: string, noticeTitle: string): DockState =>
    ({ ...s, panel: 'notice', message, live: { ...clean, noticeTitle } })
  const save = (patch: Partial<Preferences>) => ({ ...s, preferences: { ...prefs, ...patch } })

  switch (event.type) {
    case 'side': return event.right === s.opensRight ? s : { ...s, opensRight: event.right }
    case 'storage': return event.sessionOnly === s.sessionOnly ? s : { ...s, sessionOnly: event.sessionOnly }
    case 'init':
      if (!event.preferences) return { ...s, live: { ...l, issue: event.error || 'Could not load preferences. Restart the dock.' } }
      return { ...s, preferences: event.preferences, choice: event.preferences.defaults.openrouter,
        live: { ...l, ready: true, issue: 'Finding the active chat…', summary: event.preferences.summary } }
    case 'catalog': {
      const { provider, result } = event
      const rows = result.ok && Array.isArray(result.models) ? result.models.filter(m =>
        validId(m.id, provider) && typeof m.name === 'string' && Array.isArray(m.efforts)
        && m.efforts.every(level => typeof level === 'string')).map(m => ({ ...m, provider })) : []
      return { ...s, live: { ...l, loading: l.loading.filter(p => p !== provider),
        errors: { ...l.errors, [provider]: rows.length ? '' : result.error || 'No models available. Refresh to try again.' },
        catalog: [...catalog.filter(m => m.provider !== provider), ...rows] } }
    }
    case 'progress':
      return s.panel === 'progress' ? { ...s, message: event.message } : s
    case 'finished': {
      if (s.panel !== 'progress') return s
      const r = event.result
      if (!r.ok && r.linkRequired && !l.manualLink) {
        return { ...s, panel: 'link', message: r.error || 'Automatic link capture failed.',
          live: { ...clean, remember: false } }
      }
      if (!chat) {
        if (l.manualLink && (!r.ok || !r.manual || !r.id || 'codex://threads/' + r.id !== l.manualLink
            || !r.sourceTitle)) {
          return notice(r.error || 'The link could not be verified.', 'Chat check failed')
        }
        if (!l.canIdentify || !r.ok || !r.id || !r.provider || !providers.includes(r.provider)
            || r.busy !== false || r.draft !== false) {
          return notice(r.error || 'Select a saved, idle chat and try again.', 'Chat check failed')
        }
        const checked = { ...s, current: { id: r.model || '', effort: r.effort || '' },
          live: { ...l, canIdentify: false, identified: true, issue: '', sourceTitle: l.manualLink ? r.sourceTitle : undefined,
            chat: { id: r.id, provider: r.provider, busy: false, draft: false } } }
        if (r.provider === selected) {
          const label = selected === 'openai' ? 'OpenAI' : 'OpenRouter'
          return { ...checked, panel: 'notice', live: { ...checked.live, manualLink: undefined, sourceTitle: undefined, noticeTitle: 'Already on ' + label },
            message: 'This chat already uses ' + label + '. Change the active model in Codex.' }
        }
        // A non-unique title always requires explicit review, even in one-click mode.
        return { ...checked, panel: 'confirm', message: 'Checking the selected chat…' }
      }
      if (!r.ok || !r.id || r.id === chat.id || r.provider !== selected || r.model !== s.choice.id
          || (s.choice.effort && r.effort !== s.choice.effort)) {
        return notice(r.error || 'Check Codex for a new branch before retrying.', 'Switch incomplete')
      }
      const updated = l.remember ? save({ oneClick: [...new Set([...(prefs.oneClick ?? []), selected])] }) : s
      if (!r.opened) return { ...notice('The new chat passed the history check. Open it from the Codex sidebar.', 'Branch ready'),
        preferences: updated.preferences }
      // A successful deep-link dispatch does not prove which window Codex actually opened.
      // Keep the rail neutral until a fresh foreground observation identifies the chat.
      return { ...updated, panel: 'complete', message: 'History verified · Opening branch',
        live: { ...clean, chat: undefined, issue: 'Opening the verified branch…' } }
    }
    case 'status': {
      if (!l.ready || event.revision !== l.revision || ['progress', 'confirm', 'link'].includes(s.panel)) return s
      const r = event.result
      const next = r.ok && r.provider && providers.includes(r.provider) && r.id
        && typeof r.busy === 'boolean' && typeof r.draft === 'boolean'
        ? { id: r.id, provider: r.provider, busy: r.busy, draft: r.draft } : undefined
      const waiting = r.busy ? 'Busy' : r.draft ? 'Draft' : undefined
      const canIdentify = !next && !r.ok && r.canIdentify === true && r.busy === false && r.draft === false
      const issue = waiting === 'Busy' ? 'Wait for the current response to finish.'
        : waiting === 'Draft' ? 'Send or clear drafts before switching.'
        : canIdentify ? 'Select a provider to verify the chat link.'
        : !next ? r.error || 'Select a saved chat in the main profile.' : ''
      const current = next ? { id: r.model || '', effort: r.effort || '' } : empty
      if (!l.identified && l.waiting === waiting && l.canIdentify === canIdentify && issue === l.issue && next?.id === chat?.id && next?.provider === chat?.provider
        && current.id === s.current.id && current.effort === s.current.effort) return s
      if (s.panel === 'settings' && chat && next && (next.id !== chat.id || next.provider !== chat.provider)) {
        return { ...reset, panel: 'closed', current, live: { ...reset.live, chat: next, issue, canIdentify, identified: false, waiting } }
      }
      return { ...s, current, live: { ...clean, chat: next, issue, canIdentify, waiting } }
    }
  }

  if (s.panel === 'progress') return s
  switch (event.type) {
    case 'done': return s.panel === 'complete' ? { ...reset, panel: 'closed' } : s
    case 'close':
      if (s.panel === 'closed') return s
      return l.ready ? dismiss() : { ...reset, panel: 'closed' }
    case 'settings': {
      if (!l.ready) return notice(l.issue, 'Dock unavailable')
      if (s.panel === 'settings') return s
      const base = s.panel === 'closed' ? reset : dismiss()
      return { ...base, panel: 'settings', live: { ...base.live!, ...(catalog.length || l.loading.length
        ? {} : { refresh: l.refresh + 1, loading: providers, errors: {} }) } }
    }
    case 'refresh':
      return s.panel === 'settings' && !l.loading.length
        ? { ...s, live: { ...l, refresh: l.refresh + 1, loading: providers, errors: {} } } : s
    case 'quick':
    case 'switch': {
      const quick = event.type === 'quick'
      if (!l.ready || (!l.canIdentify && (!chat || l.issue)) || !['closed', 'settings'].includes(s.panel)) return s
      const destination = quick ? event.provider : selected
      if (!providers.includes(destination) || destination === chat?.provider) return s
      if (!quick && (s.panel !== 'settings' || !available(catalog, destination, s.choice))) return s
      const chosen = quick ? prefs.defaults[destination] : s.choice
      const go = l.canIdentify || (!l.identified && prefs.oneClick?.includes(destination))
      return { ...reset, choice: chosen, panel: go ? 'progress' : 'confirm', message: 'Checking the selected chat…',
        live: { ...reset.live, selected: destination } }
    }
    case 'useLink':
      if (s.panel !== 'settings' || (!l.canIdentify && (!chat || l.issue))
          || selected === chat?.provider || !available(catalog, selected, s.choice)) return s
      return { ...s, live: { ...clean, remember: false }, panel: 'link',
        message: 'Choose the exact chat to switch to ' + (selected === 'openai' ? 'OpenAI.' : 'OpenRouter.') }
    case 'verifyLink': {
      if (s.panel !== 'link' || event.revision !== l.revision || typeof event.link !== 'string') return s
      const link = localLink(event.link)
      if (!link || chat && link !== 'codex://threads/' + chat.id) {
        return { ...s, message: 'The link must match the chat you selected. Copy it again.' }
      }
      return { ...s, panel: 'progress', message: 'Checking the saved chat…',
        live: { ...clean, chat: undefined, canIdentify: true, identified: false, remember: false, manualLink: link } }
    }
    case 'confirm':
      if (s.panel !== 'confirm' || event.revision !== l.revision || !chat || l.issue || selected !== target) return s
      return { ...s, panel: 'progress', live: { ...l, remember: !l.identified && event.remember === true } }
  }
  if (s.panel !== 'settings') return s
  switch (event.type) {
    case 'provider': {
      const p = event.provider
      if (!providers.includes(p)) return s
      return { ...s, choice: s.drafts[p] ?? prefs.defaults[p], live: { ...l, selected: p } }
    }
    case 'choose': return available(catalog, selected, event.choice)
      ? { ...s, choice: event.choice, drafts: { ...s.drafts, [selected]: event.choice } } : s
    case 'summary': return available(catalog, 'openrouter', event.choice)
      ? { ...s, live: { ...l, summary: event.choice } } : s
    case 'saveDefault': return available(catalog, selected, s.choice)
      ? save({ defaults: { ...prefs.defaults, [selected]: s.choice } }) : s
    case 'saveSummary': return l.summary && available(catalog, 'openrouter', l.summary) ? save({ summary: l.summary }) : s
    case 'resetApprovals': return save({ oneClick: [] })
    case 'favorite': {
      if (event.id !== s.choice.id || !catalog.some(m => m.id === event.id)) return s
      const ids = prefs.favorites
      return save({ favorites: ids.includes(event.id) ? ids.filter(id => id !== event.id) : [...ids, event.id] })
    }
    case 'appearance': return ['system', 'dark', 'light'].includes(event.theme) && typeof event.snap === 'boolean'
      ? save({ theme: event.theme, snap: event.snap }) : s
    default: return s
  }
}
