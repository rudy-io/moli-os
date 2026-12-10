<script>
  // The house's heating calendar: its modes (named temperatures), the week
  // as seven bars — each a day's slots, a time and a mode — programmed hour
  // by hour, a day applied to as many others as wanted, and the mode applied
  // now. The day types stay hidden: a day's slots are written as its day
  // type, reusing the names the engine already holds and never dropping one
  // (the stored week may still play it). Everything is written as the engine
  // reads it — JSON on `chauffage:maison`'s own points — and every save is
  // checked there too. It stands on its own card, head of the heating page.
  import { device, value, act, reachable, num } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { DAYS, minutesOf, hhmm, programmeKey, GRID } from '../lib/schedule.js';
  import { minuteAt, dragSlot, insertSlot, addSpot, warmth } from '../lib/week.js';

  let { id } = $props();

  const MINUTES_IN_DAY = 24 * 60;
  const MAX_MODES = 8;
  const MAX_SLOTS = 6;
  const DURATIONS = [0, 30, 60, 120, 240, 480];
  /** The engine's calendar programme (crates/moli-heating/src/house.rs):
   *  the week below plays only while it is the programme in play. */
  const CALENDAR_PROGRAMME = 'Calendrier';

  const parse = (key, fallback) => {
    const raw = value(id, key);
    if (typeof raw !== 'string' || !raw) return fallback;
    try {
      return JSON.parse(raw) ?? fallback;
    } catch {
      return fallback;
    }
  };
  const modes = $derived(parse('modes', []));
  const dayTypes = $derived(parse('day_types', []));
  const week = $derived(parse('week', null));
  const active = $derived(value(id, 'mode') ?? 'programme');
  const minutes = $derived(value(id, 'mode_minutes') ?? 0);
  const until = $derived(value(id, 'mode_until'));
  const todayAs = $derived(value(id, 'today_as') ?? 'none');
  const playing = $derived(value(id, 'programme'));
  const programmeValues = $derived(device(id)?.points.find((p) => p.key === 'programme')?.kind?.values ?? []);

  const activeMode = $derived(modes.find((m) => m.name === active) ?? null);
  /** The colour of a temperature, on the week's own scale: 15 °C the coolest,
   *  23 °C the warmest — the modes' temperatures paint the bars as the room
   *  weeks always have. */
  const fill = (temp) => `color-mix(in oklab, color-mix(in oklab, var(--warm) ${warmth(temp)}%, var(--cool)) 62%, var(--surface))`;
  const deg = (temp) => (Number(temp) === 0 ? t('maison.chauffage.maison.off') : `${num(temp, temp % 1 ? 1 : 0)}°`);
  const dayName = (key) =>
    new Date(2024, 0, 1 + DAYS.indexOf(key)).toLocaleDateString(locale(), { weekday: 'short' }).replace('.', '');

  /** The week as shown: one bar a day, its segments coloured by the mode. */
  const weekView = $derived(
    DAYS.map((day) => {
      const slots = dayTypes.find((d) => d.name === (week?.[day] ?? ''))?.slots ?? [];
      const segments = slots.map((slot, i) => {
        const start = minutesOf(slot.time) ?? 0;
        const end = i + 1 < slots.length ? (minutesOf(slots[i + 1].time) ?? MINUTES_IN_DAY) : MINUTES_IN_DAY;
        const mode = modes.find((m) => m.name === slot.mode);
        return {
          width: ((end - start) / MINUTES_IN_DAY) * 100,
          at: start,
          mode: slot.mode,
          temp: mode ? deg(mode.temp) : '',
          color: fill(mode ? mode.temp : 0),
        };
      });
      return { day, segments };
    }),
  );

  /** A minute of the day as a share of the 24 h, for the editors. */
  const pct = (min) => `${(min / MINUTES_IN_DAY) * 100}%`;

  /** What a day bar says to a screen reader: the day, then its slots — mode
   *  and hour — so the bar is not just « programmer lundi ». */
  const dayLabel = (row) =>
    row.segments.length
      ? t('maison.chauffage.maison.editer_jour_slots', {
          day: dayName(row.day),
          slots: row.segments.map((seg) => `${seg.mode} ${hhmm(seg.at)}`).join(', '),
        })
      : t('maison.chauffage.maison.editer_jour', { day: dayName(row.day) });

  // A boundary dragged in the day's timeline: the draft takes it as it moves,
  // and the day leaves by « Enregistrer », like every other edit here.
  let typeDrag = null;
  /** The day's timeline: its slots as bands over 0 → 24 h, coloured by the mode. */
  const typeBands = (d) => {
    const mins = (d.slots ?? []).map((s) => minutesOf(s.time) ?? 0);
    return (d.slots ?? []).map((s, i) => {
      const mode = modes.find((m) => m.name === s.mode);
      const start = mins[i];
      const end = mins[i + 1] ?? MINUTES_IN_DAY;
      return { start, span: Math.max(0, end - start), mode: s.mode, temp: mode ? deg(mode.temp) : '', color: fill(mode ? mode.temp : 0) };
    });
  };
  function grabSlot(e, index) {
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    typeDrag = { index, bar: e.currentTarget.parentElement };
  }
  function moveSlot(e) {
    if (!typeDrag || !dayDraft) return;
    const box = typeDrag.bar.getBoundingClientRect();
    dayDraft.slots = dragSlot(dayDraft.slots, typeDrag.index, minuteAt(e.clientX - box.left, box.width));
  }
  function releaseSlot() {
    typeDrag = null;
  }
  // Arrow keys move a boundary by the grid, as in the room's week.
  function keySlot(e, index) {
    const delta = { ArrowLeft: -GRID, ArrowRight: GRID, ArrowDown: -GRID, ArrowUp: GRID }[e.key];
    if (!delta || !dayDraft) return;
    e.preventDefault();
    dayDraft.slots = dragSlot(dayDraft.slots, index, (minutesOf(dayDraft.slots[index].time) ?? 0) + delta);
  }

  // One day edited at a time; its draft the day's slots, saved with the days
  // it is applied to.
  let openDay = $state('');
  let dayDraft = $state(null);
  let applyTo = $state({});
  let dayErr = $state('');
  let busy = $state(false);

  function toggleDay(day) {
    if (openDay === day) {
      openDay = '';
      dayDraft = null;
      return;
    }
    openDay = day;
    dayErr = '';
    applyTo = {};
    const slots = dayTypes.find((d) => d.name === (week?.[day] ?? ''))?.slots ?? [];
    dayDraft = {
      slots: (slots.length ? slots : [{ time: '00:00', mode: modes[0]?.name ?? '' }]).map((s) => ({
        time: s.time,
        mode: s.mode,
      })),
    };
  }

  /** A new slot lands in the middle of the day's longest stretch, on the
   *  grid — where the room's day editor puts one — and takes its place in
   *  time, never after the last. When no stretch can take one, nothing is
   *  added: the button says so by staying down. */
  function addSlot() {
    if (!dayDraft || dayDraft.slots.length >= MAX_SLOTS) return;
    const at = addSpot(dayDraft.slots);
    if (at == null) return;
    dayDraft.slots = insertSlot(dayDraft.slots, { time: hhmm(at), mode: modes[0]?.name ?? '' });
  }

  /** The names this card generates for itself (« Jour 3 »): only those may
   *  be taken over as free names — a day type someone wrote keeps its slots. */
  const generatedName = (name) => {
    const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const [head, tail = ''] = t('maison.chauffage.maison.journee_auto').split('{n}');
    return new RegExp(`^${esc(head)}\\d+${esc(tail)}$`).test(name);
  };

  /** The day's save: its slots as its day type — its own name kept when no
   *  other day plays it (or when the shape fits), a held-elsewhere name or
   *  a new one otherwise — then the week pointing at them. null-free: `act`
   *  never throws, a refusal comes back as its own note, and the draft is
   *  kept so the day can be retried. */
  async function saveDay() {
    if (!reachable(id)) {
      dayErr = t('maison.chauffage.maison.hors_ligne');
      return;
    }
    const slots = [...(dayDraft?.slots ?? [])]
      .map((s) => ({ time: String(s.time ?? ''), mode: String(s.mode ?? '') }))
      .sort((a, b) => (minutesOf(a.time) ?? 0) - (minutesOf(b.time) ?? 0));
    const known = (name) => modes.some((m) => m.name === name);
    let bad = slots.length < 1 || slots.length > MAX_SLOTS || slots[0].time !== '00:00';
    for (let i = 0; i < slots.length && !bad; i += 1) {
      if (!known(slots[i].mode)) bad = true;
      const mine = minutesOf(slots[i].time);
      const before = i > 0 ? minutesOf(slots[i - 1].time) : -1;
      // On the quarter-hour grid, as the timeline's own steps: 07:07 is not.
      if (mine == null || mine % GRID !== 0 || (i > 0 && mine <= before)) bad = true;
    }
    if (bad) {
      dayErr = t('maison.chauffage.maison.err_jour');
      return;
    }
    const targets = DAYS.filter((d) => d === openDay || applyTo[d] === true);
    const types = dayTypes.map((d) => ({ name: d.name, slots: d.slots.map((s) => ({ time: s.time, mode: s.mode })) }));
    const holds = (name) => types.find((d) => d.name === name);
    const same = (ty) => JSON.stringify(ty.slots) === JSON.stringify(slots);
    // A name is free when no day's week plays it but the one being saved —
    // the days saved together take the new shape as one, so they hold no
    // name against each other.
    const played = (name, day) => DAYS.some((d) => d !== day && !targets.includes(d) && (week?.[d] ?? '') === name);
    const taken = new Set();
    const byShape = new Map();
    let fresh = 1;
    const next = { ...(week ?? {}) };
    for (const day of targets) {
      const current = week?.[day] ?? '';
      let name = '';
      if (holds(current) && (!played(current, day) || same(holds(current)))) {
        name = current;
      } else {
        name = byShape.get(JSON.stringify(slots)) ?? '';
        // Only the names this card generates are free to take over: a day
        // type written by hand or through the API keeps the slots it holds.
        const orphan = name
          ? undefined
          : types.find((d) => !taken.has(d.name) && generatedName(d.name) && !DAYS.some((x) => (week?.[x] ?? '') === d.name));
        if (orphan) name = orphan.name;
        else if (!name && types.length >= 8) {
          dayErr = t('maison.chauffage.maison.err_types_plein');
          return;
        } else if (!name) {
          do {
            name = t('maison.chauffage.maison.journee_auto', { n: fresh });
            fresh += 1;
          } while (types.some((d) => programmeKey(d.name) === programmeKey(name)));
          types.push({ name, slots: [] });
        }
      }
      taken.add(name);
      byShape.set(JSON.stringify(slots), name);
      holds(name).slots = slots.map((s) => ({ ...s }));
      next[day] = name;
    }
    // The engine reads a week that is not the full seven as empty and refuses
    // to write one: on a fresh house the days not being saved take the type
    // just saved, so the week always arrives complete.
    const filled = next[openDay] ?? '';
    for (const day of DAYS) if (!next[day]) next[day] = filled;
    busy = true;
    const written = await act(`${id}/day_types`, JSON.stringify(types), t('maison.chauffage.maison.enregistrer'));
    if (written === 'ok' || written === 'held') {
      const replanned = await act(`${id}/week`, JSON.stringify(next), t('maison.chauffage.maison.enregistrer'));
      if (replanned === 'ok' || replanned === 'held') {
        dayErr = '';
        openDay = '';
        dayDraft = null;
      }
    }
    busy = false;
  }

  // The modes editor: one open at a time, its draft a copy of the points',
  // saved whole.
  let open = $state(false);
  let modeDraft = $state(null);
  let modesErr = $state('');

  function toggleModes() {
    open = !open;
    modesErr = '';
    if (open) modeDraft = modes.map((m) => ({ name: m.name, temp: m.temp }));
  }

  const named = (list) =>
    list.length > 0 &&
    list.length <= MAX_MODES &&
    list.every(
      (x) =>
        typeof x.name === 'string' &&
        x.name.trim() &&
        x.name === x.name.trim() &&
        x.name.length <= 40 &&
        programmeKey(x.name) !== '',
    );

  async function saveModes() {
    if (!reachable(id)) {
      modesErr = t('maison.chauffage.maison.hors_ligne');
      return;
    }
    // An emptied temperature is no temperature: it stays a refusal, never a
    // silent 0 °C mode.
    const list = (modeDraft ?? []).map((m) => ({
      name: String(m.name ?? '').trim(),
      temp: m.temp === '' || m.temp == null ? Number.NaN : Number(m.temp),
    }));
    const bad = () => {
      modesErr = t('maison.chauffage.maison.err_modes');
    };
    if (!named(list)) return bad();
    // « programme » is the house's own word for the calendar playing: the
    // engine refuses it as a mode's name, the card says it first.
    if (list.some((m) => m.name === 'programme')) return bad();
    if (list.some((m) => !Number.isFinite(m.temp) || m.temp < 0 || m.temp > 30 || (m.temp * 2) % 1 !== 0)) {
      return bad();
    }
    if (new Set(list.map((m) => programmeKey(m.name))).size !== list.length) return bad();
    busy = true;
    const written = await act(`${id}/modes`, JSON.stringify(list), t('maison.chauffage.maison.enregistrer'));
    busy = false;
    if (written !== 'ok' && written !== 'held') return;
    modesErr = '';
    modeDraft = null;
    open = false;
  }

  async function applyMode(name) {
    if (name === active || !reachable(id)) return;
    await act(
      `${id}/mode`,
      name,
      t('maison.chauffage.maison.action_mode', { name: name === 'programme' ? t('maison.chauffage.maison.au_calendrier') : name }),
    ).catch(() => {});
  }
