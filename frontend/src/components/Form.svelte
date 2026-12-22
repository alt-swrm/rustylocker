<script lang="ts">
  import type { Snippet } from 'svelte'
  import { errorText } from '../lib/i18n.svelte'

  interface Props {
    submit: () => Promise<void>
    label: string
    children: Snippet
    /** Shown after a successful submit. */
    done?: string
    actions?: Snippet
  }
  let { submit, label, children, done, actions }: Props = $props()

  let busy = $state(false)
  let error = $state<unknown>()
  let finished = $state(false)

  async function onsubmit(event: SubmitEvent) {
    event.preventDefault()
    if (busy) return
    busy = true
    error = undefined
    finished = false
    try {
      await submit()
      finished = true
    } catch (e) {
      error = e
    } finally {
      busy = false
    }
  }
</script>

<form {onsubmit} oninput={() => (finished = false)} class="grid gap-4">
  {@render children()}
  {#if error}
    <p role="alert" class="rounded-lg bg-danger-soft px-3 py-2 text-danger">{errorText(error)}</p>
  {/if}
  <div class="flex flex-wrap items-center gap-3">
    <button class="btn btn-primary" disabled={busy}>{label}</button>
    {@render actions?.()}
    {#if finished && done}<span role="status" class="text-good">{done}</span>{/if}
  </div>
</form>
