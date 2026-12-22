<script lang="ts">
  import { errorText, t } from '../lib/i18n.svelte'

  let { error, retry }: { error: unknown; retry: () => void } = $props()
</script>

<div class="card grid justify-items-start gap-3">
  <p role="alert">{errorText(error)}</p>
  <button class="btn" onclick={retry}>{t('retry')}</button>
</div>
