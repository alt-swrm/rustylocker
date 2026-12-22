<script lang="ts">
  import Confirm from '../components/Confirm.svelte'
  import Failure from '../components/Failure.svelte'
  import { api, type Folder, type User } from '../lib/api'
  import { bytesText, t } from '../lib/i18n.svelte'

  let folders = $state<Folder[]>()
  let me = $state<User>()
  let error = $state<unknown>()
  let deleting = $state<Folder>()

  async function load() {
    error = undefined
    try {
      ;[folders, me] = await Promise.all([api.get<Folder[]>('/folders'), api.get<User>('/me')])
    } catch (e) {
      error = e
    }
  }
  load()

  const share = $derived(
    me?.quota_bytes ? Math.min(100, ((me.used_bytes ?? 0) / me.quota_bytes) * 100) : 0,
  )
</script>

<h1>{t('storage')}</h1>
<p class="text-muted">{t('storage_intro')}</p>

{#if error}
  <Failure {error} retry={load} />
{:else if folders && me}
  <section class="card grid gap-2" aria-label={t('storage_used')}>
    <p>
      <span class="font-medium">{t('storage_used')}:</span>
      <span data-testid="used">{bytesText(me.used_bytes ?? 0)}</span>
      {t('storage_of')}
      {me.quota_bytes === null ? t('no_limit') : bytesText(me.quota_bytes)}
    </p>
    {#if me.quota_bytes !== null}
      <div class="h-2 overflow-hidden rounded-full bg-accent-soft">
        <div class="h-full bg-accent" style:width="{share}%"></div>
      </div>
    {/if}
  </section>

  {#if folders.length === 0}
    <p class="card text-muted">{t('no_folders')}</p>
  {:else}
    <ul class="card divide-y divide-line py-1">
      {#each folders as folder (folder.name)}
        <li class="flex flex-wrap items-center gap-3 py-3">
          <div class="min-w-0 flex-1">
            <p class="font-medium break-all">{folder.name}</p>
            <p class="text-sm text-muted">{bytesText(folder.bytes)} · {folder.files} {t('files')}</p>
          </div>
          <button class="btn btn-danger" onclick={() => (deleting = folder)}>{t('delete')}</button>
        </li>
      {/each}
    </ul>
  {/if}

  <section class="card grid gap-2">
    <h2>{t('connect_title')}</h2>
    <p class="text-muted">{t('connect_text')}</p>
    <code class="rounded-lg bg-accent-soft px-3 py-2 break-all">{location.origin}</code>
  </section>
{/if}

{#if deleting}
  {@const folder = deleting}
  <Confirm
    title={t('delete_folder_title')}
    text={`${folder.name}: ${t('delete_folder_text')}`}
    action={t('delete')}
    confirm={async () => {
      await api.delete(`/folders/${encodeURIComponent(folder.name)}`)
      await load()
    }}
    onclose={() => (deleting = undefined)}
  />
{/if}
