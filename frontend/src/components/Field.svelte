<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements'

  interface Props extends HTMLInputAttributes {
    label: string
    hint?: string
    value: string
  }
  let { label, hint, value = $bindable(), ...rest }: Props = $props()
  const id = $props.id()
</script>

<div class="grid gap-1">
  <label for={id} class="font-medium">{label}</label>
  <input {id} class="input" aria-describedby={hint ? `${id}-hint` : undefined} bind:value {...rest} />
  {#if hint}<p id="{id}-hint" class="text-sm text-muted">{hint}</p>{/if}
</div>
