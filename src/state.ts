import type { Action, Choice, DockState, Model, Preferences, Provider } from './types.ts'

// Local examples from the Edge Dock design. The preview never queries a provider.
export const models: Model[] = [
  { id: 'astra', name: 'GPT-6.2 Astra', provider: 'openai', efforts: ['Low', 'Medium', 'High', 'Ultra'] },
  { id: 'sol', name: 'GPT-6.2 Sol', provider: 'openai', efforts: ['Low', 'Medium', 'High', 'Ultra'] },
  { id: 'kimi', name: 'Kimi K3.1 Pro', provider: 'openrouter', efforts: ['Low', 'Medium', 'High'] },
  { id: 'glm', name: 'GLM 5.4', provider: 'openrouter', efforts: ['Low', 'Medium', 'High'] },
  { id: 'gpt55', name: 'GPT-5.5', provider: 'openrouter', efforts: ['Low', 'Medium', 'High'] },
]

const steps = {
  openai: ['Checking chat', 'Summarizing a copy', 'Creating branch', 'Verifying history'],
  openrouter: ['Checking chat', 'Creating branch', 'Verifying history'],
} as const

function record(value: unknown): Record<string, unknown> {
  return value !== null && typeof value === 'object' ? value as Record<string, unknown> : {}
}

function choiceFor(provider: Provider, value: unknown): Choice | undefined {
  const raw = record(value)
  const model = models.find(m => m.id === raw.id && m.provider === provider)
  const effort = model?.efforts.find(level => level === raw.effort)
  if (model && effort) return { id: model.id, effort }
}

function preferencesFrom(value: unknown): Preferences {
  const raw = record(value)
  const defaults = record(raw.defaults)
  const favorites = Array.isArray(raw.favorites)
    ? raw.favorites.filter((id): id is string => models.some(model => model.id === id))
    : ['kimi', 'glm']
  return {
    defaults: {
      openai: choiceFor('openai', defaults.openai) ?? { id: 'astra', effort: 'Ultra' },
      openrouter: choiceFor('openrouter', defaults.openrouter) ?? { id: 'kimi', effort: 'High' },
    },
    favorites: [...new Set(favorites)],
    snap: typeof raw.snap === 'boolean' ? raw.snap : true,
    theme: raw.theme === 'light' || raw.theme === 'dark' ? raw.theme : 'system',
  }
}

export function initialState(saved?: unknown): DockState {
  const preferences = preferencesFrom(saved)
  return {
    preferences,
    current: preferences.defaults.openai,
    choice: preferences.defaults.openrouter,
    drafts: {},
    sessionOnly: false,
    panel: 'closed',
    branch: 0,
    progress: 0,
    message: '',
    opensRight: false,
  }
}

type DockAction = Action | { type: 'tick' } | { type: 'side'; right: boolean } | { type: 'storage'; sessionOnly: boolean }

export function reduceDock(state: DockState, action: DockAction): DockState {
  if (action.type === 'storage') return state.sessionOnly === action.sessionOnly ? state : { ...state, sessionOnly: action.sessionOnly }
  if (action.type === 'side') return state.opensRight === action.right ? state : { ...state, opensRight: action.right }
  if (action.type === 'flip') return { ...state, opensRight: !state.opensRight }

  const source = models.find(model => model.id === state.current.id)!.provider
  const target = source === 'openai' ? 'openrouter' : 'openai'
  const selected = models.find(model => model.id === state.choice.id)!.provider
  const { preferences, panel } = state
  const reset = { choice: preferences.defaults[target], drafts: {}, progress: 0, message: '' }

  // Keep the source active until the last simulated step commits the branch.
  if (panel === 'progress') {
    if (action.type !== 'tick') return state
    const labels = steps[target]
    const next = Math.round(state.progress * labels.length / 100) + 1
    const message = labels[next]
    if (message) return { ...state, progress: Math.round(next * 100 / labels.length), message }
    const branch = state.branch + 1
    const providerName = target === 'openai' ? 'OpenAI' : 'OpenRouter'
    return {
      ...state, panel: 'complete', current: state.choice, choice: preferences.defaults[source],
      branch, progress: 100, message: providerName + ' · Branch ' + branch + ' ready',
    }
  }

  switch (action.type) {
    case 'tick':
      return panel === 'complete' ? { ...state, ...reset, panel: 'closed' } : state
    case 'close':
      return { ...state, ...reset, panel: 'closed' }
    case 'settings':
      return panel === 'settings' ? state : { ...state, ...reset, panel: 'settings' }
    case 'provider': {
      if (panel !== 'settings' || (action.provider !== 'openai' && action.provider !== 'openrouter')) return state
      return { ...state, choice: state.drafts[action.provider] ?? preferences.defaults[action.provider] }
    }
    case 'saveDefault': {
      if (panel !== 'settings') return state
      const defaults = { ...preferences.defaults, [selected]: state.choice }
      return { ...state, preferences: { ...preferences, defaults } }
    }
    case 'appearance': {
      const { theme, snap } = action
      if (panel !== 'settings' || typeof snap !== 'boolean') return state
      if (theme !== 'system' && theme !== 'dark' && theme !== 'light') return state
      return { ...state, preferences: { ...preferences, theme, snap } }
    }
    case 'favorite': {
      if (panel !== 'settings' || action.id !== state.choice.id) return state
      const ids = preferences.favorites
      const favorites = ids.includes(action.id) ? ids.filter(id => id !== action.id) : [...ids, action.id]
      return { ...state, preferences: { ...preferences, favorites } }
    }
    case 'choose': {
      if (panel !== 'settings') return state
      const choice = choiceFor(selected, action.choice)
      return choice ? { ...state, choice, drafts: { ...state.drafts, [selected]: choice } } : state
    }
    case 'switch':
    case 'quick': {
      if (action.type === 'quick' ? action.provider !== target : panel !== 'settings') return state
      const choice = action.type === 'quick' ? preferences.defaults[target] : state.choice
      // Changing the active provider's model or effort needs no new branch.
      if (action.type === 'switch' && selected === source) {
        if (choice.id === state.current.id && choice.effort === state.current.effort) return state
        return {
          ...state, panel: 'complete', current: choice, choice: preferences.defaults[target], drafts: {},
          progress: 100, message: choice.effort + ' reasoning · Applied',
        }
      }
      return { ...state, choice, drafts: {}, panel: 'progress', progress: 0, message: steps[target][0] }
    }
    default:
      return state
  }
}
