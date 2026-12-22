<script lang="ts">
  import Dialog from './Dialog.svelte'
  import { errorText, t } from '../lib/i18n.svelte'

  interface Props {
    title: string
    text: string
    action: string
    confirm: () => Promise<void>
    onclose: () => void
  }
  let { title, text, action, confirm, onclose }: Props = $props()
  let busy = $state(false)
  let error = $state<unknown>()

  async function run() {
    busy = true
    error = undefined
    try {
      await confirm()
      onclose()
    } catch (e) {
      error = e
    } finally {
      busy = false
    }
  }
</script>

<Dialog {title} {onclose}>
  <p class="mb-4 text-muted">{text}</p>
  {#if error}
    <p role="alert" class="mb-4 rounded-lg bg-danger-soft px-3 py-2 text-danger">{errorText(error)}</p>
  {/if}
  <div class="flex flex-wrap gap-3">
    <button class="btn btn-danger" disabled={busy} onclick={run}>{action}</button>
    <button class="btn" onclick={onclose}>{t('cancel')}</button>
  </div>
</Dialog>
