<script lang="ts">
  import Confirm from '../components/Confirm.svelte'
  import Failure from '../components/Failure.svelte'
  import { api, type Device } from '../lib/api'
  import { t, timeText } from '../lib/i18n.svelte'

  let devices = $state<Device[]>()
  let error = $state<unknown>()
  let revoking = $state<Device>()

  async function load() {
    error = undefined
    try {
      devices = await api.get<Device[]>('/devices')
    } catch (e) {
      error = e
    }
  }
  load()
</script>

<h1>{t('devices')}</h1>
<p class="text-muted">{t('devices_intro')}</p>

{#if error}
  <Failure {error} retry={load} />
{:else if devices}
  {#if devices.length === 0}
    <p class="card text-muted">{t('no_devices')}</p>
  {:else}
    <ul class="card divide-y divide-line py-1">
      {#each devices as device (device.id)}
        <li class="flex flex-wrap items-center gap-3 py-3">
          <div class="min-w-0 flex-1">
            <p class="font-medium break-words">{device.name}</p>
            <p class="text-sm text-muted">
              {t('last_seen')}: {timeText(device.last_seen_at)} · {t('signed_in')}: {timeText(device.created_at)}
            </p>
          </div>
          <button class="btn btn-danger" onclick={() => (revoking = device)}>{t('revoke')}</button>
        </li>
      {/each}
    </ul>
  {/if}
{/if}

{#if revoking}
  {@const device = revoking}
  <Confirm
    title={`${t('revoke')}: ${device.name}`}
    text={t('devices_intro')}
    action={t('revoke')}
    confirm={async () => {
      await api.delete(`/devices/${device.id}`)
      await load()
    }}
    onclose={() => (revoking = undefined)}
  />
{/if}
