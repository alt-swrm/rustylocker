import { ApiError } from './api'
import { messages, type Language, type MessageKey } from './messages'

const STORAGE_KEY = 'language'

function initial(): Language {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (saved === 'en' || saved === 'uk') return saved
  } catch {
    // Storage can be blocked.
  }
  return navigator.language.startsWith('uk') ? 'uk' : 'en'
}

let current = $state<Language>(initial())
document.documentElement.lang = current

export const i18n = {
  get language() {
    return current
  },
  set language(language: Language) {
    current = language
    document.documentElement.lang = language
    try {
      localStorage.setItem(STORAGE_KEY, language)
    } catch {
      // The choice then lasts until the page is closed.
    }
  },
}

export function t(key: MessageKey): string {
  return messages[current][key]
}

export function errorText(error: unknown): string {
  const key = `error_${error instanceof ApiError ? error.code : 'internal'}`
  return t(key in messages.en ? (key as MessageKey) : 'error_internal')
}

/** "1.5 MB" */
export function bytesText(bytes: number): string {
  const units = current === 'uk' ? ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ'] : ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit++
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1
  return `${value.toLocaleString(current, { maximumFractionDigits: digits })} ${units[unit]}`
}

/** A Unix time as a date and time in the reader's zone. */
export function timeText(unix: number): string {
  return new Date(unix * 1000).toLocaleString(current, { dateStyle: 'medium', timeStyle: 'short' })
}
