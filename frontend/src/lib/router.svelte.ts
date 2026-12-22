let path = $state(location.pathname)
let mayLeave: (() => boolean) | undefined

addEventListener('popstate', () => {
  if (location.pathname !== path && mayLeave && !mayLeave()) {
    history.pushState(null, '', path)
    return
  }
  path = location.pathname
})

export const router = {
  get path() {
    return path
  },
  go(to: string) {
    if (to !== path) {
      if (mayLeave && !mayLeave()) return
      history.pushState(null, '', to)
    }
    path = to
    scrollTo(0, 0)
  },
  /** Asks `check` before leaving the current page. Returns a function that removes the check. */
  guard(check: () => boolean) {
    mayLeave = check
    return () => (mayLeave = undefined)
  },
}

/** Attach to an <a>: plain clicks navigate in place, modified clicks keep browser behaviour. */
export function follow(event: MouseEvent & { currentTarget: HTMLAnchorElement }) {
  if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  event.preventDefault()
  router.go(event.currentTarget.pathname)
}
