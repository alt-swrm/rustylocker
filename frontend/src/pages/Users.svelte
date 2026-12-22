<script lang="ts">
  import Confirm from '../components/Confirm.svelte'
  import Dialog from '../components/Dialog.svelte'
  import Failure from '../components/Failure.svelte'
  import Field from '../components/Field.svelte'
  import Form from '../components/Form.svelte'
  import { api, type Account } from '../lib/api'
  import { bytesText, t } from '../lib/i18n.svelte'
  import { session } from '../lib/session.svelte'

  const MB = 1024 * 1024

  let users = $state<Account[]>()
  let error = $state<unknown>()
  let adding = $state(false)
  let editing = $state<Account>()
  let deleting = $state<Account>()

  // The form shared by "add" and "edit".
  let username = $state('')
  let password = $state('')
  let quota = $state('')
  let isAdmin = $state(false)
  let disabled = $state(false)

  async function load() {
    error = undefined
    try {
      users = await api.get<Account[]>('/admin/users')
    } catch (e) {
      error = e
    }
  }
  load()

  function quotaBytes(): number | null {
    const mb = Number(quota.trim().replace(',', '.'))
    return quota.trim() === '' || !Number.isFinite(mb) ? null : Math.round(mb * MB)
  }

  function openAdd() {
    ;[username, password, quota, isAdmin, disabled] = ['', '', '', false, false]
    adding = true
  }

  function openEdit(user: Account) {
    password = ''
    quota = user.quota_bytes === null ? '' : String(Math.round((user.quota_bytes / MB) * 10) / 10)
    isAdmin = user.is_admin
    disabled = user.disabled
    editing = user
  }

  async function add() {
    await api.post('/admin/users', { username, password, is_admin: isAdmin, quota_bytes: quotaBytes() })
    adding = false
    await load()
  }

  async function save(user: Account) {
    const change: Record<string, unknown> = { is_admin: isAdmin, disabled, quota_bytes: quotaBytes() }
    if (password) change.password = password
    await api.patch(`/admin/users/${user.id}`, change)
    editing = undefined
    await load()
  }
</script>

<div class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('users')}</h1>
  <button class="btn btn-primary" onclick={openAdd}>{t('add_user')}</button>
</div>
<p class="text-muted">{t('users_intro')}</p>

{#if error}
  <Failure {error} retry={load} />
{:else if users}
  <ul class="card divide-y divide-line py-1">
    {#each users as user (user.id)}
      <li class="flex flex-wrap items-center gap-3 py-3">
        <div class="min-w-0 flex-1">
          <p class="flex flex-wrap items-center gap-2 font-medium">
            {user.username}
            {#if user.is_admin}<span class="badge bg-accent-soft text-accent">{t('administrator')}</span>{/if}
            {#if user.disabled}<span class="badge bg-danger-soft text-danger">{t('disabled')}</span>{/if}
          </p>
          <p class="text-sm text-muted">
            {bytesText(user.used_bytes)} / {user.quota_bytes === null ? t('no_limit') : bytesText(user.quota_bytes)}
            · {user.devices} {t('devices_count')}
          </p>
        </div>
        <button class="btn" onclick={() => openEdit(user)}>{t('edit')}</button>
        {#if user.id !== session.user?.id}
          <button class="btn btn-danger" onclick={() => (deleting = user)}>{t('delete')}</button>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

{#snippet fields(isNew: boolean)}
  {#if isNew}
    <Field label={t('username')} bind:value={username} autocomplete="off" autocapitalize="none" required />
    <Field label={t('password')} type="password" bind:value={password} autocomplete="new-password" required />
  {:else}
    <Field
      label={t('new_password')}
      hint={t('new_password_hint')}
      type="password"
      bind:value={password}
      autocomplete="new-password"
    />
  {/if}
  <Field label={t('quota_mb')} hint={t('quota_hint')} bind:value={quota} inputmode="decimal" />
  <label class="flex items-center gap-3"><input type="checkbox" class="size-5" bind:checked={isAdmin} /> {t('is_admin')}</label>
  {#if !isNew}
    <label class="flex items-center gap-3"><input type="checkbox" class="size-5" bind:checked={disabled} /> {t('is_disabled')}</label>
  {/if}
{/snippet}

{#if adding}
  <Dialog title={t('add_user')} onclose={() => (adding = false)}>
    <Form submit={add} label={t('add_user')}>
      {@render fields(true)}
    </Form>
  </Dialog>
{/if}

{#if editing}
  {@const user = editing}
  <Dialog title={user.username} onclose={() => (editing = undefined)}>
    <Form submit={() => save(user)} label={t('save')}>
      {@render fields(false)}
    </Form>
  </Dialog>
{/if}

{#if deleting}
  {@const user = deleting}
  <Confirm
    title={`${t('delete_user_title')} ${user.username}`}
    text={t('delete_user_text')}
    action={t('delete')}
    confirm={async () => {
      await api.delete(`/admin/users/${user.id}`)
      await load()
    }}
    onclose={() => (deleting = undefined)}
  />
{/if}
