<script>
  import { onMount } from 'svelte';
  import { hub, home, value, num, readPref, savePref } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { weatherOf } from '../lib/icons.js';
  import { sky, watchSky, days as forecastDays } from '../lib/sky.svelte.js';
  import { calendarUseful } from '../lib/calendars.js';
  import { VIEWS, dayOf, dateOf, addDays, monday, span, step, legend, byDay, holidaysOf, daysOf, waiting, readHiddenCalendars, firstOfMonth, timed, lanes, hoursShown, people, stripes } from '../lib/agenda.js';
  import Icon from '../ui/Icon.svelte';
  import Proposals from '../ui/Proposals.svelte';
  import { people as household, loadPeople, photoByName } from '../lib/people.svelte.js';
  import { famille, loadFamille, loadHolidays, saveList } from '../lib/famille.svelte.js';
  import { asAgenda, withFamily, FAMILY_CALENDAR, countdowns, schedulesOn, holidayOn, piecesOf, laned, hourOf } from '../lib/famille.js';
  import EventEditor from '../ui/EventEditor.svelte';

  /** « Calendrier »: the family's days, read from across the room (the
   *  wall's page). It fills the screen, never scrolls. The week and the day
   *  are schedules: each event sits at its hours, a line says where now is
   *  (a column per day for the week, Monday first; a column per person for
   *  the day). The month is the month. A colour per calendar; a tap on an
   *  event tells the rest. Read only (`/api/agenda`). */
  const REFRESH = 5 * 60_000;
  // Left alone this long, the page comes back to today in its usual view.
  const IDLE = 3 * 60_000;
  const MAX_IN_CELL = 3;

  let now = $state(new Date());
  const today = $derived(dayOf(now));
  const pad = (n) => String(n).padStart(2, '0');
  const nowText = $derived(`${today}T${pad(now.getHours())}:${pad(now.getMinutes())}`);
  const nowMinutes = $derived(now.getHours() * 60 + now.getMinutes());

  const saved = readPref('maison-calendrier-vue', '');
  const first = VIEWS.includes(saved) ? saved : 'semaine';
  let usual = $state(first);
  let view = $state(first);
  let anchor = $state(dayOf(new Date()));
  let hidden = $state(readHiddenCalendars(readPref('maison-calendrier-masques', null)));
  let data = $state(null);
  let error = $state('');
  let open = $state(null);

  const look = $derived(span(view, anchor));
  const asking = $derived(look);
  const shownDays = $derived(daysOf(look.from, look.days));
  const declared = $derived(withFamily(data?.calendars, t('famille.titre')));
  const calendars = $derived(legend(declared));
  // One chip and one column per person, whatever their number of calendars.
  const persons = $derived(people(calendars));
  const isOff = (p) => p.keys.every((k) => hidden.has(k));
  // The family's own events (made in Moli), in their people's calendars.
  const full = $derived(data ? { ...data, calendars: declared, events: [...(data.events ?? []), ...asAgenda(famille.book?.events, declared)] } : null);
  const perDay = $derived(byDay(full, shownDays, hidden, nowText));
  // The days awaited (the nearest three) and each day's meals.
  const coming = $derived(countdowns(famille.book, today).slice(0, 3));
  const mealOn = (day) => {
    const m = famille.book?.meals?.[day];
    return m ? [m.midi, m.soir].filter(Boolean).join(' · ') : '';
  };
  // Making or changing one of the family's own events: { event?, day, photo? }.
  let editor = $state(null);
  const editorPersons = $derived(persons.filter((p) => p.name.toLowerCase() !== 'famille' && !p.keys.includes(`${FAMILY_CALENDAR.instance}:${FAMILY_CALENDAR.id}`)).map((p) => ({ name: p.name, color: p.color, photo: photo(p.name) })));
  function editMine(e) {
    const mine = famille.book?.events?.find((x) => x.id === e.moli);
    open = null;
    if (mine) editor = { event: mine, day: mine.day };
  }
  const holidays = $derived(holidaysOf(data));
  // Where the children are, week after week (nursery, school…): drawn
  // behind the events, in their person's colour. Never on a public holiday;
  // a school's, never in the school holidays.
  const plainName = (s) => String(s ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').trim().toLowerCase();
  const colorOfPerson = (name) => persons.find((p) => plainName(p.name) === plainName(name))?.color ?? 'var(--ink-3)';
  const awayOn = (day) => schedulesOn(famille.book, day, famille.holidays, holidays).map((s) => ({ ...s, key: `${s.id}:${day}`, color: colorOfPerson(s.person) }));
  // Those who drive the children: the grown-ups, who have an account.
  const adults = $derived(household.list.map((p) => p.name));
  // A day's comings and goings, in a thin rail along the column: where each
  // one is, lightly, and on the road, stronger; the same hours together.
  const piecesOn = (day) => piecesOf(awayOn(day), adults).map((p) => ({ ...p, colors: p.people.map(colorOfPerson) }));
  const pieceTitle = (p) =>
    `${hourOf(p.from)}–${hourOf(p.to)} · ${p.kind === 'ride' ? `🚗 ${p.people.join(', ')}` : p.schedules.map((s) => `${s.icon} ${s.person} · ${s.name}`).join(', ')}`;
  // A piece opened: its schedule, or the choice of one when it has several.
  let choosing = $state(null);
  function openPiece(p) {
    if (p.schedules.length === 1) openAway(p.schedules[0]);
    else choosing = p;
  }
  const schoolOff = (day) => holidayOn(famille.holidays, day);
  // A schedule's day, opened: changed for that day only.
  let away = $state(null);
  let awayStart = $state('');
  let awayEnd = $state('');
  let awayDrop = $state('');
  let awayPick = $state('');
  function openAway(s) {
    choosing = null;
    away = { ...s, color: colorOfPerson(s.person) };
    awayStart = s.start;
    awayEnd = s.end;
    awayDrop = s.drop ?? '';
    awayPick = s.pick ?? '';
  }
  // A child going somewhere by car: who brings them and who fetches them.
  const driven = (s) => s && (s.travel ?? 0) > 0 && !adults.some((a) => plainName(a) === plainName(s.person));
  const awayChanged = $derived(!!away && (awayStart !== away.start || awayEnd !== away.end || awayDrop !== (away.drop ?? '') || awayPick !== (away.pick ?? '')));
  async function changeAway(f) {
    const list = (famille.book?.schedules ?? []).map((x) => (x.id === away.id ? f(structuredClone($state.snapshot(x))) : x));
    try {
      await saveList('horaires', list);
      away = null;
    } catch (e) {
      error = e.message;
    }
  }
  const awayOff = () => changeAway((x) => ({ ...x, off: [...(x.off ?? []), away.day] }));
  const awayHours = () =>
    changeAway((x) => ({ ...x, changed: { ...(x.changed ?? {}), [away.day]: { start: awayStart, end: awayEnd, ...(driven(away) ? { drop: awayDrop, pick: awayPick } : {}) } } }));
  const awayBack = () =>
    changeAway((x) => {
      const changed = { ...(x.changed ?? {}) };
      delete changed[away.day];
      return { ...x, changed };
    });
  const missing = $derived(waiting(data?.calendars));
  const unread = $derived((data?.calendars ?? []).filter((c) => !c.read && !(c.online && c.address === false)));

  // How many events each calendar has on the page, for its chip.
  const counts = $derived.by(() => {
    const seen = new Map();
    for (const day of shownDays) {
      for (const e of perDay.get(day) ?? []) {
        for (const key of e.calendars) {
          if (!seen.has(key)) seen.set(key, new Set());
          seen.get(key).add(e.key);
        }
      }
    }
    const byCalendar = new Map([...seen].map(([k, s]) => [k, s.size]));
    return new Map(persons.map((p) => [p.key, p.keys.reduce((n, k) => n + (byCalendar.get(k) ?? 0), 0)]));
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
    // The people's photos, for their chips (their initial until then).
    if (!household.loaded) loadPeople();
    loadFamille();
    loadHolidays();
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
    // The family's own (events, schedules, meals) may change from a phone.
    const refresh = setInterval(() => {
      load();
      loadFamille();
      loadHolidays();
    }, REFRESH);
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

  function toggle(person) {
    const next = new Set(hidden);
    const off = isOff(person);
    for (const key of person.keys) {
      if (off) next.delete(key);
      else next.add(key);
    }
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
  const atToday = $derived(view === 'mois' ? firstOfMonth(anchor) === firstOfMonth(today) : view === 'semaine' ? monday(anchor) === monday(today) : anchor === today);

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
  const photo = (name) => (household.loaded ? photoByName(name) : null);
  // Several people's event: their colours in bands (`strength` as a lone
  // event's tint), else the event's own colour from the stylesheet.
  const bands = (e, strength) => (e.colors?.length > 1 ? stripes(e.colors, e.over ? 11 : strength) : null);

  // The schedule's columns: the week's days, or the day's people. Along
  // the top, what lasts all day (or goes on from the day before, so a
  // late evening does not stretch the next day back to midnight); below,
  // the timed events at their hours, side by side when they overlap.
  const band = (list) => list.filter((e) => e.all_day || e.continues);
  const placed = (list) => lanes(timed(list.filter((e) => !e.continues)));
  const columns = $derived.by(() => {
    if (view === 'semaine') {
      return shownDays.map((day) => {
        const list = perDay.get(day) ?? [];
        return { key: day, day, today: day === today, past: day < today, band: band(list), events: placed(list), pieces: piecesOn(day) };
      });
    }
    if (view !== 'jour') return [];
    const list = perDay.get(anchor) ?? [];
    return persons
      .filter((p) => !isOff(p))
      .map((p) => {
        // A shared event shows in each of its people's columns.
        const own = list.filter((e) => e.calendars.some((k) => p.keys.includes(k)));
        const mine = laned(piecesOn(anchor).filter((x) => x.people.some((n) => plainName(n) === plainName(p.name))));
        return { ...p, today: anchor === today, past: anchor < today, band: band(own), events: placed(own), pieces: mine };
      })
      .filter((c) => c.band.length || c.events.length || c.pieces.length);
  });
  // Overlapping events step to the right and partly cover each other
  // (the later one on top), wider than an equal share: a name stays
  // readable even when four things happen at once.
  const widthOf = (e) => (e.lanes === 1 ? 1 : Math.min(1.7 / e.lanes, 1 - e.lane / e.lanes));
  const range = $derived(hoursShown(columns.flatMap((c) => [...c.events, ...c.pieces])));
  // The week: a thin bar per lane, side by side; a person's day: one wide
  // bar, with its icon.
  const railOf = (c) => (!c.pieces.length ? 0 : view === 'jour' ? 34 : c.pieces[0].lanes * 9 + 3);
  const banded = $derived(columns.some((c) => c.band.length));
  const nowShown = $derived(columns.some((c) => c.today) && nowMinutes >= range.first && nowMinutes <= range.last);
  const at = (m) => `${((m - range.first) / (range.last - range.first)) * 100}%`;
  const hourMarks = $derived(Array.from({ length: (range.last - range.first) / 60 + 1 }, (_, i) => range.first + i * 60));

  const present = $derived(calendarUseful(hub.drivers, famille.book));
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
    {#if coming.length}
      <a class="counts" href="#/famille">
        {#each coming as c (c.id)}
          <span class="countchip"><span aria-hidden="true">{c.icon || '🎉'}</span>{c.name}<b class="num">{c.left === 0 ? t('famille.aujourdhui') : t('famille.dans', { count: c.left })}</b></span>
        {/each}
      </a>
    {/if}
    <nav class="nav" aria-label={t('calendrier.vue')}>
      <div class="adds" role="group">
        <button class="round" onclick={() => (editor = { day: view === 'jour' ? anchor : today })} aria-label={t('famille.evenement.nouveau')} title={t('famille.evenement.nouveau')}><Icon name="plus" size={26} /></button>
        <button class="round" onclick={() => (editor = { day: today, photo: true })} aria-label={t('famille.evenement.photo')} title={t('famille.evenement.photo')}><Icon name="camera" size={24} /></button>
      </div>
      <div class="seg" role="group">
        {#each VIEWS as v (v)}
          <button class:on={view === v} onclick={() => choose(v)}>{t(`calendrier.vues.${v}`)}</button>
        {/each}
      </div>
      <span class="period">{title}</span>
      {#if view === 'jour' && holidays.get(anchor)}<span class="hol">{holidays.get(anchor)}</span>{/if}
      <div class="arrows">
        <button class="round" onclick={() => (anchor = step(view, anchor, -1))} aria-label={t('calendrier.avant')}><Icon name="chevron-left" size={26} /></button>
        <button class="go-today" onclick={() => (anchor = today)} disabled={atToday}>{t('calendrier.aujourdhui')}</button>
        <button class="round" onclick={() => (anchor = step(view, anchor, 1))} aria-label={t('calendrier.apres')}><Icon name="chevron-right" size={26} /></button>
      </div>
    </nav>
  </header>

  {#if persons.length > 1}
    <ul class="people" aria-label={t('calendrier.legende')}>
      {#each persons as c (c.key)}
        <li>
          <button class:off={isOff(c)} style:--c={c.color} onclick={() => toggle(c)} aria-pressed={!isOff(c)}>
            <span class="who" aria-hidden="true">{#if photo(c.name)}<img src={photo(c.name)} alt="" />{:else}{initial(c.name)}{/if}</span>
            <span class="pname">{c.name}</span>
            <span class="pcount num">{counts.get(c.key) ?? 0}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  <Proposals />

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
  {:else if view !== 'mois'}
    <section class="board schedule" class:week={view === 'semaine'}>
      {#if columns.length}
        <div class="cols" class:banded style:--n={columns.length}>
          <div class="colhead gutter"></div>
          {#each columns as c (c.key)}
            <div class="colhead" class:today={c.today} class:past={view === 'semaine' && c.past}>
              {#if view === 'semaine'}
                {@const f = forecast.get(c.day)}
                <span class="title">
                  <span class="dname">{short(c.day)}</span>
                  <b class="dnum num">{Number(c.day.slice(8))}</b>
                </span>
                {#if f}
                  {@const sk = weatherOf(f.code, true)}
                  <span class="fc" title={sk.label}>
                    <svg viewBox="0 0 24 24" aria-hidden="true"><path d={sk.icon} /></svg>
                    <span class="num">{num(f.max)}°</span>
                  </span>
                {/if}
                {#if holidays.get(c.day)}<span class="hol">{holidays.get(c.day)}</span>{:else if schoolOff(c.day)}<span class="vac">{schoolOff(c.day)}</span>{/if}
                {#if mealOn(c.day)}<span class="mealine" title={t('famille.repas_du_jour')}>🍽 {mealOn(c.day)}</span>{/if}
              {:else}
                <span class="person" style:--c={c.color}><span class="who">{#if photo(c.name)}<img src={photo(c.name)} alt="" />{:else}{initial(c.name)}{/if}</span>{c.name}</span>
              {/if}
            </div>
          {/each}
          {#if banded}
            <div class="bandcell gutter"></div>
            {#each columns as c (c.key)}
              <div class="bandcell" class:past={view === 'semaine' && c.past}>
                {#each c.band as e (e.key)}
                  <button class="ev pill" class:over={e.over} style:--c={e.color} style:background={bands(e, 42)} onclick={() => (open = e)}>
                    <span class="name">{e.name}</span>
                    {#if e.continues && e.endHour}<span class="hour num">{hours(e)}</span>{/if}
                  </button>
                {/each}
              </div>
            {/each}
          {/if}
          <div class="timeline">
            {#each hourMarks as m (m)}
              <div class="mark" style:top={at(m)}><span class="num">{pad(m / 60)}:00</span></div>
            {/each}
            <div class="lanes">
              {#each columns as c (c.key)}
                <div class="col" class:past={view === 'semaine' && c.past} class:today={c.today} style:--rail={`${railOf(c)}px`}>
                  {#if c.today && nowShown}
                    <div class="nowshade" style:height={at(nowMinutes)}></div>
                  {/if}
                  {#each c.pieces as p (p.key)}
                    <button
                      class="piece {p.kind}"
                      class:moved={p.schedules.some((x) => x.moved)}
                      style:top={at(p.from)}
                      style:height={`calc(${at(p.to)} - ${at(p.from)})`}
                      style:left={view === 'jour' ? `calc(var(--rail) * ${p.lane / p.lanes} + 2px)` : `${3 + p.lane * 9}px`}
                      style:width={view === 'jour' ? `calc(var(--rail) / ${p.lanes} - 2px)` : '6px'}
                      style:background={stripes(p.colors, p.kind === 'ride' ? 78 : 30)}
                      onclick={() => openPiece(p)}
                      title={pieceTitle(p)}
                      aria-label={pieceTitle(p)}
                    >
                      {#if view === 'jour' && p.kind === 'place'}<span class="picon" aria-hidden="true">{p.schedules[0].icon}</span>{/if}
                    </button>
                  {/each}
                  {#each c.events as e (e.key)}
                    <button
                      class="ev slot"
                      class:over={e.over}
                      class:short={e.to - e.from < 75}
                      class:tight={view === 'semaine' && e.lanes > 2}
                      class:marked={view === 'semaine' && e.lanes === 1}
                      style:--c={e.color}
                      style:background={bands(e, 24)}
                      style:--n-people={e.people.length}
                      style:top={at(e.from)}
                      style:height={`calc(${at(e.to)} - ${at(e.from)} - 3px)`}
                      style:left={`calc(var(--rail) + (100% - var(--rail)) * ${e.lane / e.lanes} + 3px)`}
                      style:width={`calc((100% - var(--rail)) * ${widthOf(e)} - 6px)`}
                      onclick={() => (open = e)}
                    >
                      <span class="name">{e.name}</span>
                      <span class="hour num">{hours(e)}</span>
                      {#if e.location && view === 'jour'}<span class="place">{e.location}</span>{/if}
                      {#if e.people.length > 1}
                        <span class="whos" aria-hidden="true">{#each e.people as name, i (name)}<span class="who tiny" style:--c={e.colors[i]}>{#if photo(name)}<img src={photo(name)} alt="" />{:else}{initial(name)}{/if}</span>{/each}</span>
                      {:else if view === 'semaine' && e.lanes === 1}<span class="who tiny" aria-hidden="true">{#if photo(e.person)}<img src={photo(e.person)} alt="" />{:else}{initial(e.person ?? e.calendarName)}{/if}</span>{/if}
                    </button>
                  {/each}
                  {#if c.today && nowShown}
                    <div class="nowmark" style:top={at(nowMinutes)}></div>
                  {/if}
                </div>
              {/each}
            </div>
            {#if nowShown}
              <div class="nowline" style:top={at(nowMinutes)}>
                <span class="num">{pad(now.getHours())}:{pad(now.getMinutes())}</span>
              </div>
            {/if}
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
            {#if holidays.get(day)}<span class="hol">{holidays.get(day)}</span>{:else if schoolOff(day)}<span class="vac">{schoolOff(day)}</span>{/if}
            {#if awayOn(day).length}<span class="awaydots" aria-hidden="true">{#each awayOn(day) as s (s.key)}<span class="awaydot" style:--c={s.color} title={`${s.person} · ${s.name}`}>{s.icon}</span>{/each}</span>{/if}
            {#if list.length > MAX_IN_CELL}<span class="plus num">+{list.length - MAX_IN_CELL}</span>{/if}
          </span>
          {#each list.slice(0, MAX_IN_CELL) as e (e.key)}
            <span class="mini" class:allday={e.allDay} style:--c={e.color} style:background={bands(e, e.allDay ? 42 : 24)}>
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

{#if editor}
  <EventEditor event={editor.event ?? null} day={editor.day} photo={!!editor.photo} persons={editorPersons} onclose={() => (editor = null)} />
{/if}

{#if away}
  <button class="scrim" aria-label={t('calendrier.fermer')} onclick={() => (away = null)}></button>
  <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="cal-away" style:--c={away.color}>
    <div class="sheethead">
      <span class="who big" aria-hidden="true">{#if photo(away.person)}<img src={photo(away.person)} alt="" />{:else}{initial(away.person)}{/if}</span>
      <h2 id="cal-away">{away.icon} {away.name} · {away.person}</h2>
    </div>
    <p class="when"><Icon name="calendar" size={20} />{fmt(away.day, { weekday: 'long', day: 'numeric', month: 'long' })}</p>
    <p class="when awayhours">
      <Icon name="clock" size={20} />
      <input type="time" bind:value={awayStart} aria-label={t('famille.debut')} />
      <span>–</span>
      <input type="time" bind:value={awayEnd} aria-label={t('famille.fin')} />
    </p>
    {#if driven(away)}
      {#each [['emmene', awayDrop, (v) => (awayDrop = v)], ['recupere', awayPick, (v) => (awayPick = v)]] as [label, chosen, choose] (label)}
        <div class="drivers">
          <span>🚗 {t(`famille.${label}`)}</span>
          {#each adults as a (a)}
            <button class="driver" class:on={plainName(chosen) === plainName(a)} aria-pressed={plainName(chosen) === plainName(a)} style:--c={colorOfPerson(a)} onclick={() => choose(plainName(chosen) === plainName(a) ? '' : a)}>
              <span class="who tiny" aria-hidden="true">{#if photo(a)}<img src={photo(a)} alt="" />{:else}{initial(a)}{/if}</span>{a}
            </button>
          {/each}
        </div>
      {/each}
    {/if}
    <div class="sheetactions">
      {#if away.moved}<button class="close" onclick={awayBack}>{t('famille.retablir')}</button>{/if}
      {#if awayChanged}<button class="close strong" onclick={awayHours}>{t('famille.changer_ce_jour')}</button>{/if}
      <button class="close" onclick={awayOff}>{t('famille.pas_ce_jour')}</button>
      <button class="close" onclick={() => (away = null)}>{t('calendrier.fermer')}</button>
    </div>
  </div>
{/if}

{#if choosing}
  <button class="scrim" aria-label={t('calendrier.fermer')} onclick={() => (choosing = null)}></button>
  <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="cal-choose">
    <h2 id="cal-choose">{hourOf(choosing.from)} – {hourOf(choosing.to)}{#if choosing.kind === 'ride'} · 🚗{/if}</h2>
    <div class="chooselist">
      {#each choosing.schedules as x (x.id)}
        <button class="chooserow" style:--c={colorOfPerson(x.person)} onclick={() => openAway(x)}>
          <span class="who tiny" aria-hidden="true">{#if photo(x.person)}<img src={photo(x.person)} alt="" />{:else}{initial(x.person)}{/if}</span>
          <span>{x.icon} {x.person} · {x.name}</span>
          <span class="num">{x.start} – {x.end}</span>
        </button>
      {/each}
    </div>
    <div class="sheetactions"><button class="close" onclick={() => (choosing = null)}>{t('calendrier.fermer')}</button></div>
  </div>
{/if}

{#if open}
  <button class="scrim" aria-label={t('calendrier.fermer')} onclick={() => (open = null)}></button>
  <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="cal-event" style:--c={open.color}>
    <div class="sheethead">
      {#each open.people.length > 1 ? open.people : [open.person ?? open.calendarName] as name, i (name)}<span class="who big" style:--c={open.colors[i] ?? open.color} aria-hidden="true">{#if photo(name)}<img src={photo(name)} alt="" />{:else}{initial(name)}{/if}</span>{/each}
      <h2 id="cal-event">{open.name}</h2>
    </div>
    <p class="when"><Icon name="clock" size={20} />{when(open)}</p>
    {#if open.location}<p class="when"><Icon name="map" size={20} />{open.location}</p>{/if}
    <p class="when"><Icon name="calendar" size={20} />{open.people.length > 1 ? open.people.join(', ') : open.calendarName}</p>
    {#if open.note}<p class="when"><Icon name="info" size={20} />{open.note}</p>{/if}
    <div class="sheetactions">
      {#if open.moli}<button class="close" onclick={() => editMine(open)}><Icon name="pencil" size={18} />{t('famille.modifier')}</button>{/if}
      <button class="close" onclick={() => (open = null)}>{t('calendrier.fermer')}</button>
    </div>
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

  .who img {
    width: 100%;
    height: 100%;
    border-radius: 50%;
    object-fit: cover;
  }

  /* Everyone of a shared event, side by side on its corner. */
  .whos {
    position: absolute;
    top: 4px;
    right: 4px;
    display: flex;
  }

  .slot .whos .who.tiny {
    position: static;
    margin-left: -5px;
    box-shadow: 0 0 0 2px var(--surface);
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

  /* ---- the schedule: the week's days or the day's people, hour by hour ---- */
  .schedule {
    display: flex;
    flex-direction: column;
  }

  .cols {
    --gutter: 64px;
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: var(--gutter) repeat(var(--n), minmax(0, 1fr));
    grid-template-rows: auto minmax(0, 1fr);
  }

  .cols.banded {
    grid-template-rows: auto auto minmax(0, 1fr);
  }

  .colhead {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 10px;
    min-width: 0;
    padding: 12px 12px 10px;
    border-left: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  /* The day's meals, under its name. */
  .mealine {
    flex-basis: 100%;
    overflow: hidden;
    color: var(--ink-2);
    font-size: 14px;
    font-weight: 600;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  /* The days awaited, beside today's date. */
  .counts {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    color: inherit;
    text-decoration: none;
  }

  .countchip {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 40px;
    padding: 0 14px;
    border-radius: 999px;
    background: var(--warm-soft, var(--surface-2));
    color: var(--warm-ink, var(--ink));
    font-weight: 650;
  }

  .adds {
    display: flex;
    gap: 8px;
  }

  .colhead.gutter,
  .bandcell.gutter {
    border-left: 0;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .dname {
    font-size: clamp(19px, 1.4vw, 24px);
    font-weight: 650;
  }

  .dnum {
    display: grid;
    place-items: center;
    min-width: 1.6em;
    height: 1.6em;
    font-size: clamp(19px, 1.4vw, 24px);
    font-weight: 700;
    line-height: 1;
  }

  .colhead.today .dnum {
    border-radius: 999px;
    background: var(--alert);
    color: #fff;
  }

  .colhead.today .dname {
    color: var(--alert);
  }

  .colhead.past {
    color: var(--ink-3);
  }

  .fc {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: auto;
    font-size: 16px;
    font-weight: 650;
    color: var(--ink-2);
  }

  .fc svg {
    width: 26px;
    height: 26px;
    fill: var(--ink-3);
  }

  .hol {
    padding: 3px 10px;
    border-radius: 999px;
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-size: 14px;
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 100%;
  }

  /* The school holidays: quieter than a public holiday. */
  .vac {
    padding: 3px 10px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--ink) 7%, var(--surface));
    color: var(--ink-2);
    font-size: 14px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 100%;
  }

  /* Where each one is (nursery, school, work) and on the road: a thin rail
     along the column, behind nothing; the events take the rest. */
  .piece {
    position: absolute;
    z-index: 0;
    display: flex;
    justify-content: center;
    padding: 0;
    border: 0;
    border-radius: 999px;
    color: var(--ink-2);
    font: inherit;
    cursor: pointer;
  }

  .piece.ride {
    border-radius: 3px;
    min-height: 4px;
  }

  .piece.moved {
    box-shadow: 0 0 0 2px var(--ink-3);
  }

  .picon {
    padding-top: 6px;
    font-size: 16px;
    line-height: 1;
  }

  .drivers {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: 0 0 12px;
    font-weight: 600;
  }

  .driver {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 12px 4px 4px;
    border: 0;
    border-radius: 999px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    cursor: pointer;
  }

  .driver.on {
    background: color-mix(in srgb, var(--c) 35%, var(--surface));
    box-shadow: inset 0 0 0 2px var(--c);
  }

  .chooselist {
    display: grid;
    gap: 6px;
    margin: 8px 0 12px;
  }

  .chooserow {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    border: 0;
    border-radius: 12px;
    background: color-mix(in srgb, var(--c) 14%, var(--surface));
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .chooserow .num {
    margin-left: auto;
    color: var(--ink-2);
  }

  .ev.slot {
    z-index: 1;
  }

  .awaydots {
    display: inline-flex;
    gap: 2px;
  }

  .awaydot {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: color-mix(in srgb, var(--c) 30%, var(--surface));
    font-size: 12px;
  }

  .awayhours input {
    padding: 8px 10px;
    border: 0;
    border-radius: 10px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 18px;
  }

  .close.strong {
    background: var(--ink);
    color: var(--surface);
  }

  .person {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    font-size: 19px;
    font-weight: 650;
  }

  /* What lasts all day, along the top of its column. */
  .bandcell {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    max-height: 92px;
    padding: 6px;
    overflow-y: auto;
    scrollbar-width: none;
    border-left: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .past {
    background: color-mix(in srgb, var(--ink) 3%, var(--surface));
  }

  .ev {
    display: flex;
    border: 0;
    border-radius: 10px;
    background: color-mix(in srgb, var(--c) 24%, var(--surface));
    color: var(--ink);
    text-align: left;
    font: inherit;
    cursor: pointer;
  }

  /* Over: faded, but opaque, so overlapping ones do not show through. */
  .ev.over,
  .ev.pill.over {
    background: color-mix(in srgb, var(--c) 11%, var(--surface));
    color: var(--ink-3);
  }

  .ev.over .hour {
    color: var(--ink-3);
  }

  .ev.over .who {
    opacity: 0.5;
  }

  .ev .name {
    font-size: 16px;
    font-weight: 650;
    line-height: 1.2;
    overflow-wrap: break-word;
    hyphens: auto;
  }

  .ev .hour {
    font-size: 14px;
    font-weight: 500;
    color: var(--ink-2);
  }

  .ev.pill {
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 4px 10px;
    background: color-mix(in srgb, var(--c) 42%, var(--surface));
  }

  .ev.pill .name {
    flex: 1;
    min-width: 0;
    font-size: 15px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .timeline {
    grid-column: 1 / -1;
    position: relative;
    margin: 12px 0 14px;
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
    left: 8px;
    top: -10px;
    padding-right: 6px;
    background: var(--surface);
    font-size: 14px;
    font-weight: 550;
    color: var(--ink-3);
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

  /* Where we are: today's hours gone by, lightly shaded; a red line now,
     across the whole week, stronger in today's column. */
  .nowshade {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    background: color-mix(in srgb, var(--ink) 4%, transparent);
    pointer-events: none;
  }

  .nowline {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 2;
    height: 0;
    border-top: 1px solid color-mix(in srgb, var(--alert) 45%, transparent);
    pointer-events: none;
  }

  .nowline span {
    position: absolute;
    left: 4px;
    top: -12px;
    padding: 2px 6px;
    border-radius: 999px;
    background: var(--alert);
    color: #fff;
    font-size: 13px;
    font-weight: 700;
  }

  .nowmark {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 3;
    height: 0;
    border-top: 3px solid var(--alert);
    pointer-events: none;
  }

  .nowmark::before {
    content: '';
    position: absolute;
    left: -7px;
    top: -8px;
    width: 13px;
    height: 13px;
    border-radius: 50%;
    background: var(--alert);
  }

  .ev.slot {
    position: absolute;
    /* A thin edge of the board around each: overlapping ones stay apart. */
    box-shadow: 0 0 0 1.5px var(--surface);
    flex-direction: column;
    gap: 1px;
    padding: 5px 8px;
    overflow: hidden;
    min-height: 24px;
  }

  .slot .who.tiny {
    position: absolute;
    right: 5px;
    top: 5px;
    width: 22px;
    height: 22px;
    font-size: 12px;
  }

  .slot:has(.whos) .name {
    padding-right: calc(17px * var(--n-people, 2) + 8px);
  }

  .slot.marked .name {
    padding-right: 22px;
  }

  /* Three or more side by side in a week's column: smaller words. */
  .slot.tight {
    padding: 4px 6px;
  }

  .slot.tight .name {
    font-size: 14px;
    overflow-wrap: normal;
    hyphens: manual;
  }

  .slot.tight .hour {
    display: none;
  }

  .slot .place {
    font-size: 14px;
    color: var(--ink-2);
  }

  /* An hour or less: the name and the hours on one line. */
  .ev.slot.short {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    padding: 2px 8px;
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

  /* In a week's narrow column, a short event keeps its name only. */
  .week .slot.short .hour {
    display: none;
  }

  .slot.short .who.tiny {
    top: 50%;
    transform: translateY(-50%);
    width: 18px;
    height: 18px;
    font-size: 11px;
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

  .sheetactions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
  }

  .close {
    display: inline-flex;
    align-items: center;
    gap: 8px;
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

  /* A phone: the page scrolls. */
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

    /* The schedule keeps its hours: it scrolls sideways. */
    .schedule {
      overflow-x: auto;
    }

    .cols {
      min-height: 900px;
    }

    .week .cols {
      min-width: 900px;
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
