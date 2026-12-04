<script>
  import { onMount } from 'svelte';
  import { hub, home, value, num, readPref, savePref } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { weatherOf } from '../lib/icons.js';
  import { sky, watchSky, days as forecastDays } from '../lib/sky.svelte.js';
  import { calendarPresent } from '../lib/calendars.js';
  import { VIEWS, dayOf, dateOf, addDays, span, step, legend, byDay, holidaysOf, daysOf, waiting, readHiddenCalendars, firstOfMonth } from '../lib/agenda.js';
  import Icon from '../ui/Icon.svelte';

  /** « Calendrier »: the family's days, readable from across the room (the
   *  wall's page). A day, a week (seven days from today) or a month; a
   *  colour per calendar; a tap on an event tells the rest. Read only:
   *  the events are written in the calendars themselves (`/api/agenda`). */
  const REFRESH = 5 * 60_000;
  // Left alone this long, the page comes back to today in its usual view.
  const IDLE = 3 * 60_000;

  let now = $state(new Date());
  const today = $derived(dayOf(now));
  const nowText = $derived(`${today}T${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`);

  let usual = $state(VIEWS.includes(readPref('maison-calendrier-vue', '')) ? readPref('maison-calendrier-vue', '') : 'semaine');
  let view = $state(usual);
  let anchor = $state(dayOf(new Date()));
  let hidden = $state(readHiddenCalendars(readPref('maison-calendrier-masques', null)));
  let data = $state(null);
  let error = $state('');
  let open = $state(null);

  const look = $derived(span(view, anchor));
  const shownDays = $derived(daysOf(look.from, look.days));
  const calendars = $derived(legend(data?.calendars));
  const perDay = $derived(byDay(data, shownDays, hidden, nowText));
  const holidays = $derived(holidaysOf(data));
  const missing = $derived(waiting(data?.calendars));
  const unread = $derived((data?.calendars ?? []).filter((c) => !c.read && !(c.online && c.address === false)));

  // The forecast's days, by date: an icon and the extremes over each column.
  const forecast = $derived(new Map(forecastDays(sky.forecast).map((d) => [d.date, d])));
  const w = $derived(home.config?.outdoor?.weather);
  const daylight = $derived(value(w, 'daylight') !== false);
  const current = $derived(weatherOf(value(w, 'weather_code'), daylight));

  let asked = 0;
  async function load() {
    const ask = ++asked;
    const { from, days } = look;
    try {
      const res = await fetch(`/api/agenda?from=${from}&days=${days}`);
      if (!res.ok) throw new Error(res.statusText);
      const next = await res.json();
      // A slower answer to an older question is not drawn over a newer one.
      if (ask === asked) {
        data = next;
        error = '';
      }
    } catch (err) {
      if (ask === asked) error = err.message;
    }
  }

  $effect(() => {
    void look.from;
    void look.days;
    load();
  });

  let touched = Date.now();
  onMount(() => {
    const stop = watchSky();
    const tick = setInterval(() => {
      const before = dayOf(now);
      now = new Date();
      // Past midnight, a page that showed today shows the new today.
      if (dayOf(now) !== before && anchor === before) anchor = dayOf(now);
      if (Date.now() - touched > IDLE && (view !== usual || anchor !== dayOf(now) || open)) {
        view = usual;
        anchor = dayOf(now);
        open = null;
      }
    }, 10_000);
    const refresh = setInterval(load, REFRESH);
    const touch = () => (touched = Date.now());
    addEventListener('pointerdown', touch, { passive: true });
    addEventListener('keydown', touch);
    return () => {
      stop();
      clearInterval(tick);
      clearInterval(refresh);
      removeEventListener('pointerdown', touch);
      removeEventListener('keydown', touch);
    };
  });

  function choose(next) {
    view = next;
    usual = next;
    savePref('maison-calendrier-vue', next);
    if (next !== 'mois') anchor = today;
  }

  function toggle(key) {
    const next = new Set(hidden);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    hidden = next;
    savePref('maison-calendrier-masques', JSON.stringify([...next]));
  }

  const loc = $derived(locale());
  const fmt = (day, options) => dateOf(day).toLocaleDateString(loc, options);
  const title = $derived.by(() => {
    if (view === 'jour') return fmt(anchor, { weekday: 'long', day: 'numeric', month: 'long' });
    if (view === 'mois') return fmt(firstOfMonth(anchor), { month: 'long', year: 'numeric' });
    const last = addDays(look.from, look.days - 1);
    const sameMonth = look.from.slice(0, 7) === last.slice(0, 7);
    return `${fmt(look.from, sameMonth ? { day: 'numeric' } : { day: 'numeric', month: 'short' })} → ${fmt(last, { day: 'numeric', month: 'short' })}`;
  });
  const clockText = $derived(now.toLocaleTimeString(loc, { hour: '2-digit', minute: '2-digit' }));
  const dateText = $derived(now.toLocaleDateString(loc, { weekday: 'long', day: 'numeric', month: 'long' }));
  const weekdays = $derived(daysOf('2026-11-30', 7).map((d) => fmt(d, { weekday: 'short' }).replace('.', '')));

  function hours(e) {
    if (e.hour && e.endHour && e.endHour !== e.hour) return `${e.hour} → ${e.endHour}`;
    if (e.hour) return e.hour;
    if (e.continues && e.endHour) return t('calendrier.jusqu_a', { h: e.endHour });
    return t('calendrier.journee');
  }

  function when(e) {
    if (e.all_day) {
      const last = addDays(e.end, -1);
      return last === e.start ? fmt(e.start, { weekday: 'long', day: 'numeric', month: 'long' }) : t('calendrier.du_au', { du: fmt(e.start, { day: 'numeric', month: 'long' }), au: fmt(last, { day: 'numeric', month: 'long' }) });
    }
    const d1 = e.start.slice(0, 10);
    const d2 = e.end.slice(0, 10);
    const day = fmt(d1, { weekday: 'long', day: 'numeric', month: 'long' });
    if (d1 === d2) return `${day}, ${e.start.slice(11, 16)} → ${e.end.slice(11, 16)}`;
    return `${day}, ${e.start.slice(11, 16)} → ${fmt(d2, { day: 'numeric', month: 'short' })} ${e.end.slice(11, 16)}`;
  }

  const present = $derived(calendarPresent(hub.drivers));
  const MAX_IN_CELL = 3;
