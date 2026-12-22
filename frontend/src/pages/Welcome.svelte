<script lang="ts">
  import Field from '../components/Field.svelte'
  import Form from '../components/Form.svelte'
  import { api, type User } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { router } from '../lib/router.svelte'
  import { session } from '../lib/session.svelte'

  const setup = $derived(session.status?.setup_required ?? false)
  let username = $state('')
  let password = $state('')

  async function submit() {
    const user = await api.post<User>(setup ? '/setup' : '/login', { username, password })
    session.signIn(user)
    router.go('/')
  }
</script>

<main class="mx-auto grid min-h-dvh max-w-md content-center gap-5 px-4 py-8">
  <div class="flex items-center gap-3 text-xl font-bold">
    <img src="/icon.svg" alt="" class="size-10" /> RustyLocker
  </div>
  <section class="card grid gap-4">
    <h1>{t(setup ? 'setup_title' : 'login_title')}</h1>
    {#if setup}<p class="text-muted">{t('setup_intro')}</p>{/if}
    <Form {submit} label={t(setup ? 'setup_submit' : 'login_submit')}>
      <Field label={t('username')} bind:value={username} autocomplete="username" autocapitalize="none" required />
      <Field
        label={t('password')}
        type="password"
        bind:value={password}
        autocomplete={setup ? 'new-password' : 'current-password'}
        required
      />
    </Form>
  </section>
</main>
