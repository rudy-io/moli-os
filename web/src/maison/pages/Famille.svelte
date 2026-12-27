<script>
  import { onMount } from 'svelte';
  import { t } from '../../lib/i18n.svelte.js';
  import { dayOf, addDays, monday, dateOf, legend, people as personsOf } from '../lib/agenda.js';
  import { choresOf, stepsOf, countdowns, momentOf, ingredientsOf, EMOJIS, schedulesOn, holidayOn, piecesOf, hourOf } from '../lib/famille.js';
  import { famille, loadFamille, loadHolidays, saveZone, saveList, tickChore, tickStep, takeReward, saveMeal, addToShopping } from '../lib/famille.svelte.js';
  import { people as household, loadPeople, photoByName, hasPhoto, setPhotoByName, removePhotoByName } from '../lib/people.svelte.js';
  import Icon from '../ui/Icon.svelte';
  import Proposals from '../ui/Proposals.svelte';

  /** « Famille »: what the family does together, on the wall. Today: each
   *  child's chores (stars) and the routine of the moment. The week's
   *  meals, the rewards the stars buy, the days awaited. Everything is
   *  changed where it is shown: « Modifier » turns the tiles editable. */
  const TABS = ['jour', 'horaires', 'repas', 'recompenses', 'comptes'];
  let tab = $state('jour');
  let editing = $state(false);
  let selected = $state(null); // the tile being changed: `${kind}:${id}`
  let message = $state('');
  let now = $state(new Date());
  const today = $derived(dayOf(now));
  const book = $derived(famille.book);

  // The family as the calendar knows it (a person per calendar's person),
  // without the family's own calendar.
  let calendars = $state([]);
  let closed = $state(new Set()); // today's public holiday, if it is one
  const family = $derived(personsOf(legend(calendars)).filter((p) => p.name.toLowerCase() !== 'famille'));
  const colorOf = (name) => family.find((p) => p.name === name)?.color ?? 'var(--ink-3)';
  const photo = (name) => (household.loaded ? photoByName(name) : null);
  const initial = (name) => (name ?? '?').trim().charAt(0).toUpperCase();

  // While editing, a face takes a photo (a child has no account: the family
  // keeps theirs).
  let picker = $state(null);
  let picking = $state(null); // the name whose photo is being chosen
  function choosePhoto(name) {
    picking = name;
    picker?.click();
  }
  async function photoChosen() {
    const file = picker?.files?.[0];
    if (picker) picker.value = '';
    if (file && picking) await act(() => setPhotoByName(picking, file));
    picking = null;
  }

  onMount(() => {
    loadFamille();
    loadHolidays();
    if (!household.loaded) loadPeople();
    fetch(`/api/agenda?from=${dayOf(new Date())}&days=1`)
      .then((r) => r.json())
      .then((d) => {
        calendars = d.calendars ?? [];
        closed = new Set((d.holidays ?? []).map((h) => h.day));
      })
      .catch(() => {});
    const tick = setInterval(() => (now = new Date()), 60_000);
    return () => clearInterval(tick);
  });

  async function act(f) {
    message = '';
    try {
      await f();
    } catch (e) {
      message = e.message;
    }
  }

  // ---- Lists changed in place: the whole list is sent back. ----
  const listOf = (kind) => ({ taches: book?.chores, recompenses: book?.rewards, routines: book?.routines, comptes: book?.countdowns, horaires: book?.schedules })[kind] ?? [];

  function update(kind, id, patch) {
    const list = listOf(kind).map((x) => (x.id === id ? { ...x, ...patch } : x));
    return act(() => saveList(kind, list));
  }

  function remove(kind, id) {
    selected = null;
    return act(() => saveList(kind, listOf(kind).filter((x) => x.id !== id)));
  }

  async function add(kind, item) {
    const before = new Set(listOf(kind).map((x) => x.id));
    await act(() => saveList(kind, [...listOf(kind), { id: '', ...item }]));
    const made = listOf(kind).find((x) => !before.has(x.id));
    if (made) selected = `${kind}:${made.id}`;
  }

  const isSelected = (kind, id) => editing && selected === `${kind}:${id}`;
  const select = (kind, id) => (selected = isSelected(kind, id) ? null : `${kind}:${id}`);

  // ---- Today ----
  const moment = $derived(momentOf(now.getHours()));
  const WEEK = ['L', 'M', 'M', 'J', 'V', 'S', 'D'];
  const routinesOf = (person) => (book?.routines ?? []).filter((r) => r.person === person);
  // The routine of the moment first, else the next.
  const MOMENTS = ['matin', 'midi', 'apres-midi', 'soir'];
  function routineNow(person) {
    const list = routinesOf(person);
    return list.find((r) => r.when === moment) ?? list.find((r) => MOMENTS.indexOf(r.when) > MOMENTS.indexOf(moment)) ?? null;
  }
  // Where each one is today (nursery, school).
  const awayToday = (name) => schedulesOn(book, today, famille.holidays, closed).filter((s) => s.person === name);
  // Who shows today: everyone with chores, routines or somewhere to be;
  // while changing, everyone.
  const shown = $derived(editing ? family : family.filter((p) => choresOf(book, p.name, today).length || routinesOf(p.name).length || awayToday(p.name).length));

  // ---- Schedules ----
  const schedulesOf = (person) => (book?.schedules ?? []).filter((s) => s.person === person);
  // The grown-ups (who have an account) drive; a child is driven.
  const adults = $derived(household.list.map((p) => p.name));
  const lower = (n) => String(n ?? '').normalize('NFD').replace(/[̀-ͯ]/g, '').trim().toLowerCase();
  const isChild = (name) => household.loaded && !adults.some((a) => lower(a) === lower(name));
  // When each one is on the road today: their departures.
  const ridesToday = $derived(piecesOf(schedulesOn(book, today, famille.holidays, closed), adults).filter((p) => p.kind === 'ride'));
  const ridesOf = (name) => ridesToday.filter((r) => r.people.some((n) => lower(n) === lower(name)));
  // The days a schedule happens, for who drives on each.
  const rideDays = (s) => [...new Set([...(s.days ?? []), ...(s.monthly ?? []).map((m) => m.weekday)])].sort();
  function cycleRide(s, n, leg) {
    const order = ['', ...adults];
    const now = s.rides?.[n]?.[leg] ?? '';
    const next = order[(order.findIndex((a) => lower(a) === lower(now)) + 1) % order.length];
    update('horaires', s.id, { rides: { ...(s.rides ?? {}), [n]: { drop: '', pick: '', ...(s.rides?.[n] ?? {}), [leg]: next } } });
  }
  const setTravel = (s, d) => update('horaires', s.id, { travel: Math.min(120, Math.max(0, (s.travel ?? 0) + d)) });
  const NTH = [1, 2, 3, 4, -1];
  const weekdayName = (n) => dateOf(addDays('2026-11-30', n - 1)).toLocaleDateString(undefined, { weekday: 'long' });
  function toggleWeekday(s, n) {
    const days = s.days.includes(n) ? s.days.filter((d) => d !== n) : [...s.days, n];
    update('horaires', s.id, { days });
  }
  const setMonthly = (s, i, patch) => update('horaires', s.id, { monthly: s.monthly.map((m, j) => (j === i ? { ...m, ...patch } : m)) });
  const nextHolidays = $derived((famille.holidays ?? []).find((h) => h.until > today));
  const until = (h) => addDays(h.until, -1);
  const stars = (name) => book?.stars?.[name] ?? 0;

  function toggleDay(chore, n) {
    const days = chore.days?.length ? chore.days : [1, 2, 3, 4, 5, 6, 7];
    const next = days.includes(n) ? days.filter((d) => d !== n) : [...days, n];
    update('taches', chore.id, { days: next.length ? next : [n] });
  }

  // ---- Meals: this week and the next ----
  let mealWeek = $state(0);
  const mealDays = $derived(Array.from({ length: 7 }, (_, i) => addDays(monday(today), i + 7 * mealWeek)));
  const mealOf = (day) => book?.meals?.[day] ?? { midi: '', soir: '', ingredients: [] };
  let sent = $state({});
  function setMeal(day, patch) {
    const meal = { ...mealOf(day), ...patch };
    return act(() => saveMeal(day, meal));
  }
  async function shop(day) {
    const items = mealOf(day).ingredients ?? [];
    await act(async () => {
      for (const item of items) await addToShopping(item);
      sent = { ...sent, [day]: items.length };
    });
  }
  const dayName = (day, style = 'long') => dateOf(day).toLocaleDateString(undefined, { weekday: style });
  const dayNum = (day) => dateOf(day).toLocaleDateString(undefined, { day: 'numeric', month: 'short' });

  // ---- Rewards ----
  let taker = $state(null);
  const takerName = $derived(taker ?? family[0]?.name ?? null);
  let taken = $state(null);
  async function take(reward) {
    if (editing) return select('recompenses', reward.id);
    await act(async () => {
      await takeReward(reward.id, takerName);
      taken = reward.id;
      setTimeout(() => (taken = null), 2500);
    });
  }

  // ---- Countdowns ----
  const coming = $derived(countdowns(book, today));
  const allCountdowns = $derived(editing ? (book?.countdowns ?? []).map((c) => coming.find((x) => x.id === c.id) ?? { ...c, left: null }) : coming);
