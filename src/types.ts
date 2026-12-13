export type Provider = 'openai' | 'openrouter'
export type Effort = string
export type Theme = 'system' | 'light' | 'dark'
export interface Model { id: string; name: string; provider: Provider; efforts: Effort[]; defaultEffort?: Effort }
export interface Choice { id: string; effort: Effort }
export interface Preferences {
  defaults: Record<Provider, Choice>
  favorites: string[]
  summary?: Choice
  oneClick?: Provider[]
  theme: Theme
  snap: boolean
}
export type Panel = 'closed' | 'settings' | 'progress' | 'complete' | 'confirm' | 'notice' | 'link'
export interface Chat {
  id: string
  provider: Provider
  busy: boolean
  draft: boolean
}
export interface Live {
  ready: boolean
  // A dismissed review must never accept a result or action from the old UI.
  revision: number
  chat?: Chat
  canIdentify?: boolean
  identified?: boolean
  manualLink?: string
  sourceTitle?: string
  waiting?: 'Busy' | 'Draft' | 'Checking'
  issue: string
  selected: Provider
  catalog: Model[]
  loading: Provider[]
  refresh: number
  remember?: boolean
  errors: Partial<Record<Provider, string>>
  summary?: Choice
  noticeTitle?: string
}
export interface DockState {
  live?: Live
  current: Choice
  branch: number
  panel: Panel
  choice: Choice
  drafts: Partial<Record<Provider, Choice>>
  sessionOnly: boolean
  preferences: Preferences
  progress: number
  message: string
  opensRight: boolean
}
export type Action =
  | { type: 'settings' | 'close' | 'switch' | 'saveDefault' | 'flip' }
  | { type: 'refresh' | 'resetApprovals' | 'saveSummary' | 'useLink' }
  | { type: 'confirm'; remember: boolean; revision: number }
  | { type: 'verifyLink'; link: string; revision: number }
  | { type: 'summary'; choice: Choice }
  | { type: 'quick'; provider: Provider }
  | { type: 'provider'; provider: Provider }
  | { type: 'choose'; choice: Choice }
  | { type: 'favorite'; id: string }
  | { type: 'appearance'; theme: Theme; snap: boolean }
export interface ViewProps {
  state: DockState
  models: Model[]
  dispatch: (action: Action) => void
  onGripDown: (event: React.PointerEvent<HTMLElement>) => void
}
