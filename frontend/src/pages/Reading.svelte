<script lang="ts">
  import Failure from '../components/Failure.svelte'
  import { api, type Queued, type Reader } from '../lib/api'
  import { bytesText, durationText, t } from '../lib/i18n.svelte'
  import { session } from '../lib/session.svelte'

  const EVERY = 2000

  let reader = $state<Reader>()
  let queue = $state<Queued[]>()
  let error = $state<unknown>()

  async function load() {
    try {
      const now = await api.get<Reader>('/reader')
      queue = now.model === null ? [] : await api.get<Queued[]>('/reader/jobs')
      reader = now
      error = undefined
    } catch (e) {
      error = e
    }
  }

  // Keeps itself up to date while someone looks at it.
  $effect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined
    let left = false
    async function run() {
      if (!document.hidden) await load()
      if (!left) timer = setTimeout(run, EVERY)
    }
    run()
    return () => {
      left = true
      clearTimeout(timer)
    }
  })
</script>

<div class="flex flex-wrap items-center gap-3">
  <h1>{t('reading')}</h1>
  {#if reader?.model === null}
    <span class="badge bg-danger-soft text-danger">{t('reader_off')}</span>
  {:else if reader?.ready}
    <span class="badge bg-good-soft text-good">{t('reader_on')}</span>
  {:else if reader}
    <span class="badge bg-danger-soft text-danger">{t('reader_unavailable')}</span>
  {/if}
</div>
{#if reader?.model === null}
  <p class="text-muted">{t('reader_off_text')}</p>
{:else}
  <p class="text-muted">{t(session.user?.is_admin ? 'queue_intro_admin' : 'queue_intro')}</p>
  {#if reader}<p class="text-sm text-muted">{t('reader_model')}: {reader.model}</p>{/if}
  {#if reader && !reader.ready}
    <p role="alert" class="rounded-lg bg-danger-soft px-3 py-2 text-danger">{t('reader_unavailable_text')}</p>
  {/if}
{/if}

{#if error}
  <Failure {error} retry={load} />
{:else if queue && reader?.model !== null}
  {#if queue.length === 0}
    <p class="card text-muted">{t('queue_empty')}</p>
  {:else}
    <ul class="card divide-y divide-line py-1">
      {#each queue as job (job.number)}
        <li class="flex flex-wrap items-center gap-3 py-3">
          <div class="min-w-0 flex-1">
            <p class="font-medium break-words">
              {[job.username, job.device_name].filter(Boolean).join(' · ') || t('photo')}
            </p>
            <p class="text-sm text-muted">
              {bytesText(job.size)} · {durationText(job.seconds)}{#if job.position}
                &nbsp;· {job.position} {t('queue_before')}{/if}
            </p>
          </div>
          {#if job.state === 'reading'}
            <span class="badge bg-good-soft text-good">{t('queue_reading')}</span>
          {:else}
            <span class="badge bg-accent-soft text-accent">{t('queue_waiting')}</span>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
{/if}
