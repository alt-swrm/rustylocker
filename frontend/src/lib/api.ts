export interface Status {
  setup_required: boolean
}

export interface User {
  id: number
  username: string
  is_admin: boolean
  quota_bytes: number | null
  used_bytes?: number
  /** Whether the server reads pictures. */
  has_reader: boolean
}

export interface Reader {
  /** `null` when reading is off. */
  model: string | null
  /** The model can be used now. */
  ready: boolean
}

/** A picture that is being read or waits for it. */
export interface Queued {
  number: number
  /** For administrators. */
  username?: string
  /** For one's own pictures. */
  device_name?: string
  size: number
  state: 'waiting' | 'reading'
  /** How many are read before it. */
  position?: number
  /** In this state. */
  seconds: number
}

export interface Folder {
  name: string
  bytes: number
  files: number
}

export interface Device {
  id: number
  name: string
  created_at: number
  last_seen_at: number
}

export interface Account {
  id: number
  username: string
  is_admin: boolean
  disabled: boolean
  quota_bytes: number | null
  created_at: number
  devices: number
  used_bytes: number
}

/** `code` is the server's error code, or `network` when the server was not reached. */
export class ApiError extends Error {
  constructor(readonly code: string) {
    super(code)
  }
}

let onUnauthenticated = () => {}

export function whenUnauthenticated(callback: () => void) {
  onUnauthenticated = callback
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  let response: Response
  try {
    response = await fetch(`/api${path}`, {
      method,
      headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    })
  } catch {
    throw new ApiError('network')
  }
  if (!response.ok) {
    const code = await response.json().then(
      (data) => String(data.code),
      () => 'internal',
    )
    if (code === 'unauthenticated') onUnauthenticated()
    throw new ApiError(code)
  }
  return response.status === 204 ? (undefined as T) : response.json()
}

export const api = {
  get: <T>(path: string) => request<T>('GET', path),
  post: <T = void>(path: string, body?: unknown) => request<T>('POST', path, body),
  delete: <T = void>(path: string) => request<T>('DELETE', path),
  patch: <T = void>(path: string, body: unknown) => request<T>('PATCH', path, body),
}
