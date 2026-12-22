<script lang="ts">
  import type { Snippet } from 'svelte'

  interface Props {
    title: string
    onclose: () => void
    children: Snippet
    wide?: boolean
  }
  let { title, onclose, children, wide = false }: Props = $props()
  const id = $props.id()

  function open(dialog: HTMLDialogElement) {
    dialog.showModal()
    // The first field would open the keyboard, which covers half of a phone's screen.
    if (matchMedia('(pointer: coarse)').matches) dialog.querySelector('h2')?.focus()
  }
</script>

<dialog
  {@attach open}
  {onclose}
  aria-labelledby={id}
  class="m-auto max-h-[92dvh] w-[calc(100%-2rem)] overscroll-contain rounded-xl border border-line bg-surface p-5 text-ink backdrop:bg-black/50 max-sm:mb-4 {wide
    ? 'max-w-2xl'
    : 'max-w-md'}"
>
  <h2 {id} tabindex="-1" class="mb-4 outline-none">{title}</h2>
  {@render children()}
</dialog>