</script>

<section class="fam">
  <header class="top">
    <h1>{t('famille.titre')}</h1>
    <nav class="tabs" aria-label={t('famille.titre')}>
      {#each TABS as k (k)}
        <button class:on={tab === k} aria-pressed={tab === k} onclick={() => { tab = k; selected = null; }}>{t(`famille.onglet.${k}`)}</button>
      {/each}
    </nav>
    <button class="edit" class:on={editing} aria-pressed={editing} onclick={() => { editing = !editing; selected = null; }}>
      <Icon name={editing ? 'ok' : 'pencil'} size={20} />{editing ? t('famille.fini') : t('famille.modifier')}
    </button>
  </header>

  <Proposals />

  {#if famille.error}<p class="error" role="alert">{famille.error}</p>{/if}
  {#if message}<p class="error" role="alert">{message}</p>{/if}

  {#if !book}
    <p class="muted">{famille.loaded ? '' : t('famille.chargement')}</p>
  {:else if tab === 'jour'}
    {#if !shown.length}
      <div class="empty">
        <p>{t('famille.vide_jour')}</p>
        <button class="primary" onclick={() => (editing = true)}><Icon name="pencil" size={18} />{t('famille.commencer')}</button>
      </div>
    {/if}
    <input type="file" accept="image/*" bind:this={picker} onchange={photoChosen} hidden />
    <div class="board" style:--n={Math.max(shown.length, 1)}>
      {#each shown as p (p.key)}
        {@const chores = choresOf(book, p.name, today)}
        {@const routine = routineNow(p.name)}
        <article class="person" style:--c={p.color}>
          <header class="who">
            {#if editing}
              <button class="pick" onclick={() => choosePhoto(p.name)} aria-label={t('personnes.photo.choisir', { name: p.name })} title={t('personnes.photo.choisir', { name: p.name })}>
                <span class="face">{#if photo(p.name)}<img src={photo(p.name)} alt="" />{:else}{initial(p.name)}{/if}</span>
                <span class="cam" aria-hidden="true"><Icon name="camera" size={14} /></span>
              </button>
              <b>{p.name}{#if hasPhoto(p.name)}<button class="unphoto" onclick={() => act(() => removePhotoByName(p.name))}>{t('personnes.photo.retirer')}</button>{/if}</b>
            {:else}
              <span class="face">{#if photo(p.name)}<img src={photo(p.name)} alt="" />{:else}{initial(p.name)}{/if}</span>
              <b>{p.name}</b>
            {/if}
            <span class="stars num" aria-label={t('famille.etoiles', { count: stars(p.name) })}>⭐ {stars(p.name)}</span>
          </header>

          {#if !editing}
            {#each awayToday(p.name) as s (s.id)}
              <p class="awayline">{s.icon} {s.name} <span class="num">{s.start} – {s.end}</span></p>
            {/each}
            {#if ridesOf(p.name).length}
              <p class="awayline road">🚗 <span class="num">{ridesOf(p.name).map((r) => `${hourOf(r.from)}–${hourOf(r.to)}`).join(' · ')}</span></p>
            {/if}
          {/if}

          {#if routine && !editing}
            {@const steps = stepsOf(book, routine, today)}
            <div class="routine">
              <span class="rname">{routine.icon} {routine.name} <span class="num">{steps.filter((s) => s.done).length}/{steps.length}</span></span>
              <div class="steps">
                {#each steps as s (s.i)}
                  <button class="step" class:done={s.done} onclick={() => act(() => tickStep(routine.id, s.i, today))} aria-pressed={s.done}>
                    <span class="sicon">{s.done ? '✓' : s.icon || '•'}</span><span class="sname">{s.name}</span>
                  </button>
                {/each}
              </div>
            </div>
          {/if}

          {#if editing}
            {#each routinesOf(p.name) as r (r.id)}
              <div class="routine editing" class:sel={isSelected('routines', r.id)}>
                <div class="rrow">
                  <button class="emoji" onclick={() => select('routines', r.id)} aria-label={t('famille.choisir_icone')}>{r.icon || '🌅'}</button>
                  <input class="inline rn" value={r.name} onchange={(e) => update('routines', r.id, { name: e.currentTarget.value })} aria-label={t('famille.nom_routine')} />
                  <select class="when" value={r.when} onchange={(e) => update('routines', r.id, { when: e.currentTarget.value })} aria-label={t('famille.moment')}>
                    {#each MOMENTS as m (m)}<option value={m}>{t(`famille.moment.${m}`)}</option>{/each}
                  </select>
                  <button class="x" onclick={() => remove('routines', r.id)} aria-label={t('famille.retirer')}><Icon name="close" size={16} /></button>
                </div>
                {#if isSelected('routines', r.id)}
                  <div class="emojis">{#each EMOJIS.routines as e (e)}<button onclick={() => update('routines', r.id, { icon: e })}>{e}</button>{/each}</div>
                {/if}
                <div class="steps">
                  {#each r.steps as s, i (i)}
                    <span class="step editing">
                      <input class="inline" value={s.name} onchange={(e) => update('routines', r.id, { steps: r.steps.map((x, j) => (j === i ? { ...x, name: e.currentTarget.value || x.name } : x)) })} aria-label={t('famille.etape')} />
                      <button class="x" onclick={() => update('routines', r.id, { steps: r.steps.filter((_, j) => j !== i) })} aria-label={t('famille.retirer')}><Icon name="close" size={14} /></button>
                    </span>
                  {/each}
                  <button class="step add" onclick={() => update('routines', r.id, { steps: [...r.steps, { name: t('famille.nouvelle_etape'), icon: '' }] })}><Icon name="plus" size={16} />{t('famille.etape')}</button>
                </div>
              </div>
            {/each}
          {/if}

          <ul class="chores">
            {#each editing ? (book.chores ?? []).filter((c) => c.person === p.name) : chores as c (c.id)}
              <li>
                {#if editing}
                  <div class="chore editing" class:sel={isSelected('taches', c.id)}>
                    <div class="crow">
                      <button class="emoji" onclick={() => select('taches', c.id)} aria-label={t('famille.choisir_icone')}>{c.icon || '⭐'}</button>
                      <input class="inline" value={c.name} onchange={(e) => update('taches', c.id, { name: e.currentTarget.value })} aria-label={t('famille.nom_tache')} />
                      <button class="x" onclick={() => remove('taches', c.id)} aria-label={t('famille.retirer')}><Icon name="close" size={16} /></button>
                    </div>
                    <div class="crow small">
                      <span class="days">
                        {#each WEEK as d, i (i)}
                          <button class:on={!c.days?.length || c.days.includes(i + 1)} onclick={() => toggleDay(c, i + 1)} aria-label={t(`famille.jour.${i + 1}`)}>{d}</button>
                        {/each}
                      </span>
                      <span class="worth">
                        <button onclick={() => update('taches', c.id, { stars: Math.max(1, c.stars - 1) })} aria-label={t('famille.moins')}>−</button>
                        <span class="num">⭐ {c.stars}</span>
                        <button onclick={() => update('taches', c.id, { stars: Math.min(20, c.stars + 1) })} aria-label={t('famille.plus')}>+</button>
                      </span>
                    </div>
                    {#if isSelected('taches', c.id)}
                      <div class="emojis">{#each EMOJIS.taches as e (e)}<button onclick={() => update('taches', c.id, { icon: e })}>{e}</button>{/each}</div>
                    {/if}
                  </div>
                {:else}
                  <button class="chore" class:done={c.done} aria-pressed={c.done} onclick={() => act(() => tickChore(c.id, today))}>
                    <span class="cicon">{c.icon || '⭐'}</span>
                    <span class="cname">{c.name}</span>
                    <span class="cstars num">{c.done ? '✓' : `+${c.stars}`}</span>
                  </button>
                {/if}
              </li>
            {/each}
          </ul>
          {#if editing}
            <div class="adds">
              <button class="add" onclick={() => add('taches', { name: t('famille.nouvelle_tache'), icon: '⭐', person: p.name, days: [], stars: 1 })}><Icon name="plus" size={18} />{t('famille.tache')}</button>
              <button class="add" onclick={() => add('routines', { name: t(`famille.moment.${moment}`), icon: '🌅', person: p.name, when: moment, steps: [] })}><Icon name="plus" size={18} />{t('famille.routine')}</button>
            </div>
          {:else if chores.length && chores.every((c) => c.done)}
            <p class="bravo">{t('famille.bravo')}</p>
          {/if}
        </article>
      {/each}
    </div>
  {:else if tab === 'repas'}
    <div class="weeknav">
      <button class="round" onclick={() => (mealWeek = Math.max(-1, mealWeek - 1))} aria-label={t('famille.semaine_avant')}><Icon name="chevron-left" size={24} /></button>
      <span>{t(mealWeek === 0 ? 'famille.cette_semaine' : mealWeek > 0 ? 'famille.semaine_prochaine' : 'famille.semaine_passee')}</span>
      <button class="round" onclick={() => (mealWeek = Math.min(4, mealWeek + 1))} aria-label={t('famille.semaine_apres')}><Icon name="chevron-right" size={24} /></button>
    </div>
    <div class="meals">
      {#each mealDays as day (day)}
        {@const meal = mealOf(day)}
        <article class="meal" class:today={day === today}>
          <header><b>{dayName(day)}</b><span class="muted">{dayNum(day)}</span></header>
          <label><span class="tiny">{t('famille.midi')}</span>
            <input class="inline big" value={meal.midi} placeholder="…" onchange={(e) => setMeal(day, { midi: e.currentTarget.value })} /></label>
          <label><span class="tiny">{t('famille.soir')}</span>
            <input class="inline big" value={meal.soir} placeholder="…" onchange={(e) => setMeal(day, { soir: e.currentTarget.value })} /></label>
          <label><span class="tiny">{t('famille.ingredients')}</span>
            <textarea class="inline" rows="2" value={(meal.ingredients ?? []).join(', ')} placeholder={t('famille.ingredients_aide')} onchange={(e) => setMeal(day, { ingredients: ingredientsOf(e.currentTarget.value) })}></textarea></label>
          {#if meal.ingredients?.length}
            <button class="shop" class:sent={sent[day]} onclick={() => shop(day)}>
              <Icon name={sent[day] ? 'ok' : 'basket'} size={18} />{sent[day] ? t('famille.envoye', { count: sent[day] }) : t('famille.aux_courses')}
            </button>
          {/if}
        </article>
      {/each}
    </div>
  {:else if tab === 'recompenses'}
    <div class="takers">
      {#each family as p (p.key)}
        <button class:on={takerName === p.name} style:--c={p.color} onclick={() => (taker = p.name)} aria-pressed={takerName === p.name}>
          <span class="face">{#if photo(p.name)}<img src={photo(p.name)} alt="" />{:else}{initial(p.name)}{/if}</span>
          {p.name}<span class="num">⭐ {stars(p.name)}</span>
        </button>
      {/each}
    </div>
    <div class="rewards">
      {#each book.rewards ?? [] as r (r.id)}
        {@const enough = stars(takerName) >= r.stars}
        <div class="reward" class:sel={isSelected('recompenses', r.id)} class:poor={!editing && !enough} class:taken={taken === r.id}>
          {#if editing}
            <button class="emoji big" onclick={() => select('recompenses', r.id)} aria-label={t('famille.choisir_icone')}>{r.icon || '🎁'}</button>
            <input class="inline rname" value={r.name} onchange={(e) => update('recompenses', r.id, { name: e.currentTarget.value })} aria-label={t('famille.nom_recompense')} />
            <span class="worth">
              <button onclick={() => update('recompenses', r.id, { stars: Math.max(1, r.stars - 1) })} aria-label={t('famille.moins')}>−</button>
              <span class="num">⭐ {r.stars}</span>
              <button onclick={() => update('recompenses', r.id, { stars: r.stars + 1 })} aria-label={t('famille.plus')}>+</button>
            </span>
            <button class="x corner" onclick={() => remove('recompenses', r.id)} aria-label={t('famille.retirer')}><Icon name="close" size={16} /></button>
            {#if isSelected('recompenses', r.id)}
              <div class="emojis">{#each EMOJIS.recompenses as e (e)}<button onclick={() => update('recompenses', r.id, { icon: e })}>{e}</button>{/each}</div>
            {/if}
          {:else}
            <button class="rbutton" disabled={!enough} onclick={() => take(r)}>
              <span class="ricon">{taken === r.id ? '🎉' : r.icon || '🎁'}</span>
              <span class="rname">{taken === r.id ? t('famille.pris', { name: takerName }) : r.name}</span>
              <span class="num cost">⭐ {r.stars}</span>
            </button>
          {/if}
        </div>
      {/each}
      {#if editing}
        <button class="reward add" onclick={() => add('recompenses', { name: t('famille.nouvelle_recompense'), icon: '🎁', stars: 10 })}><Icon name="plus" size={22} />{t('famille.recompense')}</button>
      {:else if !(book.rewards ?? []).length}
        <p class="muted">{t('famille.vide_recompenses')}</p>
      {/if}
    </div>
    {#if (book.spent ?? []).length}
      <h2 class="sub">{t('famille.dernieres')}</h2>
      <ul class="spent">
        {#each (book.spent ?? []).slice(0, 6) as s, i (i)}
          <li><b>{s.person}</b> {s.name} <span class="num muted">−{s.stars} ⭐ · {new Date(s.at).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })}</span></li>
        {/each}
      </ul>
    {/if}
  {:else if tab === 'horaires'}
    <div class="zone">
      <span>{t('famille.zone')}</span>
      <span class="zones" role="group" aria-label={t('famille.zone')}>
        {#each ['', 'A', 'B', 'C'] as z (z)}
          <button class:on={(book.school_zone ?? '') === z} aria-pressed={(book.school_zone ?? '') === z} onclick={() => act(() => saveZone(z))}>{z ? t('famille.zone_lettre', { zone: z }) : t('famille.zone_aucune')}</button>
        {/each}
      </span>
      {#if nextHolidays}<span class="muted">{t('famille.prochaines_vacances', { name: nextHolidays.name, du: dayNum(nextHolidays.from), au: dayNum(until(nextHolidays)) })}</span>{/if}
    </div>
    <div class="board" style:--n={Math.max(family.length, 1)}>
      {#each family as p (p.key)}
        <article class="person" style:--c={p.color}>
          <header class="who">
            <span class="face">{#if photo(p.name)}<img src={photo(p.name)} alt="" />{:else}{initial(p.name)}{/if}</span>
            <b>{p.name}</b>
          </header>
          {#each schedulesOf(p.name) as s (s.id)}
            <div class="chore editing sched" class:sel={isSelected('horaires', s.id)}>
              <div class="crow">
                <button class="emoji" onclick={() => select('horaires', s.id)} aria-label={t('famille.choisir_icone')}>{s.icon || '🧸'}</button>
                <input class="inline" value={s.name} onchange={(e) => update('horaires', s.id, { name: e.currentTarget.value })} aria-label={t('famille.nom_horaire')} />
                <button class="x" onclick={() => remove('horaires', s.id)} aria-label={t('famille.retirer')}><Icon name="close" size={16} /></button>
              </div>
              {#if isSelected('horaires', s.id)}
                <div class="emojis">{#each EMOJIS.horaires as e (e)}<button onclick={() => update('horaires', s.id, { icon: e })}>{e}</button>{/each}</div>
              {/if}
              <div class="crow small hours">
                <input type="time" value={s.start} onchange={(e) => e.currentTarget.value && update('horaires', s.id, { start: e.currentTarget.value })} aria-label={t('famille.debut')} />
                <span>–</span>
                <input type="time" value={s.end} onchange={(e) => e.currentTarget.value && update('horaires', s.id, { end: e.currentTarget.value })} aria-label={t('famille.fin')} />
              </div>
              <div class="crow small">
                <span class="tiny">🚗 {t('famille.trajet')}</span>
                <span class="stepper">
                  <button onclick={() => setTravel(s, -5)} disabled={!s.travel} aria-label={t('famille.moins_5')}>−</button>
                  <span class="num">{s.travel ? t('famille.minutes', { n: s.travel }) : t('famille.a_la_maison')}</span>
                  <button onclick={() => setTravel(s, 5)} aria-label={t('famille.plus_5')}>+</button>
                </span>
              </div>
              {#if s.travel && isChild(p.name) && adults.length}
                {#each [['emmene', 'drop'], ['recupere', 'pick']] as [label, leg] (leg)}
                  <div class="crow small">
                    <span class="tiny">{t(`famille.${label}`)}</span>
                    <span class="days rides">
                      {#each rideDays(s) as n (n)}
                        {@const who = s.rides?.[n]?.[leg] ?? ''}
                        <button class:on={!!who} style:--c={colorOf(who)} onclick={() => cycleRide(s, n, leg)} aria-label={`${t(`famille.jour.${n}`)} · ${who || t('famille.personne')}`}>
                          {#if who}<span class="mini">{#if photo(who)}<img src={photo(who)} alt="" />{:else}{initial(who)}{/if}</span>{:else}{WEEK[n - 1]}{/if}
                        </button>
                      {/each}
                    </span>
                  </div>
                {/each}
              {/if}
              <div class="crow small">
                <span class="tiny">{t('famille.chaque_semaine')}</span>
                <span class="days">
                  {#each WEEK as d, i (i)}
                    <button class:on={s.days.includes(i + 1)} onclick={() => toggleWeekday(s, i + 1)} aria-label={t(`famille.jour.${i + 1}`)}>{d}</button>
                  {/each}
                </span>
              </div>
              {#each s.monthly as m, i (i)}
                <div class="crow small monthly">
                  <select value={m.nth} onchange={(e) => setMonthly(s, i, { nth: Number(e.currentTarget.value) })} aria-label={t('famille.du_mois')}>
                    {#each NTH as n (n)}<option value={n}>{t(n === -1 ? 'famille.nth.dernier' : `famille.nth.${n}`)}</option>{/each}
                  </select>
                  <select value={m.weekday} onchange={(e) => setMonthly(s, i, { weekday: Number(e.currentTarget.value) })} aria-label={t('famille.du_mois')}>
                    {#each [1, 2, 3, 4, 5, 6, 7] as n (n)}<option value={n}>{weekdayName(n)}</option>{/each}
                  </select>
                  <span class="tiny">{t('famille.du_mois_fin')}</span>
                  <button class="x" onclick={() => update('horaires', s.id, { monthly: s.monthly.filter((_, j) => j !== i) })} aria-label={t('famille.retirer')}><Icon name="close" size={14} /></button>
                </div>
              {/each}
              <div class="crow small wrap">
                <button class="ghostadd" onclick={() => update('horaires', s.id, { monthly: [...s.monthly, { weekday: 3, nth: 1 }] })}><Icon name="plus" size={14} />{t('famille.du_mois')}</button>
                <button class="switch" class:on={s.school} aria-pressed={s.school} onclick={() => update('horaires', s.id, { school: !s.school })}>{t('famille.hors_vacances')}</button>
              </div>
              {#if s.off?.length}
                <div class="crow small wrap">
                  <span class="tiny">{t('famille.jours_sans')}</span>
                  {#each s.off.filter((d) => d >= today) as d (d)}
                    <button class="offday" onclick={() => update('horaires', s.id, { off: s.off.filter((x) => x !== d) })} aria-label={t('famille.retablir')}>{dayNum(d)} <Icon name="close" size={12} /></button>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
          <div class="adds">
            <button class="add" onclick={() => add('horaires', { name: t('famille.nouvel_horaire'), icon: '🧸', person: p.name, start: '08:30', end: '17:00', days: [1, 2, 4, 5], monthly: [], school: false, off: [], changed: {} })}><Icon name="plus" size={18} />{t('famille.horaire')}</button>
          </div>
        </article>
      {/each}
    </div>
  {:else if tab === 'comptes'}
    <div class="counts">
      {#each allCountdowns as c (c.id)}
        <article class="count" class:sel={isSelected('comptes', c.id)} class:soon={c.left !== null && c.left <= 7}>
          {#if editing}
            <button class="emoji big" onclick={() => select('comptes', c.id)} aria-label={t('famille.choisir_icone')}>{c.icon || '🎉'}</button>
            <input class="inline cname" value={c.name} onchange={(e) => update('comptes', c.id, { name: e.currentTarget.value })} aria-label={t('famille.nom_compte')} />
            <input class="inline date" type="date" value={c.day} onchange={(e) => e.currentTarget.value && update('comptes', c.id, { day: e.currentTarget.value })} aria-label={t('famille.jour_attendu')} />
            <button class="x corner" onclick={() => remove('comptes', c.id)} aria-label={t('famille.retirer')}><Icon name="close" size={16} /></button>
            {#if isSelected('comptes', c.id)}
              <div class="emojis">{#each EMOJIS.comptes as e (e)}<button onclick={() => update('comptes', c.id, { icon: e })}>{e}</button>{/each}</div>
            {/if}
          {:else}
            <span class="cicon">{c.icon || '🎉'}</span>
            <span class="left num">{c.left === 0 ? t('famille.aujourdhui') : c.left}</span>
            {#if c.left > 0}<span class="unit">{t('famille.jours', { count: c.left })}</span>{/if}
            <span class="cname">{c.name}</span>
            <span class="muted when">{dateOf(c.day).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })}</span>
          {/if}
        </article>
      {/each}
      {#if editing}
        <button class="count add" onclick={() => add('comptes', { name: t('famille.nouveau_compte'), icon: '🎉', day: addDays(today, 30) })}><Icon name="plus" size={22} />{t('famille.compte')}</button>
      {:else if !coming.length}
        <p class="muted">{t('famille.vide_comptes')}</p>
      {/if}
    </div>
  {/if}
</section>

<style>
  .fam {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-height: calc(100dvh - 52px);
  }

  .top {
    display: flex;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }

  h1 {
    margin: 0;
    font-size: 34px;
    font-weight: 780;
    letter-spacing: -0.02em;
    margin-right: auto;
  }

  .tabs {
    display: flex;
    gap: 4px;
    padding: 4px;
    border-radius: 999px;
    background: var(--surface-2);
  }

  .tabs button,
  .edit,
  .primary,
  .shop {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 44px;
    padding: 0 18px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--ink-2);
    font: inherit;
    font-weight: 650;
    cursor: pointer;
  }

  .tabs button.on {
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow);
  }

  .edit {
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .edit.on,
  .primary {
    background: var(--ink);
    color: var(--surface);
  }

  .error {
    margin: 0;
    color: var(--alert);
  }

  .muted {
    color: var(--ink-3);
  }

  .empty {
    display: grid;
    justify-items: start;
    gap: 12px;
    font-size: 20px;
    color: var(--ink-2);
  }

  .face {
    display: grid;
    place-items: center;
    flex: none;
    width: 52px;
    height: 52px;
    border-radius: 50%;
    background: var(--c);
    color: #fff;
    font-size: 24px;
    font-weight: 780;
    overflow: hidden;
  }

  .face img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  /* ---- Schedules ---- */
  .awayline {
    margin: 0;
    padding: 8px 12px;
    border-radius: 12px;
    background: repeating-linear-gradient(135deg, color-mix(in srgb, var(--c) 16%, transparent) 0 8px, color-mix(in srgb, var(--c) 7%, transparent) 8px 16px);
    font-size: 18px;
    font-weight: 600;
  }

  .awayline.road {
    background: color-mix(in srgb, var(--c) 10%, transparent);
  }

  .stepper {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .stepper button {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 50%;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 18px;
    font-weight: 700;
    cursor: pointer;
  }

  .stepper button:disabled {
    opacity: 0.35;
  }

  .rides button.on {
    padding: 0;
    background: var(--c);
  }

  .mini {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    border-radius: 50%;
    overflow: hidden;
    color: #fff;
    font-weight: 750;
  }

  .mini img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .zone {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    margin-bottom: 14px;
    font-size: 17px;
  }

  .zones {
    display: inline-flex;
    gap: 6px;
  }

  .zones button,
  .switch,
  .ghostadd,
  .offday {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--line);
    color: var(--ink-2);
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
  }

  .zones button.on,
  .switch.on {
    background: var(--ink);
    box-shadow: none;
    color: var(--surface);
  }

  .sched .hours input,
  .sched select {
    padding: 6px 8px;
    border: 0;
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 16px;
  }

  .crow.wrap {
    flex-wrap: wrap;
  }

  /* While editing, a face takes a photo. */
  .pick {
    position: relative;
    flex: none;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
  }

  .pick .cam {
    position: absolute;
    right: -4px;
    bottom: -4px;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    background: var(--surface);
    color: var(--ink);
    box-shadow: 0 0 0 1px var(--line);
  }

  .unphoto {
    display: block;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-3);
    font-size: 14px;
    font-weight: 500;
  }

  /* ---- Today: a column per person ---- */
  .board {
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(260px, 1fr));
    gap: 16px;
    align-items: start;
    overflow-x: auto;
  }

  .person {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
    border-radius: var(--r-xl, 24px);
    background: color-mix(in srgb, var(--c) 10%, var(--surface));
  }

  .person > .who {
    display: flex;
    align-items: center;
    gap: 12px;
    font-size: 24px;
  }

  .person > .who b {
    flex: 1;
  }

  .stars {
    padding: 6px 14px;
    border-radius: 999px;
    background: var(--surface);
    font-size: 22px;
    font-weight: 780;
  }

  .routine {
    display: grid;
    gap: 8px;
    padding: 12px;
    border-radius: 18px;
    background: var(--surface);
  }

  .rname {
    font-weight: 700;
    color: var(--ink-2);
  }

  .steps {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .step {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 48px;
    padding: 4px 14px 4px 6px;
    border: 0;
    border-radius: 999px;
    background: color-mix(in srgb, var(--c) 16%, var(--surface));
    color: var(--ink);
    font: inherit;
    font-weight: 650;
    cursor: pointer;
  }

  .sicon {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: 50%;
    background: var(--surface);
    font-size: 20px;
  }

  .step.done {
    background: var(--c);
    color: #fff;
  }

  .step.done .sicon {
    background: rgb(255 255 255 / 25%);
    color: #fff;
  }

  .chores {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  button.chore {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 68px;
    padding: 8px 16px 8px 10px;
    border: 0;
    border-radius: 18px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 20px;
    font-weight: 650;
    text-align: left;
    cursor: pointer;
    transition: background 0.2s, transform 0.12s;
  }

  button.chore:active {
    transform: scale(0.98);
  }

  .cicon {
    font-size: 30px;
  }

  .cname {
    flex: 1;
  }

  .cstars {
    font-weight: 780;
    color: var(--ink-2);
  }

  button.chore.done {
    background: var(--c);
    color: #fff;
  }

  button.chore.done .cname {
    text-decoration: line-through;
    text-decoration-thickness: 2px;
  }

  button.chore.done .cstars {
    color: #fff;
    font-size: 24px;
  }

  .bravo {
    margin: 0;
    font-size: 20px;
    font-weight: 750;
    text-align: center;
  }

  /* ---- Changing in place ---- */
  .editing {
    display: grid;
    gap: 8px;
    padding: 10px;
    border-radius: 18px;
    background: var(--surface);
    outline: 2px dashed color-mix(in srgb, var(--c, var(--ink-3)) 45%, transparent);
  }

  .editing.sel {
    outline-style: solid;
  }

  .crow,
  .rrow {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .crow.small {
    justify-content: space-between;
    flex-wrap: wrap;
  }

  .inline {
    flex: 1;
    min-width: 0;
    width: 100%;
    padding: 6px 8px;
    border: 0;
    border-bottom: 2px solid var(--line);
    border-radius: 6px 6px 0 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-weight: 650;
    resize: none;
  }

  .inline:focus {
    outline: none;
    border-bottom-color: var(--ink);
    background: var(--surface-2);
  }

  .inline.big {
    font-size: 20px;
  }

  .emoji {
    display: grid;
    place-items: center;
    flex: none;
    width: 48px;
    height: 48px;
    border: 0;
    border-radius: 14px;
    background: var(--surface-2);
    font-size: 26px;
    cursor: pointer;
  }

  .emoji.big {
    width: 64px;
    height: 64px;
    font-size: 36px;
  }

  .emojis {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    grid-column: 1 / -1;
  }

  .emojis button {
    width: 44px;
    height: 44px;
    border: 0;
    border-radius: 12px;
    background: var(--surface-2);
    font-size: 24px;
    cursor: pointer;
  }

  .x {
    display: grid;
    place-items: center;
    flex: none;
    width: 34px;
    height: 34px;
    border: 0;
    border-radius: 50%;
    background: var(--surface-2);
    color: var(--ink-2);
    cursor: pointer;
  }

  .x.corner {
    position: absolute;
    top: 8px;
    right: 8px;
  }

  .days {
    display: flex;
    gap: 3px;
  }

  .days button,
  .worth button {
    width: 34px;
    height: 34px;
    border: 0;
    border-radius: 50%;
    background: var(--surface-2);
    color: var(--ink-3);
    font: inherit;
    font-weight: 750;
    cursor: pointer;
  }

  .days button.on {
    background: var(--c, var(--ink));
    color: #fff;
  }

  .worth {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 750;
  }

  .when {
    padding: 6px;
    border: 0;
    border-radius: 10px;
    background: var(--surface-2);
    color: var(--ink);
    font: inherit;
  }

  .step.editing {
    padding: 2px 4px 2px 8px;
    outline: 0;
    background: color-mix(in srgb, var(--c) 16%, var(--surface));
    border-radius: 999px;
    display: inline-flex;
  }

  .step.editing .inline {
    width: 9em;
    border-bottom-width: 1px;
  }

  .adds {
    display: flex;
    gap: 8px;
  }

  .add {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-height: 52px;
    padding: 0 16px;
    border: 2px dashed var(--line);
    border-radius: 18px;
    background: transparent;
    color: var(--ink-2);
    font: inherit;
    font-weight: 700;
    cursor: pointer;
  }

  .adds .add {
    flex: 1;
  }

  /* ---- Meals ---- */
  .weeknav {
    display: flex;
    align-items: center;
    gap: 12px;
    font-size: 20px;
    font-weight: 700;
  }

  .round {
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    border: 0;
    border-radius: 50%;
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
    cursor: pointer;
  }

  .meals {
    display: grid;
    grid-template-columns: repeat(7, minmax(170px, 1fr));
    gap: 12px;
    overflow-x: auto;
  }

  .meal {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px;
    border-radius: 20px;
    background: var(--surface);
  }

  .meal.today {
    box-shadow: 0 0 0 3px var(--warm-ink, var(--ink));
  }

  .meal header {
    display: flex;
    flex-direction: column;
  }

  .meal header b::first-letter {
    text-transform: uppercase;
  }

  .meal label {
    display: grid;
    gap: 2px;
  }

  .tiny {
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-3);
  }

  .shop {
    justify-content: center;
    background: var(--surface-2);
    color: var(--ink);
  }

  .shop.sent {
    background: color-mix(in srgb, #2c9a88 22%, var(--surface));
  }

  /* ---- Rewards ---- */
  .takers {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }

  .takers button {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    min-height: 60px;
    padding: 4px 18px 4px 4px;
    border: 0;
    border-radius: 999px;
    background: color-mix(in srgb, var(--c) 14%, var(--surface));
    color: var(--ink);
    font: inherit;
    font-size: 20px;
    font-weight: 700;
    cursor: pointer;
    opacity: 0.6;
  }

  .takers .face {
    width: 50px;
    height: 50px;
  }

  .takers button.on {
    opacity: 1;
    box-shadow: 0 0 0 3px var(--c);
  }

  .rewards,
  .counts {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: 14px;
  }

  .reward,
  .count {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 8px;
    min-height: 200px;
    padding: 18px;
    border-radius: 24px;
    background: var(--surface);
    text-align: center;
  }

  .reward.add,
  .count.add {
    align-content: center;
    min-height: 200px;
  }

  .rbutton {
    display: grid;
    justify-items: center;
    align-content: center;
    gap: 8px;
    width: 100%;
    height: 100%;
    border: 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    cursor: pointer;
  }

  .rbutton:disabled {
    cursor: default;
  }

  .reward.poor {
    opacity: 0.5;
  }

  .reward.taken {
    background: color-mix(in srgb, var(--sun, #f5b800) 30%, var(--surface));
  }

  .ricon,
  .count .cicon {
    font-size: 56px;
    line-height: 1;
  }

  .reward .rname,
  .count .cname {
    font-size: 21px;
    font-weight: 750;
    text-align: center;
  }

  .cost {
    font-size: 20px;
    font-weight: 780;
  }

  .sub {
    margin: 8px 0 0;
    font-size: 18px;
    color: var(--ink-2);
  }

  .spent {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 17px;
  }

  /* ---- Countdowns ---- */
  .count .left {
    font-size: 64px;
    font-weight: 800;
    line-height: 1;
    letter-spacing: -0.03em;
  }

  .count .unit {
    margin-top: -6px;
    font-weight: 700;
    color: var(--ink-2);
  }

  .count.soon {
    background: color-mix(in srgb, var(--sun, #f5b800) 22%, var(--surface));
  }

  .count .when::first-letter {
    text-transform: uppercase;
  }

  .inline.date {
    flex: none;
    text-align: center;
  }

  .num {
    font-variant-numeric: tabular-nums;
  }

  @media (max-width: 760px) {
    h1 {
      font-size: 28px;
    }

    .tabs {
      order: 3;
      width: 100%;
      overflow-x: auto;
    }

    .board {
      grid-template-columns: 1fr;
    }

    .meals {
      grid-template-columns: 1fr;
    }
  }
</style>