</script>

<section class="card maison" class:unreachable={!reachable(id)}>
  <div class="card-head">
    <h2>{t('maison.chauffage.maison.titre')}</h2>
  </div>
  <p class="muted">{t('maison.chauffage.maison.aide')}</p>
  <p class="state">
    {active === 'programme'
      ? t('maison.chauffage.maison.au_calendrier')
      : `${active} · ${deg(activeMode?.temp ?? 0)}`}
    {#if activeMode && until}
      · {t('maison.chauffage.maison.jusqu_a', {
        time: new Date(until).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }),
      })}
    {/if}
  </p>

  <div class="modes">
    <button class="pill" aria-pressed={active === 'programme'} onclick={() => applyMode('programme')}>
      {t('maison.chauffage.maison.au_calendrier')}
    </button>
    {#each modes as m (m.name)}
      <button class="pill" aria-pressed={active === m.name} onclick={() => applyMode(m.name)}>
        {m.name} · {deg(m.temp)}
      </button>
    {/each}
  </div>

  {#if activeMode}
    <div class="row">
      <label class="field">
        <span>{t('maison.chauffage.maison.duree')}</span>
        <select
          value={minutes}
          onchange={(e) => reachable(id) && act(`${id}/mode_minutes`, Number(e.currentTarget.value), t('maison.chauffage.maison.action_duree')).catch(() => {})}
        >
          {#each DURATIONS as d (d)}
            <option value={d}>{d === 0 ? t('maison.chauffage.maison.duree_minuit') : t('maison.chauffage.maison.duree_n_h', { n: num(d / 60, d % 60 ? 1 : 0) })}</option>
          {/each}
        </select>
      </label>
    </div>
  {/if}

  <div class="row">
    <label class="field">
      <span>{t('maison.chauffage.maison.programme_en_jeu')}</span>
      <select
        value={playing ?? ''}
        onchange={(e) =>
          reachable(id) &&
          act(`${id}/programme`, e.currentTarget.value, t('maison.chauffage.maison.action_programme', { name: e.currentTarget.value })).catch(() => {})}
      >
        {#each programmeValues as p (p)}
          <option value={p}>{p}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span>{t('maison.chauffage.maison.aujourdhui_comme')}</span>
      <select
        value={todayAs}
        onchange={(e) => reachable(id) && act(`${id}/today_as`, e.currentTarget.value, t('maison.chauffage.maison.action_jour', { day: dayName(e.currentTarget.value) })).catch(() => {})}
      >
        <option value="none">{t('maison.chauffage.maison.jour_normal')}</option>
        {#each DAYS as d (d)}
          <option value={d}>{dayName(d)}</option>
        {/each}
      </select>
    </label>
  </div>
  {#if playing != null && playing !== CALENDAR_PROGRAMME && (modes.length || dayTypes.length || week)}
    <p class="muted">{t('maison.chauffage.maison.calendrier_inactif', { name: CALENDAR_PROGRAMME })}</p>
  {/if}

  <h3>{t('maison.chauffage.maison.semaine')}</h3>
  {#if !modes.length}
    <p class="muted">{t('maison.chauffage.maison.vide')}</p>
  {:else}
    <div class="strip">
      <div class="strip-ticks" aria-hidden="true">
        {#each [0, 6, 12, 18, 24] as h (h)}
          <small style="left: {(h * 60 / MINUTES_IN_DAY) * 100}%">{h}h</small>
        {/each}
      </div>
      {#each weekView as row (row.day)}
        <button
          class="strip-row"
          class:open={openDay === row.day}
          aria-expanded={openDay === row.day}
          aria-label={dayLabel(row)}
          onclick={() => toggleDay(row.day)}
        >
          <span class="strip-day">{dayName(row.day)}</span>
          <span class="strip-bar">
            {#each row.segments as seg, i (i)}
              <span class="strip-seg" style="width: {seg.width}%; background: {seg.color}" title="{seg.mode}">{seg.temp}</span>
            {/each}
          </span>
        </button>
      {/each}
    </div>

    {#if openDay && dayDraft}
      <div class="editor">
        <p class="muted">{t('maison.chauffage.maison.editer_jour_titre', { day: dayName(openDay) })}</p>
        <div class="timeline">
          <div class="tl-bar">
            {#each typeBands(dayDraft) as b, k (k)}
              <div
                class="tl-band"
                style:left={pct(b.start)}
                style:width={pct(b.span)}
                style:background={b.color}
                title={t('maison.chauffage.semaine.creneau', { from: hhmm(b.start), to: hhmm((b.start + b.span) % MINUTES_IN_DAY), temp: b.temp })}
              >
                {#if b.span >= 110}{b.temp}{/if}
              </div>
            {/each}
            {#each dayDraft.slots as s, j (j)}
              {#if j > 0}
                <button
                  class="edge"
                  style:left={pct(minutesOf(s.time) ?? 0)}
                  aria-label={t('maison.chauffage.maison.creneau_limite', { time: hhmm(minutesOf(s.time) ?? 0) })}
                  onpointerdown={(e) => grabSlot(e, j)}
                  onpointermove={moveSlot}
                  onpointerup={releaseSlot}
                  onpointercancel={releaseSlot}
                  onkeydown={(e) => keySlot(e, j)}
                ><span>{hhmm(minutesOf(s.time) ?? 0)}</span></button>
              {/if}
            {/each}
          </div>
          <button
            class="pill tl-add"
            disabled={dayDraft.slots.length >= MAX_SLOTS || addSpot(dayDraft.slots) == null}
            onclick={addSlot}
            title={t('maison.chauffage.maison.creneau_ajouter')}
            aria-label={t('maison.chauffage.maison.creneau_ajouter')}
          >+</button>
        </div>
        {#each dayDraft.slots as s, i (i)}
          <div class="edit-row slot">
            <input type="time" step={900} bind:value={s.time} aria-label={t('maison.chauffage.maison.creneau_heure')} />
            <select bind:value={s.mode} aria-label={t('maison.chauffage.maison.creneau_mode')}>
              {#each modes as m (m.name)}
                <option value={m.name}>{m.name} · {deg(m.temp)}</option>
              {/each}
            </select>
            <button
              class="pill"
              disabled={dayDraft.slots.length <= 1}
              onclick={() => (dayDraft.slots = dayDraft.slots.filter((_, j) => j !== i))}
              aria-label={t('maison.chauffage.maison.supprimer')}
            >✕</button>
          </div>
        {/each}
        <div class="row replique">
          <span>{t('maison.chauffage.maison.appliquer_a')}</span>
          {#each DAYS as d (d)}
            {#if d !== openDay}
              <label class="chip">
                <input type="checkbox" checked={applyTo[d] === true} onchange={(e) => (applyTo[d] = e.currentTarget.checked)} />
                {dayName(d)}
              </label>
            {/if}
          {/each}
        </div>
        <div class="row">
          <button class="pill" disabled={busy} onclick={saveDay}>{t('maison.chauffage.maison.enregistrer')}</button>
          <button class="link" onclick={() => (openDay = '')}>{t('maison.chauffage.maison.annuler')}</button>
          {#if dayErr}<span class="err">{dayErr}</span>{/if}
        </div>
      </div>
    {/if}

    <p class="muted">{t('maison.chauffage.maison.semaine_aide')}</p>
  {/if}

  <div class="edits">
    <button class="pill" aria-pressed={open} onclick={toggleModes}>
      {t('maison.chauffage.maison.modes')}
    </button>
  </div>

  {#if open && modeDraft}
    <div class="editor">
      {#each modeDraft as m, i (i)}
        <div class="edit-row">
          <input type="text" bind:value={m.name} maxlength={40} placeholder={t('maison.chauffage.maison.mode_nom')} aria-label={t('maison.chauffage.maison.mode_nom')} />
          <input type="number" bind:value={m.temp} min={0} max={30} step={0.5} aria-label={t('maison.chauffage.maison.mode_temp')} />
          <button class="pill" onclick={() => (modeDraft = modeDraft.filter((_, j) => j !== i))} aria-label={t('maison.chauffage.maison.supprimer')}>✕</button>
        </div>
      {/each}
      <div class="row">
        <button class="link" onclick={() => (modeDraft = [...(modeDraft ?? []), { name: '', temp: 19 }])}>{t('maison.chauffage.maison.mode_ajouter')}</button>
        <button class="pill" disabled={busy} onclick={saveModes}>{t('maison.chauffage.maison.enregistrer')}</button>
      </div>
      {#if modesErr}<p class="err">{modesErr}</p>{/if}
    </div>
  {/if}
</section>

<style>
  .maison {
    display: grid;
    gap: 12px;
    padding: 16px 18px;
    border-radius: var(--r-md);
    background: var(--surface-2);
  }
  .unreachable {
    opacity: 0.5;
  }
  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }
  .card-head h2 {
    font-size: 17px;
    font-weight: 650;
  }
  .state {
    margin: 0;
    font-size: 13px;
    color: var(--warm-ink);
    font-weight: 650;
  }
  h3 {
    font-size: 11.5px;
    font-weight: 650;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--ink-3);
    margin: 4px 0 0;
  }
  .muted {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-2);
  }
  .err {
    margin: 0;
    font-size: 12.5px;
    color: var(--danger, #b04a32);
  }
  .modes {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: none;
    border-radius: 999px;
    padding: 8px 12px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .pill[aria-pressed='true'] {
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-weight: 650;
  }
  .pill:disabled {
    opacity: 0.6;
    cursor: default;
  }
  .link {
    border: none;
    background: none;
    padding: 4px 0;
    color: var(--ink-2);
    font: inherit;
    font-size: 13px;
    text-decoration: underline;
    cursor: pointer;
    text-align: left;
  }
  .link:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 18px;
    flex-wrap: wrap;
  }
  .field {
    display: grid;
    gap: 4px;
    font-size: 12.5px;
  }
  .field select {
    border: none;
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    padding: 6px 8px;
  }
  .strip {
    display: grid;
    gap: 4px;
  }
  .strip-ticks {
    position: relative;
    height: 14px;
    margin-left: 48px;
  }
  .strip-ticks small {
    position: absolute;
    transform: translateX(-50%);
    font-size: 10.5px;
    color: var(--ink-3);
  }
  .strip-ticks small:first-child {
    transform: none;
  }
  .strip-ticks small:last-child {
    transform: translateX(-100%);
  }
  .strip-row {
    display: grid;
    grid-template-columns: 40px minmax(0, 1fr);
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 2px;
    border: none;
    border-radius: 8px;
    background: none;
    cursor: pointer;
    text-align: left;
  }
  .strip-row.open {
    background: var(--warm-soft);
  }
  .strip-day {
    font-size: 12px;
    color: var(--ink-2);
    font-weight: 600;
  }
  .strip-bar {
    display: flex;
    height: 30px;
    border-radius: 6px;
    overflow: hidden;
    background: var(--surface);
  }
  .strip-seg {
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 11px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
  }
  .edits {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
    padding-top: 6px;
    border-top: 1px solid var(--surface-3);
  }
  .editor {
    display: grid;
    gap: 8px;
    padding: 10px;
    border-radius: var(--r-md);
    background: var(--surface);
  }
  .edit-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .edit-row.slot {
    padding-left: 12px;
  }
  .timeline {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 8px;
    padding-left: 12px;
  }
  .tl-bar {
    position: relative;
    height: 28px;
    border: 1px solid var(--surface-3);
    border-radius: 8px;
    overflow: hidden;
    background: var(--surface-2);
    touch-action: none;
  }
  .tl-band {
    position: absolute;
    top: 0;
    bottom: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
  }
  .tl-add {
    width: 30px;
    height: 30px;
    justify-content: center;
    padding: 0;
    border-radius: 8px;
    font-size: 17px;
    line-height: 1;
  }
  .edge {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 18px;
    margin-left: -9px;
    padding: 0;
    border: none;
    background: none;
    cursor: ew-resize;
    touch-action: none;
  }
  .edge::before {
    content: '';
    position: absolute;
    top: 6px;
    bottom: 6px;
    left: 8px;
    width: 2px;
    border-radius: 1px;
    background: var(--surface);
    box-shadow: 0 0 0 1px color-mix(in oklab, var(--ink) 25%, transparent);
  }
  .edge span {
    position: absolute;
    left: 50%;
    bottom: 100%;
    transform: translateX(-50%);
    font-size: 10.5px;
    color: var(--ink);
    background: var(--surface);
    padding: 0 3px;
    border-radius: 4px;
    opacity: 0;
    pointer-events: none;
  }
  .edge:hover span,
  .edge:focus-visible span,
  .edge:active span {
    opacity: 1;
    bottom: auto;
    top: 2px;
  }
  .edge:focus-visible {
    outline: 2px solid var(--ink);
    outline-offset: -2px;
  }
  .replique > span {
    font-size: 12.5px;
    color: var(--ink-2);
    font-weight: 600;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12.5px;
    color: var(--ink-2);
  }
  .edit-row input,
  .edit-row select {
    border: 1px solid var(--surface-3);
    border-radius: 8px;
    background: var(--surface-2);
    color: var(--ink);
    font: inherit;
    font-size: 13px;
    padding: 6px 8px;
    min-width: 0;
  }
  .edit-row input[type='text'] {
    flex: 1;
  }
  .edit-row input[type='number'] {
    width: 90px;
  }
  .edit-row input[type='time'] {
    width: 100px;
  }
  .edit-row select {
    flex: 1;
  }
</style>