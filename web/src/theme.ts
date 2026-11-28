export type Theme = 'ink' | 'spot' | 'dashboard'

export const THEMES: { id: Theme; label: string }[] = [
  { id: 'ink', label: 'Ink' },
  { id: 'spot', label: 'Spot' },
  { id: 'dashboard', label: 'Dashboard' },
]

const KEY = 'flint-markouts-theme'

export function readStoredTheme(): Theme {
  try {
    const v = localStorage.getItem(KEY)
    if (v === 'ink' || v === 'spot' || v === 'dashboard') return v
  } catch {
    /* private mode */
  }
  return 'ink'
}

export function applyTheme(theme: Theme) {
  document.documentElement.dataset.theme = theme
  try {
    localStorage.setItem(KEY, theme)
  } catch {
    /* private mode */
  }
}
