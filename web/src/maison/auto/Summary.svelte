<script>
  import { t } from '../../lib/i18n.svelte.js';

  /** The sentence that says what an automation does, folded to a few lines
   *  once a person has approved that very version: a long one stays readable
   *  in a page, and nothing hides what is about to be approved.
   *  `folded`: start folded (only where the version shown is already
   *  approved); `lines`: how many lines show while folded; `toggle`: offer
   *  « Lire la suite » (off in a tile that opens on a click). */
  let { text, folded = false, lines = 3, toggle = true } = $props();

  let open = $state(false);
  let el = $state();
  let clipped = $state(false);

  const shut = $derived(folded && !open);

  // The button only when something is hidden: measured, not guessed from the
  // length, so a wide screen or a short sentence never shows it for nothing.
  function measure() {
    if (!el) return;
    clipped = shut ? el.scrollHeight > el.clientHeight + 1 : clipped;
  }

  $effect(() => {
    void text;
    void shut;
    if (!el) return;
    measure();
    const seen = new ResizeObserver(measure);
    seen.observe(el);
    return () => seen.disconnect();
  });
</script>

<p bind:this={el} class="said" class:shut style:--lines={lines}>{text}</p>
{#if toggle && folded && (clipped || open)}
  <button class="more" onclick={() => (open = !open)} aria-expanded={open}>
    {open ? t('automatismes.resume.reduire') : t('automatismes.resume.lire_suite')}
  </button>
{/if}

<style>
  .said {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .said.shut {
    display: -webkit-box;
    -webkit-line-clamp: var(--lines);
    line-clamp: var(--lines);
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .more {
    justify-self: start;
    align-self: start;
    min-height: 32px;
    padding: 4px 0;
    border: 0;
    background: none;
    color: var(--ink-2);
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }

  .more:focus-visible {
    outline: 3px solid var(--cool);
    outline-offset: 3px;
  }
</style>
