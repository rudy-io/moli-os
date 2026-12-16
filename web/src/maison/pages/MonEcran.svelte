<script>
  import { home, device, isOn, pending, reachable, value, act, switchAll, greeting, dangers, alarmDevices } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from '../ui/Icon.svelte';
  import AlarmCard from '../ui/AlarmCard.svelte';
  import ClimateCard from '../ui/ClimateCard.svelte';
  import LightGroup from '../ui/LightGroup.svelte';
  import LightTile from '../ui/LightTile.svelte';
  import WarmthCard from '../ui/WarmthCard.svelte';

  /** One person's Accueil (home.json `people.<id>`, lib/person-home.js): what
   *  they use, big, and nothing else. The rest of the house is one link away. */
  let { mine, name } = $props();

  const alarms = $derived(alarmDevices());
  const urgent = $derived(dangers());
  const warmth = $derived(home.config?.favorites?.warmth);

  // Lights put out together: how many of them are lit.
  const lit = (b) => b.off.filter((id) => reachable(id) && isOn(id));

  function look(b) {
    if (b.does === 'open') return { on: false, state: null, off: false };
    if (b.does === 'off') {
      const n = lit(b).length;
      return { on: false, state: n ? t('maison.accueil.allumees', { count: n }) : t('maison.accueil.tout_eteint'), off: !n };
    }
    if (!device(b.id) || !reachable(b.id)) return { on: false, state: t('maison.ecran.ne_repond_pas'), off: true };
    const on = b.does === 'set' ? value(b.id, b.key) === b.value : isOn(b.id, b.key);
    if (pending(b.id, b.key)) return { on, state: '…', off: true };
    // A scene says when it is the one in place, never that it is « off ».
    return { on, state: on ? t(b.does === 'set' ? 'maison.ecran.en_place' : 'maison.ecran.allume') : b.does === 'set' ? null : t('maison.ecran.eteint'), off: false };
  }

  function press(b) {
    if (b.does === 'off') switchAll(lit(b), false, b.name);
    else if (b.does === 'set') act(b.point, b.value, t('maison.accueil.raccourci_lancer', { name: b.name }));
    else {
      const on = isOn(b.id, b.key);
      act(b.point, !on, t(on ? 'maison.accueil.raccourci_eteindre' : 'maison.accueil.raccourci_allumer', { name: b.name }));
    }
  }
</script>

<div class="mine">
  <h1 class="page-title">{name ? t('maison.ecran.bonjour', { salut: greeting(home.now), name }) : greeting(home.now)}</h1>

  {#each urgent as n (n.text)}
    <a class="chip {n.tone}" href={n.href}><Icon name={n.icon} size={18} />{n.text}</a>
  {/each}
  {#each alarms as a (a.id)}
    <AlarmCard id={a.id} />
  {/each}

  {#each mine.blocks as b, i (i)}
    {#if b.title}<h2>{b.title}</h2>{/if}
    {#if b.kind === 'buttons'}
      <div class="buttons">
        {#each b.items as item, n (n)}
          {@const now = look(item)}
          {#snippet inside()}
            <span class="dot"><Icon name={item.icon ?? (item.does === 'open' ? 'arrow-right' : 'power')} size={28} /></span>
            <span class="text"><b>{item.name}</b>{#if now.state}<small>{now.state}</small>{/if}</span>
          {/snippet}
          {#if item.does === 'open'}
            <a class="big" href="#/{item.page}">{@render inside()}</a>
          {:else}
            <button class="big" class:on={now.on} aria-pressed={item.does === 'off' ? undefined : now.on} disabled={now.off} onclick={() => press(item)}>{@render inside()}</button>
          {/if}
        {/each}
      </div>
    {:else if b.kind === 'light'}
      <LightGroup name={b.name} icon={b.icon} lights={b.lights} colors={b.colors !== false} />
    {:else if b.kind === 'lights'}
      <div class="tiles">
        {#each b.items as l (l.id)}
          <LightTile id={l.id} name={l.name} icon={l.icon} also={l.also ?? []} dimmer />
        {/each}
      </div>
    {:else if b.kind === 'climate' && device(b.id)}
      <section class="card"><ClimateCard id={b.id} name={b.name} plain /></section>
    {:else if b.kind === 'warmth' && warmth}
      <section class="card"><WarmthCard point={warmth} /></section>
    {/if}
  {/each}

  <a class="all" href="#/accueil">{t('maison.ecran.toute_la_maison')}<Icon name="arrow-right" size={18} /></a>
</div>

<style>
  .mine {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 14px;
    max-width: 640px;
    margin: 0 auto;
  }

  h1 {
    margin-bottom: 4px;
  }

  h2 {
    margin-top: 16px;
    font-size: 21px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }

  .chip {
    justify-self: start;
    text-decoration: none;
    white-space: normal;
    font-size: 15px;
  }

  .buttons,
  .tiles {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }

  /* An odd one out takes the row. */
  .buttons > :last-child:nth-child(odd),
  .tiles > :global(:last-child:nth-child(odd)) {
    grid-column: 1 / -1;
  }

  .big {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 84px;
    padding: 14px;
    border: 0;
    border-radius: var(--r-md);
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
    text-align: left;
    text-decoration: none;
    touch-action: manipulation;
    transition: background 0.25s var(--ease), transform 0.15s var(--ease);
  }

  .big:active {
    transform: scale(0.97);
  }

  .big .dot {
    flex: none;
    display: grid;
    place-items: center;
    width: 52px;
    height: 52px;
    border-radius: 50%;
    background: var(--surface-3);
    color: var(--ink-2);
    transition: background 0.25s var(--ease), color 0.25s var(--ease);
  }

  .big .text {
    display: grid;
    min-width: 0;
  }

  .big b {
    font-size: 17px;
    font-weight: 700;
    line-height: 1.2;
  }

  .big small {
    font-size: 14px;
    color: var(--ink-3);
  }

  .big.on {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .big.on small {
    color: inherit;
  }

  .big.on .dot {
    background: var(--warm);
    color: var(--warm-deep);
  }

  .big:disabled {
    opacity: 0.6;
  }

  .all {
    justify-self: center;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    margin-top: 18px;
    padding: 12px 18px;
    color: var(--ink-2);
    font-size: 15px;
    font-weight: 600;
    text-decoration: none;
  }
</style>
