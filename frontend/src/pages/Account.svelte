<script lang="ts">
  import Field from '../components/Field.svelte'
  import Form from '../components/Form.svelte'
  import { api } from '../lib/api'
  import { i18n, t } from '../lib/i18n.svelte'
  import type { Language } from '../lib/messages'
  import { session } from '../lib/session.svelte'

  let current = $state('')
  let next = $state('')

  async function change() {
    await api.post('/me/password', { current, new: next })
    current = ''
    next = ''
  }

  const languages: [Language, string][] = [
    ['en', 'English'],
    ['uk', 'Українська'],
  ]
</script>

<h1>{t('account')}</h1>
<p class="text-muted">{session.user?.username}</p>

<section class="card grid gap-4">
  <h2>{t('change_password')}</h2>
  <Form submit={change} label={t('change_password')} done={t('password_changed')}>
    <Field label={t('current_password')} type="password" bind:value={current} autocomplete="current-password" required />
    <Field label={t('new_password')} type="password" bind:value={next} autocomplete="new-password" required />
  </Form>
  <p class="text-sm text-muted">{t('password_apps_hint')}</p>
</section>

<section class="card grid gap-3">
  <h2>{t('language')}</h2>
  <div class="flex flex-wrap gap-2">
    {#each languages as [code, name] (code)}
      <button
        class="btn {i18n.language === code ? 'btn-primary' : ''}"
        aria-pressed={i18n.language === code}
        onclick={() => (i18n.language = code)}>{name}</button
      >
    {/each}
  </div>
</section>

<div>
  <button class="btn" onclick={() => session.logout()}>{t('logout')}</button>
</div>
