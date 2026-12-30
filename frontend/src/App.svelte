<script lang="ts">
  import type { Component } from 'svelte'
  import type { MessageKey } from './lib/messages'
  import { errorText, t } from './lib/i18n.svelte'
  import { follow, router } from './lib/router.svelte'
  import { session } from './lib/session.svelte'
  import Account from './pages/Account.svelte'
  import Devices from './pages/Devices.svelte'
  import Reading from './pages/Reading.svelte'
  import Storage from './pages/Storage.svelte'
  import Users from './pages/Users.svelte'
  import Welcome from './pages/Welcome.svelte'

  interface Section {
    path: string
    title: MessageKey
    component: Component
  }
  const storage: Section = { path: '/', title: 'storage', component: Storage }
  const devices: Section = { path: '/devices', title: 'devices', component: Devices }
  const reading: Section = { path: '/reading', title: 'reading', component: Reading }
  const users: Section = { path: '/users', title: 'users', component: Users }
  const account: Section = { path: '/account', title: 'account', component: Account }

  const sections = $derived([
    storage,
    devices,
    // Administrators also see that it is off.
    ...(session.user?.has_reader || session.user?.is_admin ? [reading] : []),
    ...(session.user?.is_admin ? [users] : []),
    account,
  ])
  const section = $derived(sections.find((s) => s.path === router.path) ?? storage)

  session.load()
</script>

<svelte:head>
  <title>{session.user ? `${t(section.title)} · RustyLocker` : 'RustyLocker'}</title>
</svelte:head>

{#if session.failure}
  <main class="mx-auto grid min-h-dvh max-w-md content-center justify-items-start gap-4 px-4">
    <p role="alert">{errorText(session.failure)}</p>
    <button class="btn btn-primary" onclick={() => session.load()}>{t('retry')}</button>
  </main>
{:else if session.user}
  <div class="md:grid md:min-h-dvh md:grid-cols-[14rem_1fr]">
    <nav
      class="fixed inset-x-0 bottom-0 z-10 border-t border-line bg-surface pb-[env(safe-area-inset-bottom)] md:static md:border-t-0 md:border-r md:p-4"
    >
      <div class="mb-6 hidden items-center gap-3 px-2 font-bold md:flex">
        <img src="/icon.svg" alt="" class="size-9" /> RustyLocker
      </div>
      <ul class="flex md:grid md:gap-1">
        {#each sections as item (item.path)}
          <li class="min-w-0 flex-1">
            <a
              href={item.path}
              onclick={follow}
              aria-current={item === section ? 'page' : undefined}
              class="flex min-h-14 items-center justify-center text-center text-xs font-medium md:min-h-11 md:justify-start md:rounded-lg md:px-3 md:text-base {item ===
              section
                ? 'text-accent md:bg-accent-soft'
                : 'text-muted'}"
            >
              {t(item.title)}
            </a>
          </li>
        {/each}
      </ul>
    </nav>
    <main
      class="mx-auto grid w-full max-w-3xl content-start gap-5 px-4 pt-[calc(1.5rem+env(safe-area-inset-top))] pb-[calc(6rem+env(safe-area-inset-bottom))] md:pb-10"
    >
      {#key section}<section.component />{/key}
    </main>
  </div>
{:else if session.status}
  <Welcome />
{/if}
