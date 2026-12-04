<script>
  import { onMount } from 'svelte';
  import { hub } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { calendarPresent, entries, byMonth, monthName, span, ongoing, DOTS } from '../lib/calendars.js';
  import Icon from './Icon.svelte';

  /** Système › Calendrier: the house's calendars and the public holidays,
   *  the twelve months ahead (`/api/calendars`), read only. Shown in a house
   *  with a `calendar` driver. Three months first, the twelve on request. */
  const FIRST_MONTHS = 3;

  let data = $state(null);
  let error = $state('');
  let all = $state(false);

  async function load() {
    try {
      const res = await fetch('/api/calendars');
      if (!res.ok) throw new Error(res.statusText);
      data = await res.json();
      error = '';
    } catch (err) {
      error = err.message;
    }
  }

  onMount(() => {
    load();
    // The days change at midnight, a file may be dropped meanwhile.
    const slow = setInterval(load, 10 * 60_000);
    return () => clearInterval(slow);
  });

  const present = $derived(calendarPresent(hub.drivers));
  const months = $derived(byMonth(entries(data)));
  const shown = $derived(all ? months : months.slice(0, FIRST_MONTHS));
  const dot = (index) => (index < 0 ? 'var(--warm-ink)' : DOTS[index % DOTS.length]);
</script>

{#if present}
  <section class="card calendar" aria-label={t('systeme.calendrier.titre')}>
    <div class="head">
      <span class="icon"><Icon name="calendar" size={20} /></span>
      <div class="what">
        <b>{t('systeme.calendrier.titre')}</b>
        <span class="muted">{t('systeme.calendrier.aide')}</span>
      </div>
    </div>

    {#if error}
      <p class="muted">{t('systeme.calendrier.erreur', { erreur: error })}</p>
    {:else if data}
      <ul class="legend">
        {#each data.calendars as c, index (`${c.instance}:${c.id}`)}
          <li class:unread={!c.read}>
            <span class="dot" style:background={dot(index)}></span>{c.name}
            {#if c.quiet}<small class="tag">{t('systeme.calendrier.jour_calme')}</small>{/if}
          </li>
        {/each}
        <li><span class="dot" style:background={dot(-1)}></span>{t('systeme.calendrier.ferie')}</li>
      </ul>

      {#each data.calendars.filter((c) => !c.read) as c (`${c.instance}:${c.id}`)}
        <p class="problem"><Icon name="warning" size={16} />{c.problem ?? t('systeme.calendrier.illisible', { nom: c.name })}</p>
      {/each}
      {#each data.calendars.filter((c) => c.more) as c (`${c.instance}:${c.id}`)}
        <p class="muted small">{t('systeme.calendrier.plus', { nom: c.name, n: c.events.length })}</p>
      {/each}

      {#if months.length === 0}
        <p class="muted">{t('systeme.calendrier.rien')}</p>
      {:else}
        <div class="months">
          {#each shown as month (month.key)}
            <div class="month">
              <h3>{monthName(month.key, locale())}</h3>
              <ul>
                {#each month.items as item, i (`${item.first}:${item.index}:${i}`)}
                  <li class:now={ongoing(item, data.today)}>
                    <span class="dot" style:background={dot(item.index)} title={item.calendar ?? t('systeme.calendrier.ferie')}></span>
                    <span class="when">{span(item, locale())}</span>
                    <span class="name">{item.name}</span>
                    {#if ongoing(item, data.today)}<small class="tag now-tag">{t('systeme.calendrier.en_cours')}</small>{/if}
                    {#if item.quiet}<small class="tag">{item.holiday ? t('systeme.calendrier.ferie') : t('systeme.calendrier.jour_calme')}</small>{/if}
                  </li>
                {/each}
              </ul>
            </div>
          {/each}
        </div>
        {#if months.length > FIRST_MONTHS}
          <button class="ghost" onclick={() => (all = !all)}>
            {all ? t('systeme.calendrier.moins') : t('systeme.calendrier.tout_voir')}
          </button>
        {/if}
      {/if}
    {/if}
  </section>
{/if}

<style>
  .calendar {
    display: grid;
    gap: 14px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 12px 16px;
  }

  .icon {
    display: grid;
    flex: none;
    place-items: center;
    width: 42px;
    height: 42px;
    border-radius: 50%;
    background: var(--cool-soft);
    color: var(--cool);
  }

  .what {
    display: grid;
    flex: 1;
    min-width: 0;
    gap: 2px;
    font-size: 14px;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
    font-size: 13px;
  }

  .legend li {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .legend .unread {
    opacity: 0.55;
  }

  .dot {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }

  .tag {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--cool-soft);
    color: var(--cool);
    font-size: 11.5px;
    font-weight: 600;
    white-space: nowrap;
  }

  .now-tag {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .problem {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    font-size: 13px;
  }

  .small {
    margin: 0;
    font-size: 12.5px;
  }

  .months {
    display: grid;
    gap: 12px;
  }

  h3 {
    margin: 0 0 6px;
    font-size: 13px;
    font-weight: 700;
    text-transform: capitalize;
  }

  .month li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    padding: 5px 0;
    font-size: 14px;
  }

  .month li + li {
    border-top: 1px solid var(--line);
  }

  .month li.now .name {
    font-weight: 700;
  }

  .when {
    min-width: 9.5em;
    color: var(--ink-3);
    font-variant-numeric: tabular-nums;
  }

  .name {
    flex: 1;
    min-width: 8em;
  }

  .ghost {
    justify-self: start;
    border: none;
    background: none;
    color: var(--cool);
    font: inherit;
    font-size: 13.5px;
    font-weight: 600;
    cursor: pointer;
  }
</style>
