import { api, ApiError, whenUnauthenticated, type Status, type User } from './api'

class Session {
  status = $state<Status>()
  user = $state<User>()
  failure = $state<unknown>()

  async load() {
    this.failure = undefined
    try {
      const [status, user] = await Promise.all([
        api.get<Status>('/status'),
        api.get<User>('/me').catch((error) => {
          if (error instanceof ApiError && error.code === 'unauthenticated') return undefined
          throw error
        }),
      ])
      this.user = user
      this.status = status
    } catch (error) {
      this.failure = error
    }
  }

  signIn(user: User) {
    this.user = user
    if (this.status) this.status.setup_required = false
  }

  async logout() {
    await api.post('/logout')
    this.user = undefined
    await this.load()
  }
}

export const session = new Session()

whenUnauthenticated(() => (session.user = undefined))
