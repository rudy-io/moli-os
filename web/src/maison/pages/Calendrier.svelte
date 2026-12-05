<script>
  import { onMount } from 'svelte';
  import { hub, home, value, num, readPref, savePref } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { weatherOf } from '../lib/icons.js';
  import { sky, watchSky, days as forecastDays } from '../lib/sky.svelte.js';
  import { calendarPresent } from '../lib/calendars.js';
  import { VIEWS, dayOf, dateOf, addDays, span, step, legend, byDay, holidaysOf, daysOf, waiting, readHiddenCalendars, firstOfMonth, timed, lanes, hoursShown } from '../lib/agenda.js';
  import Icon from '../ui/Icon.svelte';

  /** « Calendrier »: the family's days, read from across the room (the
   *  wall's page). It fills the screen, never scrolls: a week is eight
   *  squares (seven days and the next week), a day is a schedule with a
   *  column per person, a month is the month. A colour per calendar; a tap
   *  on an event tells the rest. Read only (`/api/agenda`). */
  const REFRESH = 5 * 60_000;
  // Left alone this long, the page comes back to today in its usual view.
  const IDLE = 3 * 60_000;
  const MAX_IN_CELL = 3;
  const MAX_NEXT = 6;

  let now = $state(new Date());
  const today = $derived(dayOf(now));
  const pad = (n) => String(n).padStart(2, '0');
  const nowText = $derived(`${today}T${pad(now.getHours())}:${pad(now.getMinutes())}`);
  const nowMinutes = $derived(now.getHours() * 60 + now.getMinutes());

  let usual = $state(VIEWS.includes(readPref('maison-calendrier-vue', '')) ? readPref('maison-calendrier-vue', '') : 'semaine');
  let view = $state(usual);
  let anchor = $state(dayOf(new Date()));
  let hidden = $state(readHiddenCalendars(readPref('maison-calendrier-masques', null)));
  let data = $state(null);
  let error = $state('');
  let open = $state(null);

  const look = $derived(span(view, anchor));
  // The week also asks for the next one, for its eighth square.
  const asking = $derived(view === 'semaine' ? { from: look.from, days: look.days + 7 } : look);
  const shownDays = $derived(daysOf(look.from, look.days));
  const nextDays = $derived(view === 'semaine' ? daysOf(addDays(look.from, 7), 7) : []);
  const calendars = $derived(legend(data?.calendars));
  const perDay = $derived(byDay(data, [...shownDays, ...nextDays], hidden, nowText));
  const holidays = $derived(holidaysOf(data));
  const missing = $derived(waiting(data?.calendars));
  const unread = $derived((data?.calendars ?? []).filter((c) => !c.read && !(c.online && c.address === false)));

  // How many events each calendar has on the page, for its chip.
  const counts = $derived.by(() => {
    const seen = new Map();
    for (const day of shownDays) {
      for (const e of perDay.get(day) ?? []) {
        const key = `${e.instance}:${e.calendar}`;
        if (!seen.has(key)) seen.set(key, new Set());
        seen.get(key).add(e.key);
      }
    }
    return new Map([...seen].map(([k, s]) => [k, s.size]));
  });

  // The forecast's days, by date.
  const forecast = $derived(new Map(forecastDays(sky.forecast).map((d) => [d.date, d])));
  const w = $derived(home.config?.outdoor?.weather);
  const daylight = $derived(value(w, 'daylight') !== false);
  const current = $derived(weatherOf(value(w, 'weather_code'), daylight));

  let asked = 0;
  async function load() {
    const ask = ++asked;
    const { from, days } = asking;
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
    void asking.from;
    void asking.days;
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
  const short = (day) => fmt(day, { weekday: 'short' }).replace('.', '');
  const title = $derived.by(() => {
    if (view === 'jour') return fmt(anchor, { weekday: 'long', day: 'numeric', month: 'long' });
    if (view === 'mois') return fmt(firstOfMonth(anchor), { month: 'long', year: 'numeric' });
    const last = addDays(look.from, look.days - 1);
    const sameMonth = look.from.slice(0, 7) === last.slice(0, 7);
    return t('calendrier.du_au', { du: fmt(look.from, sameMonth ? { day: 'numeric' } : { day: 'numeric', month: 'short' }), au: fmt(last, { day: 'numeric', month: 'short' }) });
  });
  const clockText = $derived(now.toLocaleTimeString(loc, { hour: '2-digit', minute: '2-digit' }));
  const dateText = $derived(now.toLocaleDateString(loc, { weekday: 'long', day: 'numeric', month: 'long' }));
  const weekdays = $derived(daysOf('2026-11-30', 7).map((d) => fmt(d, { weekday: 'long' })));
  const atToday = $derived(view === 'mois' ? firstOfMonth(anchor) === firstOfMonth(today) : anchor === today);

  function hours(e) {
    if (e.hour && e.endHour && e.endHour !== e.hour) return t('calendrier.de_a', { de: e.hour, a: e.endHour });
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
    if (d1 === d2) return `${day}, ${t('calendrier.de_a', { de: e.start.slice(11, 16), a: e.end.slice(11, 16) })}`;
    return t('calendrier.du_au', { du: `${day} ${e.start.slice(11, 16)}`, au: `${fmt(d2, { day: 'numeric', month: 'short' })} ${e.end.slice(11, 16)}` });
  }

  const initial = (name) => (name ?? '?').trim().charAt(0).toUpperCase();
  const count = (n) => (n ? t('calendrier.evenements', { count: n }) : t('calendrier.rien'));

  // The next week, in one square: its events in order, a few of them.
  const nextList = $derived(
    nextDays.flatMap((day) => (perDay.get(day) ?? []).filter((e) => !e.continues).map((e) => ({ ...e, day }))),
  );

  // The day: the day events along the top, then one column per calendar
  // with a timed event, on a timeline.
  const dayList = $derived(view === 'jour' ? (perDay.get(anchor) ?? []) : []);
  const dayBand = $derived(dayList.filter((e) => e.all_day));
  const dayTimed = $derived(timed(dayList));
  const range = $derived(hoursShown(dayTimed));
  const dayColumns = $derived(
    calendars
      .filter((c) => !hidden.has(c.key))
      .map((c) => ({ ...c, events: lanes(dayTimed.filter((e) => `${e.instance}:${e.calendar}` === c.key)) }))
      .filter((c) => c.events.length),
  );
  const at = (m) => `${((m - range.first) / (range.last - range.first)) * 100}%`;
  const hourMarks = $derived(Array.from({ length: (range.last - range.first) / 60 + 1 }, (_, i) => range.first + i * 60));

  const present = $derived(calendarPresent(hub.drivers));
</script>

<div class="cal" data-view={view}>
  <header class="top">
    <div class="now">
      <h1 class="date">{dateText}</h1>
      <b class="clock num">{clockText}</b>
      {#if w && value(w, 'temperature') != null}
        <a class="weather" href="#/dehors" title={current.label}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d={current.icon} /></svg>
          <b class="num">{num(value(w, 'temperature'))}°</b>
        </a>
      {/if}
    </div>
    <nav class="nav" aria-label={t('calendrier.vue')}>
      <div class="seg" role="group">
        {#each VIEWS as v (v)}
          <button class:on={view === v} onclick={() => choose(v)}>{t(`calendrier.vues.${v}`)}</button>
        {/each}
      </div>
      <span class="period">{title}</span>
      <div class="arrows">
        <button class="round" onclick={() => (anchor = step(view, anchor, -1))} aria-label={t('calendrier.avant')}><Icon name="chevron-left" size={26} /></button>
        <button class="go-today" onclick={() => (anchor = today)} disabled={atToday}>{t('calendrier.aujourdhui')}</button>
        <button class="round" onclick={() => (anchor = step(view, anchor, 1))} aria-label={t('calendrier.apres')}><Icon name="chevron-right" size={26} /></button>
      </div>
    </nav>
  </header>

  {#if calendars.length > 1}
    <ul class="people" aria-label={t('calendrier.legende')}>
      {#each calendars as c (c.key)}
        <li>
          <button class:off={hidden.has(c.key)} style:--c={c.color} onclick={() => toggle(c.key)} aria-pressed={!hidden.has(c.key)}>
            <span class="who" aria-hidden="true">{initial(c.name)}</span>
            <span class="pname">{c.name}</span>
            <span class="pcount num">{counts.get(c.key) ?? 0}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  {#each missing as c (`${c.instance}:${c.id}`)}
    <a class="notice" href="#/systeme"><Icon name="info" size={18} />{t('calendrier.adresse_a_donner', { nom: c.name })}</a>
  {/each}
  {#each unread as c (`${c.instance}:${c.id}`)}
    <p class="notice"><Icon name="warning" size={18} />{c.problem ?? t('systeme.calendrier.illisible', { nom: c.name })}</p>
  {/each}
  {#if error}<p class="notice"><Icon name="offline" size={18} />{t('calendrier.erreur', { erreur: error })}</p>{/if}

  {#if !present}
    <section class="board empty">
      <Icon name="calendar" size={32} />
      <p>{t('calendrier.aucun')}</p>
    </section>
  {:else if view === 'semaine'}
    <section class="board week">
      {#each shownDays as day (day)}
        {@const list = perDay.get(day) ?? []}
        {@const f = forecast.get(day)}
        <div class="square" class:today={day === today}>
          <div class="head">
            <div class="title">
              <span class="dname">{short(day)}</span>
              <b class="dnum num">{Number(day.slice(8))}</b>
            </div>
            {#if f}
              {@const sk = weatherOf(f.code, true)}
              <span class="fc" title={sk.label}>
                <svg viewBox="0 0 24 24" aria-hidden="true"><path d={sk.icon} /></svg>
                <span class="num">{num(f.max)}°</span>
              </span>
            {/if}
            <span class="count">{holidays.get(day) ?? count(list.length)}</span>
          </div>
          <ul class="events">
            {#each list as e (e.key)}
              <li>
                <button class="ev" class:allday={e.allDay} class:over={e.over} style:--c={e.color} onclick={() => (open = e)}>
                  <span class="txt">
                    <span class="name">{e.name}</span>
                    <span class="hour num">{hours(e)}</span>
                  </span>
                  <span class="who" aria-hidden="true">{initial(e.calendarName)}</span>
                </button>
              </li>
            {/each}
          </ul>
        </div>
      {/each}
      <div class="square next">
        <div class="head">
          <div class="title"><b class="dname-next">{t('calendrier.semaine_prochaine')}</b></div>
          <span class="count">{t('calendrier.du_au', { du: fmt(nextDays[0], { day: 'numeric', month: 'short' }), au: fmt(nextDays[6], { day: 'numeric', month: 'short' }) })}</span>
        </div>
        <ul class="soon">
          {#each nextList.slice(0, MAX_NEXT) as e (`${e.key}:${e.day}`)}
            <li>
              <button style:--c={e.color} onclick={() => (open = e)}>
                <span class="sday">{short(e.day)} {Number(e.day.slice(8))}</span>
                <i class="dot"></i>
                <span class="sname">{e.name}</span>
              </button>
            </li>
          {:else}
            <li class="muted">{t('calendrier.rien')}</li>
          {/each}
          {#if nextList.length > MAX_NEXT}<li class="more">{t('calendrier.et_n', { n: nextList.length - MAX_NEXT })}</li>{/if}
        </ul>
      </div>
    </section>
  {:else if view === 'jour'}
    {@const f = forecast.get(anchor)}
    <section class="board day">
      <div class="dayhead">
        <div class="title">
          <span class="dname">{fmt(anchor, { weekday: 'long' })}</span>
          <b class="dnum num" class:circle={anchor === today}>{Number(anchor.slice(8))}</b>
        </div>
        {#if holidays.get(anchor)}<span class="hol">{holidays.get(anchor)}</span>{/if}
        {#each dayBand as e (e.key)}
          <button class="ev band" style:--c={e.color} onclick={() => (open = e)}>
            <span class="who" aria-hidden="true">{initial(e.calendarName)}</span>
            <span class="name">{e.name}</span>
          </button>
        {/each}
        {#if f}
          {@const sk = weatherOf(f.code, true)}
          <span class="fc big" title={sk.label}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d={sk.icon} /></svg>
            <span class="num">{num(f.max)}°<small>{num(f.min)}°</small></span>
          </span>
        {/if}
      </div>
      {#if dayColumns.length}
        <div class="cols" style:--n={dayColumns.length}>
          <div class="colhead gutter"></div>
          {#each dayColumns as c (c.key)}
            <div class="colhead" style:--c={c.color}><span class="who">{initial(c.name)}</span>{c.name}</div>
          {/each}
          <div class="timeline">
            {#each hourMarks as m (m)}
              <div class="mark" style:top={at(m)}><span class="num">{pad(m / 60)}:00</span></div>
            {/each}
            {#if anchor === today && nowMinutes >= range.first && nowMinutes <= range.last}
              <div class="nowline" style:top={at(nowMinutes)}></div>
            {/if}
            <div class="lanes">
              {#each dayColumns as c (c.key)}
                <div class="col">
                  {#each c.events as e (e.key)}
                    <button
                      class="ev slot"
                      class:over={e.over}
                      class:short={e.to - e.from < 75}
                      style:--c={e.color}
                      style:top={at(e.from)}
                      style:height={`calc(${at(e.to)} - ${at(e.from)} - 3px)`}
                      style:left={`calc(${(e.lane / e.lanes) * 100}% + 3px)`}
                      style:width={`calc(${100 / e.lanes}% - 6px)`}
                      onclick={() => (open = e)}
                    >
                      <span class="name">{e.name}</span>
                      <span class="hour num">{hours(e)}</span>
                      {#if e.location}<span class="place">{e.location}</span>{/if}
                    </button>
                  {/each}
                </div>
              {/each}
            </div>
          </div>
        </div>
      {:else}
        <p class="nothing">{t('calendrier.rien_ce_jour')}</p>
      {/if}
    </section>
  {:else}
    <section class="board month" style:--rows={look.days / 7}>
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
          <span class="cellhead">
            <b class="n num">{Number(day.slice(8))}</b>
            {#if holidays.get(day)}<span class="hol">{holidays.get(day)}</span>{/if}
            {#if list.length > MAX_IN_CELL}<span class="plus num">+{list.length - MAX_IN_CELL}</span>{/if}
          </span>
          {#each list.slice(0, MAX_IN_CELL) as e (e.key)}
            <span class="mini" class:allday={e.allDay} style:--c={e.color}>
              {#if !e.allDay}<span class="num">{e.hour}</span>{/if}
              <span class="name">{e.name}</span>
            </span>
          {/each}
        </button>
      {/each}
    </section>
  {/if}
</div>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') open = null; }} />

{#if open}
  <button class="scrim" aria-label={t('calendrier.fermer')} onclick={() => (open = null)}></button>
  <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="cal-event" style:--c={open.color}>
    <div class="sheethead">
      <span class="who big" aria-hidden="true">{initial(open.calendarName)}</span>
      <h2 id="cal-event">{open.name}</h2>
    </div>
    <p class="when"><Icon name="clock" size={20} />{when(open)}</p>
    {#if open.location}<p class="when"><Icon name="map" size={20} />{open.location}</p>{/if}
    <p class="when"><Icon name="calendar" size={20} />{open.calendarName}</p>
    <button class="close" onclick={() => (open = null)}>{t('calendrier.fermer')}</button>
  </div>
{/if}

<style>
  /* The whole screen, never more: the board takes what the header leaves. */
  .cal {
    --gap: 16px;
    display: flex;
    flex-direction: column;
    gap: var(--gap);
    height: calc(100dvh - 52px);
    min-height: 560px;
  }

  .date::first-letter,
  .dname::first-letter,
  .wd::first-letter,
  .period::first-letter {
    text-transform: uppercase;
  }

  /* ---- the header: today, then where we look ---- */
  .top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px 28px;
  }

  .now {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 6px 22px;
  }

  .date {
    margin: 0;
    font-size: clamp(28px, 2.6vw, 44px);
    font-weight: 760;
    letter-spacing: -0.02em;
    line-height: 1.05;
  }

  .clock {
    font-size: clamp(28px, 2.6vw, 44px);
    font-weight: 500;
    letter-spacing: -0.02em;
    color: var(--ink-2);
  }

  .weather {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    align-self: center;
    color: inherit;
    text-decoration: none;
  }

  .weather svg {
    width: 36px;
    height: 36px;
    fill: var(--sun);
  }

  .weather b {
    font-size: clamp(22px, 2vw, 32px);
    font-weight: 650;
  }

  .nav {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px 16px;
    margin-left: auto;
  }

  .period {
    font-size: 18px;
    font-weight: 650;
    color: var(--ink-2);
    min-width: 9ch;
    text-align: right;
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
    padding: 0 22px;
    min-height: 48px;
    font: inherit;
    font-size: 17px;
    font-weight: 650;
    color: var(--ink-3);
    cursor: pointer;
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
    min-width: 56px;
    height: 56px;
    border-radius: 999px;
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
    display: grid;
    place-items: center;
    cursor: pointer;
    font: inherit;
  }

  .go-today {
    padding: 0 22px;
    font-size: 17px;
    font-weight: 650;
  }

  .go-today:disabled {
    box-shadow: none;
    background: var(--surface-2);
    color: var(--ink-3);
    cursor: default;
  }

  /* ---- the people: one chip each, across the whole width ---- */
  .people {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .people button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 52px;
    border: 0;
    padding: 6px 16px 6px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--c) 22%, var(--surface));
    color: var(--ink);
    font: inherit;
    cursor: pointer;
  }

  .pname {
    flex: 1;
    min-width: 0;
    text-align: left;
    font-size: 18px;
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pcount {
    font-size: 16px;
    font-weight: 600;
    color: var(--ink-2);
  }

  .people button.off {
    background: var(--surface-2);
    color: var(--ink-3);
  }

  .people .off .who {
    background: var(--ink-3);
    opacity: 0.45;
  }

  .people .off .pname {
    text-decoration: line-through;
  }

  /* A person's mark: their initial on their colour. */
  .who {
    display: grid;
    place-items: center;
    flex: none;
    width: 30px;
    height: 30px;
    border-radius: 50%;
    background: var(--c);
    color: #fff;
    font-size: 15px;
    font-weight: 750;
    line-height: 1;
  }

  .people .who {
    width: 38px;
    height: 38px;
    font-size: 18px;
  }

  .notice {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    padding: 10px 16px;
    border-radius: var(--r-sm);
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-size: 15px;
    font-weight: 550;
    text-decoration: none;
  }

  /* ---- the board: one surface, lines between the days ---- */
  .board {
    flex: 1;
    min-height: 0;
    border-radius: var(--r-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .empty {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 12px;
    padding: 40px;
    color: var(--ink-3);
    text-align: center;
    font-size: 18px;
  }

  .week {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    grid-template-rows: repeat(2, minmax(0, 1fr));
    gap: 1px;
    background: var(--line);
  }

  .square {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-height: 0;
    padding: 16px 14px 12px;
    background: var(--surface);
  }

  .head {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    row-gap: 2px;
    padding: 0 4px;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .dname {
    font-size: clamp(22px, 1.6vw, 28px);
    font-weight: 650;
  }

  .dnum {
    display: grid;
    place-items: center;
    min-width: 1.6em;
    height: 1.6em;
    font-size: clamp(22px, 1.6vw, 28px);
    font-weight: 700;
    line-height: 1;
  }

  .today .dnum,
  .dnum.circle {
    border-radius: 999px;
    background: var(--alert);
    color: #fff;
  }

  .today .dname {
    color: var(--alert);
  }

  .dname-next {
    font-size: clamp(22px, 1.6vw, 28px);
    font-weight: 650;
    line-height: 1.6;
  }

  .count {
    grid-column: 1;
    font-size: 15px;
    font-weight: 550;
    color: var(--ink-3);
  }

  .fc {
    grid-row: span 2;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 17px;
    font-weight: 650;
    color: var(--ink-2);
  }

  .fc svg {
    width: 30px;
    height: 30px;
    fill: var(--ink-3);
  }

  .fc small {
    margin-left: 6px;
    font-weight: 500;
    color: var(--ink-3);
  }

  /* A day's events: as many as fit, the rest a swipe away. */
  .events,
  .soon {
    display: flex;
    flex-direction: column;
    gap: 7px;
    min-height: 0;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
    scrollbar-width: none;
    /* A full square fades out at its foot: there is more, a swipe away. */
    padding-bottom: 18px;
    mask-image: linear-gradient(to bottom, #000 calc(100% - 26px), transparent);
  }

  .ev {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    border: 0;
    padding: 9px 10px 9px 13px;
    border-radius: var(--r-sm);
    background: color-mix(in srgb, var(--c) 24%, var(--surface));
    color: var(--ink);
    text-align: left;
    font: inherit;
    cursor: pointer;
  }

  .ev.allday {
    background: color-mix(in srgb, var(--c) 42%, var(--surface));
  }

  .ev.over {
    opacity: 0.5;
  }

  .txt {
    display: grid;
    flex: 1;
    min-width: 0;
    gap: 1px;
  }

  .ev .name {
    font-size: 17px;
    font-weight: 650;
    line-height: 1.25;
    overflow-wrap: anywhere;
  }

  .ev .hour {
    font-size: 15px;
    font-weight: 500;
    color: var(--ink-2);
  }

  .next {
    background: color-mix(in srgb, var(--ink) 3%, var(--surface));
  }

  .soon button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    border: 0;
    padding: 6px 4px;
    background: none;
    color: var(--ink);
    text-align: left;
    font: inherit;
    cursor: pointer;
  }

  .sday {
    flex: none;
    width: 4.2em;
    font-size: 15px;
    font-weight: 650;
    color: var(--ink-2);
  }

  .sday::first-letter {
    text-transform: uppercase;
  }

  .dot {
    flex: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--c);
  }

  .sname {
    min-width: 0;
    font-size: 16px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .soon .muted,
  .more {
    padding: 6px 4px;
    font-size: 15px;
    color: var(--ink-3);
  }

  .hol {
    padding: 4px 12px;
    border-radius: 999px;
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-size: 15px;
    font-weight: 650;
  }

  /* ---- the day: a schedule, a column per person ---- */
  .day {
    display: flex;
    flex-direction: column;
  }

  .dayhead {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px 14px;
    padding: 16px 20px;
    border-bottom: 1px solid var(--line);
  }

  .dayhead .dname,
  .dayhead .dnum {
    font-size: clamp(26px, 2vw, 34px);
  }

  .ev.band {
    width: auto;
    padding: 6px 16px 6px 6px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--c) 42%, var(--surface));
  }

  .fc.big {
    margin-left: auto;
    font-size: 20px;
  }

  .fc.big svg {
    width: 36px;
    height: 36px;
  }

  .cols {
    --gutter: 72px;
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: var(--gutter) repeat(var(--n), minmax(0, 1fr));
    grid-template-rows: auto minmax(0, 1fr);
  }

  .colhead {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 10px;
    font-size: 19px;
    font-weight: 650;
    border-bottom: 1px solid var(--line);
  }

  .timeline {
    grid-column: 1 / -1;
    position: relative;
    margin: 14px 0 16px;
  }

  .mark {
    position: absolute;
    left: 0;
    right: 0;
    height: 0;
    border-top: 1px solid var(--line);
  }

  .mark span {
    position: absolute;
    left: 10px;
    top: -10px;
    padding-right: 6px;
    background: var(--surface);
    font-size: 14px;
    font-weight: 550;
    color: var(--ink-3);
  }

  .nowline {
    position: absolute;
    left: calc(var(--gutter) - 6px);
    right: 0;
    z-index: 2;
    height: 0;
    border-top: 2px solid var(--alert);
  }

  .nowline::before {
    content: '';
    position: absolute;
    left: -6px;
    top: -7px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--alert);
  }

  .lanes {
    position: absolute;
    inset: 0 0 0 var(--gutter);
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(0, 1fr));
  }

  .col {
    position: relative;
    border-left: 1px solid var(--line);
  }

  .ev.slot {
    position: absolute;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    justify-content: flex-start;
    gap: 1px;
    padding: 6px 10px;
    overflow: hidden;
    min-height: 26px;
  }

  /* An hour or less: the name and the hours on one line. */
  .ev.slot.short {
    flex-direction: row;
    align-items: center;
    gap: 10px;
    padding: 2px 10px;
  }

  .slot.short .name {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .slot.short .hour {
    flex: none;
  }

  .slot.short .place {
    display: none;
  }

  .slot .place {
    font-size: 14px;
    color: var(--ink-2);
  }

  .nothing {
    margin: auto;
    font-size: 22px;
    color: var(--ink-3);
  }

  /* ---- the month: whole weeks, Monday first ---- */
  .month {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    grid-template-rows: auto repeat(var(--rows), minmax(0, 1fr));
    gap: 1px;
    background: var(--line);
  }

  .wd {
    padding: 10px 12px;
    background: var(--surface);
    font-size: 16px;
    font-weight: 650;
    color: var(--ink-3);
  }

  .cell {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 4px;
    min-width: 0;
    min-height: 0;
    border: 0;
    padding: 8px;
    background: var(--surface);
    color: var(--ink);
    text-align: left;
    font: inherit;
    cursor: pointer;
    overflow: hidden;
  }

  .cell.other {
    background: color-mix(in srgb, var(--ink) 4%, var(--surface));
    color: var(--ink-3);
  }

  .cellhead {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .plus {
    margin-left: auto;
    padding: 2px 9px;
    border-radius: 999px;
    background: var(--surface-2);
    font-size: 14px;
    font-weight: 700;
    color: var(--ink-2);
  }

  .cell .n {
    display: grid;
    place-items: center;
    min-width: 32px;
    height: 32px;
    font-size: 19px;
    font-weight: 700;
  }

  .cell.past .n {
    color: var(--ink-3);
  }

  .cell.today .n {
    border-radius: 999px;
    background: var(--alert);
    color: #fff;
  }

  .cell .hol {
    padding: 2px 8px;
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mini {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    flex: none;
    padding: 3px 8px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--c) 24%, var(--surface));
    font-size: 14.5px;
    font-weight: 600;
    line-height: 1.3;
    white-space: nowrap;
  }

  .mini.allday {
    background: color-mix(in srgb, var(--c) 42%, var(--surface));
  }

  .mini .num {
    font-weight: 700;
    color: var(--ink-2);
  }

  .mini .name {
    overflow: hidden;
    text-overflow: ellipsis;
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
    width: min(520px, calc(100vw - 32px));
    display: grid;
    gap: 14px;
    padding: 26px 28px 22px;
    border-radius: var(--r-xl);
    background: color-mix(in srgb, var(--c) 12%, var(--surface));
    box-shadow: var(--shadow-lift);
  }

  .sheethead {
    display: flex;
    align-items: center;
    gap: 14px;
  }

  .who.big {
    width: 48px;
    height: 48px;
    font-size: 22px;
  }

  .sheet h2 {
    margin: 0;
    font-size: 26px;
    font-weight: 750;
    line-height: 1.2;
  }

  .sheet .when {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 0;
    font-size: 18px;
    color: var(--ink-2);
  }

  .sheet .when :global(svg) {
    flex: none;
  }

  .close {
    justify-self: end;
    border: 0;
    margin-top: 6px;
    padding: 14px 26px;
    border-radius: 999px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 17px;
    font-weight: 650;
    cursor: pointer;
  }

  /* A tablet held upright: the week on two columns. */
  @media (max-width: 1100px) {
    .week {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      grid-template-rows: repeat(4, minmax(0, 1fr));
    }
  }

  /* A phone: the page scrolls, the week is a list of days. */
  @media (max-width: 820px) {
    .cal {
      height: auto;
      min-height: 0;
    }

    .nav {
      margin-left: 0;
    }

    .period {
      text-align: left;
    }

    .week {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: none;
    }

    .events {
      overflow: visible;
    }

    .cols {
      min-height: 900px;
    }

    .month {
      grid-template-rows: auto repeat(var(--rows), minmax(64px, auto));
    }

    .mini .name,
    .mini .num,
    .cell .hol {
      display: none;
    }

    .mini {
      padding: 0;
      width: 10px;
      height: 10px;
      border-radius: 50%;
      background: var(--c);
    }
  }
</style>