</script>

<div class="cal" data-view={view}>
  <header class="top">
    <div class="now">
      <b class="clock num">{clockText}</b>
      <span class="date">{dateText}</span>
    </div>
    {#if w && value(w, 'temperature') != null}
      <a class="weather" href="#/dehors" title={current.label}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d={current.icon} /></svg>
        <b class="num">{num(value(w, 'temperature'))}°</b>
        <small class="muted num">{num(value(w, 'today_max'))}° / {num(value(w, 'today_min'))}°</small>
      </a>
    {/if}
    <div class="nav">
      <div class="seg" role="group" aria-label={t('calendrier.vue')}>
        {#each VIEWS as v (v)}
          <button class:on={view === v} onclick={() => choose(v)}>{t(`calendrier.vues.${v}`)}</button>
        {/each}
      </div>
      <div class="arrows">
        <button class="round" onclick={() => (anchor = step(view, anchor, -1))} aria-label={t('calendrier.avant')}><Icon name="chevron-left" size={24} /></button>
        <button class="go-today" onclick={() => (anchor = today)} disabled={view !== 'mois' ? anchor === today : firstOfMonth(anchor) === firstOfMonth(today)}>{t('calendrier.aujourdhui')}</button>
        <button class="round" onclick={() => (anchor = step(view, anchor, 1))} aria-label={t('calendrier.apres')}><Icon name="chevron-right" size={24} /></button>
      </div>
    </div>
  </header>

  <div class="sub">
    <h1 class="period">{title}</h1>
    {#if calendars.length > 1}
      <ul class="legend" aria-label={t('calendrier.legende')}>
        {#each calendars as c (c.key)}
          <li>
            <button class:off={hidden.has(c.key)} style:--c={c.color} onclick={() => toggle(c.key)} aria-pressed={!hidden.has(c.key)}>
              <span class="dot"></span>{c.name}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>

  {#if !present}
    <section class="card empty">
      <Icon name="calendar" size={28} />
      <p>{t('calendrier.aucun')}</p>
    </section>
  {:else}
    {#each missing as c (`${c.instance}:${c.id}`)}
      <a class="notice" href="#/systeme"><Icon name="info" size={18} />{t('calendrier.adresse_a_donner', { nom: c.name })}</a>
    {/each}
    {#each unread as c (`${c.instance}:${c.id}`)}
      <p class="notice"><Icon name="warning" size={18} />{c.problem ?? t('systeme.calendrier.illisible', { nom: c.name })}</p>
    {/each}
    {#if error}<p class="notice"><Icon name="offline" size={18} />{t('calendrier.erreur', { erreur: error })}</p>{/if}

    {#if view === 'mois'}
      <section class="month" style:--rows={look.days / 7}>
        {#each weekdays as name (name)}<div class="wd">{name}</div>{/each}
        {#each shownDays as day (day)}
          {@const list = perDay.get(day) ?? []}
          <button
            class="cell"
            class:today={day === today}
            class:other={day.slice(0, 7) !== firstOfMonth(anchor).slice(0, 7)}
            class:past={day < today}
            onclick={() => { anchor = day; view = 'jour'; }}
            aria-label={fmt(day, { weekday: 'long', day: 'numeric', month: 'long' })}
          >
            <span class="n num">{Number(day.slice(8))}</span>
            {#if holidays.get(day)}<span class="hol">{holidays.get(day)}</span>{/if}
            {#each list.slice(0, MAX_IN_CELL) as e (e.key)}
              <span class="mini" class:allday={e.allDay} style:--c={e.color}>
                {#if !e.allDay}<i class="dot"></i><span class="num">{e.hour}</span>{/if}
                <span class="name">{e.name}</span>
              </span>
            {/each}
            {#if list.length > MAX_IN_CELL}<span class="more">{t('calendrier.et_n', { n: list.length - MAX_IN_CELL })}</span>{/if}
          </button>
        {/each}
      </section>
    {:else}
      <section class="days" class:single={view === 'jour'}>
        {#each shownDays as day (day)}
          {@const list = perDay.get(day) ?? []}
          {@const f = forecast.get(day)}
          <div class="day" class:today={day === today}>
            <div class="head">
              <span class="wdname">{day === today ? t('calendrier.aujourdhui') : fmt(day, { weekday: view === 'jour' ? 'long' : 'short' })}</span>
              <b class="dn num">{Number(day.slice(8))}</b>
              {#if f}
                {@const sk = weatherOf(f.code, true)}
                <span class="fc" title={sk.label}>
                  <svg viewBox="0 0 24 24" aria-hidden="true"><path d={sk.icon} /></svg>
                  <span class="num">{num(f.max)}°<small>{num(f.min)}°</small></span>
                </span>
              {/if}
            </div>
            {#if holidays.get(day)}<span class="hol">{holidays.get(day)}</span>{/if}
            <ul class="events">
              {#each list as e (e.key)}
                <li>
                  <button class="ev" class:allday={e.allDay} class:over={e.over} style:--c={e.color} onclick={() => (open = e)}>
                    {#if !e.allDay}<span class="hour num">{hours(e)}</span>{/if}
                    <span class="name">{e.name}</span>
                    {#if e.allDay && e.continues && e.endHour}<span class="hour num">{hours(e)}</span>{/if}
                    {#if e.location && view === 'jour'}<span class="place"><Icon name="map" size={14} />{e.location}</span>{/if}
                    {#if view === 'jour'}<span class="who">{e.calendarName}</span>{/if}
                  </button>
                </li>
              {:else}
                {#if view === 'jour'}<li class="nothing muted">{t('calendrier.rien_ce_jour')}</li>{/if}
              {/each}
            </ul>
          </div>
        {/each}
      </section>
    {/if}
  {/if}
</div>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') open = null; }} />

{#if open}
  <button class="scrim" aria-label={t('calendrier.fermer')} onclick={() => (open = null)}></button>
  <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="cal-event" style:--c={open.color}>
    <span class="band"></span>
    <h2 id="cal-event">{open.name}</h2>
    <p class="when"><Icon name="clock" size={18} />{when(open)}</p>
    {#if open.location}<p class="when"><Icon name="map" size={18} />{open.location}</p>{/if}
    <p class="when"><span class="dot"></span>{open.calendarName}</p>
    <button class="close" onclick={() => (open = null)}>{t('calendrier.fermer')}</button>
  </div>
{/if}

<style>
  /* The whole screen: the days stretch down to its foot. */
  .cal {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: calc(100dvh - 150px);
  }

  .days,
  .month {
    flex: 1;
  }

  .top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px 24px;
  }

  .now {
    display: grid;
    line-height: 1.05;
  }

  .clock {
    font-size: clamp(40px, 5.2vw, 68px);
    font-weight: 750;
    letter-spacing: -0.03em;
  }

  .date {
    font-size: clamp(16px, 1.6vw, 22px);
    font-weight: 600;
    color: var(--ink-2);
  }

  .date::first-letter,
  .period::first-letter,
  .wdname::first-letter,
  .wd::first-letter {
    text-transform: uppercase;
  }

  .weather {
    display: grid;
    grid-template-columns: auto auto;
    grid-template-rows: auto auto;
    align-items: center;
    column-gap: 10px;
    padding: 8px 16px 8px 12px;
    border-radius: var(--r-md);
    background: var(--surface);
    box-shadow: var(--shadow);
    color: inherit;
    text-decoration: none;
  }

  .weather svg {
    grid-row: span 2;
    width: 40px;
    height: 40px;
    fill: var(--sun);
  }

  .weather b {
    font-size: 26px;
    font-weight: 700;
  }

  .weather small {
    font-size: 13px;
  }

  .nav {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-left: auto;
  }

  .seg {
    display: inline-flex;
    padding: 4px;
    background: var(--surface-2);
    border-radius: 999px;
    gap: 2px;
  }

  .seg button {
    border: 0;
    background: none;
    border-radius: 999px;
    padding: 10px 18px;
    font-size: 15px;
    font-weight: 650;
    color: var(--ink-3);
    cursor: pointer;
    min-height: 44px;
  }

  .seg button.on {
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow);
  }

  .arrows {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .round,
  .go-today {
    border: 0;
    min-width: 48px;
    height: 48px;
    border-radius: 999px;
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .go-today {
    padding: 0 18px;
    font-size: 15px;
    font-weight: 650;
  }

  .go-today:disabled {
    box-shadow: none;
    background: var(--surface-2);
    color: var(--ink-3);
  }

  .sub {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 20px;
  }

  .period {
    font-size: clamp(20px, 2vw, 26px);
    font-weight: 700;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .legend button {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 0;
    padding: 8px 14px;
    min-height: 40px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--c) 14%, var(--surface));
    color: var(--ink);
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
  }

  .legend button.off {
    background: var(--surface-2);
    color: var(--ink-3);
    text-decoration: line-through;
  }

  .dot {
    width: 10px;
    height: 10px;
    flex: none;
    border-radius: 50%;
    background: var(--c);
  }

  .legend .off .dot {
    background: var(--ink-3);
    opacity: 0.4;
  }

  .notice {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    padding: 10px 14px;
    border-radius: var(--r-sm);
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-size: 14px;
    font-weight: 550;
    text-decoration: none;
  }

  .empty {
    display: grid;
    justify-items: center;
    gap: 10px;
    padding: 40px 20px;
    color: var(--ink-3);
    text-align: center;
  }

  /* ---- day and week: one column per day ---- */
  .days {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 10px;
    align-items: stretch;
  }

  .days.single {
    grid-template-columns: minmax(0, 760px);
    justify-content: center;
  }

  .day {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 240px;
    padding: 12px 10px;
    border-radius: var(--r-md);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .day.today {
    background: color-mix(in srgb, var(--cool) 7%, var(--surface));
    box-shadow: 0 0 0 2px var(--cool), var(--shadow);
  }

  .head {
    display: grid;
    grid-template-columns: 1fr auto;
    grid-template-areas: 'wd fc' 'dn fc';
    align-items: center;
    padding: 0 4px;
  }

  .wdname {
    grid-area: wd;
    font-size: 15px;
    font-weight: 650;
    color: var(--ink-3);
  }

  .today .wdname {
    color: var(--cool);
  }

  .dn {
    grid-area: dn;
    font-size: 30px;
    font-weight: 750;
    line-height: 1.05;
  }

  .fc {
    grid-area: fc;
    display: grid;
    justify-items: end;
    font-size: 13px;
    font-weight: 650;
  }

  .fc svg {
    width: 26px;
    height: 26px;
    fill: var(--ink-3);
  }

  .fc small {
    margin-left: 3px;
    color: var(--ink-3);
    font-weight: 500;
  }

  .hol {
    align-self: flex-start;
    padding: 3px 9px;
    border-radius: 999px;
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-size: 12px;
    font-weight: 650;
  }

  .events {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .ev {
    display: grid;
    gap: 2px;
    width: 100%;
    border: 0;
    padding: 10px 12px;
    border-radius: var(--r-sm);
    background: color-mix(in srgb, var(--c) 16%, var(--surface));
    color: var(--ink);
    text-align: left;
    cursor: pointer;
    font: inherit;
  }

  .ev.allday {
    background: var(--c);
    color: #fff;
  }

  .ev.over {
    opacity: 0.45;
  }

  .ev .hour {
    font-size: 14px;
    font-weight: 700;
    color: color-mix(in srgb, var(--c) 70%, var(--ink));
  }

  .ev.allday .hour {
    color: inherit;
    opacity: 0.9;
  }

  .ev .name {
    font-size: 16.5px;
    font-weight: 650;
    line-height: 1.25;
    overflow-wrap: anywhere;
  }

  .place,
  .who {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 13px;
    color: var(--ink-2);
  }

  .ev.allday .place,
  .ev.allday .who {
    color: inherit;
  }

  .single .day {
    padding: 18px;
    gap: 12px;
  }

  .single .dn {
    font-size: 40px;
  }

  .single .ev {
    grid-template-columns: 130px 1fr;
    column-gap: 14px;
    padding: 14px 16px;
  }

  .single .ev .hour {
    grid-row: span 3;
    font-size: 17px;
  }

  .single .ev.allday {
    grid-template-columns: 1fr;
  }

  .single .ev .name {
    font-size: 19px;
  }

  .nothing {
    padding: 20px 4px;
    font-size: 16px;
  }

  /* ---- month: whole weeks, Monday first ---- */
  .month {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    grid-template-rows: auto repeat(var(--rows), minmax(110px, 1fr));
    gap: 6px;
  }

  .wd {
    padding: 0 8px 2px;
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-3);
  }

  .cell {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 3px;
    min-width: 0;
    border: 0;
    padding: 6px;
    border-radius: var(--r-sm);
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
    text-align: left;
    cursor: pointer;
    font: inherit;
    overflow: hidden;
  }

  .cell.other {
    background: var(--surface-2);
    box-shadow: none;
    opacity: 0.7;
  }

  .cell.past .n {
    color: var(--ink-3);
  }

  .cell.today {
    box-shadow: 0 0 0 2px var(--cool), var(--shadow);
  }

  .cell .n {
    font-size: 16px;
    font-weight: 700;
    padding: 0 2px;
  }

  .cell.today .n {
    color: var(--cool);
  }

  .cell .hol {
    font-size: 11px;
    padding: 1px 6px;
  }

  .mini {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    font-size: 12.5px;
    line-height: 1.3;
    white-space: nowrap;
  }

  .mini .dot {
    width: 8px;
    height: 8px;
  }

  .mini .num {
    font-weight: 700;
    color: var(--ink-2);
  }

  .mini .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mini.allday {
    padding: 1px 6px;
    border-radius: 6px;
    background: var(--c);
    color: #fff;
    font-weight: 600;
  }

  .more {
    font-size: 12px;
    font-weight: 650;
    color: var(--ink-3);
    padding: 0 2px;
  }

  /* ---- an event, told in full ---- */
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 50;
    border: 0;
    background: rgb(10 14 22 / 50%);
  }

  .sheet {
    position: fixed;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    z-index: 51;
    width: min(460px, calc(100vw - 32px));
    display: grid;
    gap: 12px;
    padding: 0 26px 20px;
    overflow: hidden;
    border-radius: var(--r-xl);
    background: var(--surface);
    box-shadow: var(--shadow-lift);
  }

  .band {
    height: 12px;
    margin: 0 -26px 6px;
    background: var(--c);
  }

  .sheet h2 {
    font-size: 24px;
    font-weight: 750;
    line-height: 1.2;
  }

  .sheet .when {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 16px;
    color: var(--ink-2);
  }

  .sheet .when :first-child {
    flex: none;
  }

  .close {
    justify-self: end;
    border: 0;
    margin-top: 6px;
    padding: 12px 22px;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--ink);
    font-size: 15px;
    font-weight: 650;
    cursor: pointer;
  }

  /* A phone: the week becomes a list of days. */
  @media (max-width: 820px) {
    .days {
      grid-template-columns: minmax(0, 1fr);
    }

    .day {
      min-height: 0;
    }

    .head {
      grid-template-columns: auto auto 1fr;
      grid-template-areas: 'wd dn fc';
      gap: 8px;
    }

    .dn {
      font-size: 22px;
    }

    .month {
      grid-template-rows: auto repeat(var(--rows), minmax(64px, auto));
      gap: 3px;
    }

    .mini .name,
    .mini .num,
    .cell .hol {
      display: none;
    }

    .mini {
      display: inline-flex;
    }

    .nav {
      margin-left: 0;
    }
  }
</style>
