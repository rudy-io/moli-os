<script>
  import { onMount } from 'svelte';
  import { hub, home, note } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { calendarPresent, entries, byMonth, monthName, span, ongoing, weekends, DOTS } from '../lib/calendars.js';
  import Icon from './Icon.svelte';

  /** Système › Calendrier: the house's calendars and the public holidays,
   *  the twelve months ahead (`/api/calendars`). Shown in a house with a
   *  `calendar` driver. Three months first, the twelve on request. A person
   *  (house code) adds and removes the house's own events (`managed`) and
   *  replaces a declared calendar by an `.ics` (#375). */
  const FIRST_MONTHS = 3;

  let data = $state(null);
  let error = $state('');
  let all = $state(false);
  // The online calendar whose address is being given, and the address typed.
  let giving = $state(null);
  let address = $state('');
  let busy = $state(false);

  /** An online calendar's secret address, given by a person (code asked):
   *  kept encrypted by Moli, never shown again. */
  async function give() {
    const c = giving;
    if (!c) return;
    busy = true;
    try {
      const res = await fetch('/api/calendars/online', {
        method: 'PUT',
        headers: { 'content-type': 'application/json', 'x-moli-origin': 'ui' },
        body: JSON.stringify({ instance: c.instance, id: c.id, url: address.trim() }),
      });
      if (res.status === 403) {
        home.held = { label: t('systeme.calendrier.adresse_titre', { nom: c.name }), reason: 'ton code', custom: give };
        return;
      }
      const body = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(body.error ?? res.statusText);
      giving = null;
      address = '';
      note(t('systeme.calendrier.adresse_gardee', { nom: c.name }), 'info');
      // The driver fetches it within the minute.
      setTimeout(load, 70_000);
      await load();
    } catch (e) {
      note(t('systeme.calendrier.adresse_erreur', { message: e.message }), 'error');
    } finally {
      busy = false;
    }
  }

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
  const person = $derived(!!hub.session?.human);
  const own = $derived(data?.calendars?.find((c) => c.managed) ?? null);
  const others = $derived(data?.calendars?.filter((c) => !c.managed) ?? []);

  let name = $state('');
  let first = $state('');
  let last = $state('');
  let calm = $state(false);
  let said = $state('');

  /** A change asked of Moli: the answer's error said, then the list read again. */
  async function change(url, init, done) {
    busy = true;
    try {
      const res = await fetch(url, init);
      const body = res.status === 204 ? {} : await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(body.error ?? res.statusText);
      said = done(body);
      await load();
      return true;
    } catch (err) {
      said = t('systeme.calendrier.refuse', { erreur: err.message });
      return false;
    } finally {
      busy = false;
    }
  }

  async function add(event) {
    event.preventDefault();
    const body = { name, first, last: last || first, quiet: calm };
    const ok = await change(
      `/api/calendars/${encodeURIComponent(own.instance)}/events`,
      { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) },
      () => t('systeme.calendrier.ajoute', { nom: name.trim() }),
    );
    if (ok) {
      name = first = last = '';
      calm = false;
    }
  }

  /** An event of the house's calendar changed: name, days, quiet. */
  function update(item, changes, done) {
    const body = { name: item.name, first: item.first, last: item.last, quiet: item.quiet, ...changes };
    return change(
      `/api/calendars/${encodeURIComponent(item.instance)}/events/${encodeURIComponent(item.uid)}`,
      { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) },
      done,
    );
  }

  /** Quiet or not, in one click (undone the same way). */
  function toggleQuiet(item) {
    update(item, { quiet: !item.quiet }, () =>
      t(item.quiet ? 'systeme.calendrier.calme_retire' : 'systeme.calendrier.calme_ajoute', { nom: item.name }),
    );
  }

  // The line being changed in full (its uid), and its fields.
  let editing = $state(null);
  let draft = $state({ name: '', first: '', last: '', quiet: false });

  function edit(item) {
    editing = item.uid;
    draft = { name: item.name, first: item.first, last: item.last, quiet: item.quiet };
  }

  async function save(event, item) {
    event.preventDefault();
    const ok = await update(item, { ...draft, last: draft.last || draft.first }, () =>
      t('systeme.calendrier.modifie', { nom: draft.name.trim() }),
    );
    if (ok) editing = null;
  }

  function remove(item) {
    if (!confirm(t('systeme.calendrier.retirer_question', { nom: item.name }))) return;
    change(
      `/api/calendars/${encodeURIComponent(item.instance)}/events/${encodeURIComponent(item.uid)}`,
      { method: 'DELETE' },
      () => t('systeme.calendrier.retire', { nom: item.name }),
    );
  }

  async function replace(calendar, input) {
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    if (!confirm(t('systeme.calendrier.remplacer_question', { nom: calendar.name, fichier: file.name }))) return;
    change(
      `/api/calendars/${encodeURIComponent(calendar.instance)}/${encodeURIComponent(calendar.id)}`,
      { method: 'PUT', headers: { 'Content-Type': 'text/calendar' }, body: await file.arrayBuffer() },
      (read) => t('systeme.calendrier.remplace', { nom: calendar.name, n: read.events ?? 0 }),
    );
  }
  const months = $derived(byMonth(entries(data), data?.today, data?.until));
  // Weekends are quiet days (always, for now: see #375).
  const quietWeekends = $derived(data?.quiet_weekends ?? true);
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

    {#if own}
      <p class="muted role">{t('systeme.calendrier.maison_role', { nom: own.name })}</p>
    {/if}
    {#if person && own}
      <form class="add" onsubmit={add}>
        <input bind:value={name} maxlength="80" required placeholder={t('systeme.calendrier.nom_evenement')} aria-label={t('systeme.calendrier.nom_evenement')} />
        <label>{t('systeme.calendrier.du')} <input type="date" bind:value={first} required /></label>
        <label>{t('systeme.calendrier.au')} <input type="date" bind:value={last} min={first} /></label>
        <label class="calm"><input type="checkbox" bind:checked={calm} />{t('systeme.calendrier.jour_calme')}</label>
        <button disabled={busy}><Icon name="plus" size={16} />{t('systeme.calendrier.ajouter', { nom: own.name })}</button>
      </form>
    {/if}
    {#if said}<p class="said" role="status">{said}</p>{/if}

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

      {#each data.calendars.filter((c) => c.online) as c (`${c.instance}:${c.id}`)}
        <div class="online">
          <span class="ico" class:done={c.address}><Icon name={c.address ? 'ok' : 'lock'} size={16} /></span>
          <span class="text">
            <b>{c.name}</b>
            <small class="muted">{c.address ? t('systeme.calendrier.adresse_donnee') : t('systeme.calendrier.adresse_absente')}</small>
          </span>
          <button class="btn" onclick={() => { giving = giving?.id === c.id && giving?.instance === c.instance ? null : c; address = ''; }}>
            {c.address ? t('systeme.calendrier.remplacer') : t('systeme.calendrier.donner')}
          </button>
        </div>
        {#if giving?.id === c.id && giving?.instance === c.instance}
          <form class="give" onsubmit={(e) => (e.preventDefault(), give())} autocomplete="off">
            <label>
              {t('systeme.calendrier.adresse_label')}
              <input bind:value={address} type="password" inputmode="url" spellcheck="false" autocomplete="off" placeholder="https://calendar.google.com/calendar/ical/…/basic.ics" />
            </label>
            <small class="muted">{t('systeme.calendrier.adresse_aide')}</small>
            <button class="btn primary" disabled={busy || !address.trim()}>{busy ? '…' : t('systeme.calendrier.enregistrer')}</button>
          </form>
        {/if}
      {/each}
      {#each data.calendars.filter((c) => !c.read && !(c.online && c.address === false)) as c (`${c.instance}:${c.id}`)}
        <p class="problem"><Icon name="warning" size={16} />{c.problem ?? t('systeme.calendrier.illisible', { nom: c.name })}</p>
      {/each}
      {#each data.calendars.filter((c) => c.more) as c (`${c.instance}:${c.id}`)}
        <p class="muted small">{t('systeme.calendrier.plus', { nom: c.name, n: c.events.length })}</p>
      {/each}

      {#if months.every((m) => m.items.length === 0)}
        <p class="muted">{t('systeme.calendrier.rien')}</p>
      {/if}
      {#if months.length}
        <div class="months">
          {#each shown as month (month.key)}
            <div class="month">
              <h3>{monthName(month.key, locale())}</h3>
              <ul>
                {#if quietWeekends && weekends(month.key, data.today, data.until)}
                  <li class="weekends">
                    <span class="dot hollow"></span>
                    <span class="when">{t('systeme.calendrier.week_ends')}</span>
                    <span class="name">{weekends(month.key, data.today, data.until)}</span>
                    <span class="quiet"><small class="tag">{t('systeme.calendrier.jour_calme')}</small></span>
                  </li>
                {/if}
                {#each month.items as item, i (`${item.first}:${item.index}:${i}`)}
                  {#if person && item.uid && editing === item.uid}
                    <li class="editing">
                      <form class="add" onsubmit={(e) => save(e, item)}>
                        <input bind:value={draft.name} maxlength="80" required aria-label={t('systeme.calendrier.nom_evenement')} />
                        <label>{t('systeme.calendrier.du')} <input type="date" bind:value={draft.first} required /></label>
                        <label>{t('systeme.calendrier.au')} <input type="date" bind:value={draft.last} min={draft.first} /></label>
                        <label class="calm"><input type="checkbox" bind:checked={draft.quiet} />{t('systeme.calendrier.jour_calme')}</label>
                        <button disabled={busy}><Icon name="save" size={16} />{t('systeme.calendrier.enregistrer')}</button>
                        <button type="button" class="plain" disabled={busy} onclick={() => remove(item)}><Icon name="trash" size={16} />{t('systeme.calendrier.supprimer')}</button>
                        <button type="button" class="plain" onclick={() => (editing = null)}>{t('systeme.calendrier.annuler')}</button>
                      </form>
                    </li>
                  {:else}
                    <li class:now={ongoing(item, data.today)}>
                      <span class="dot" style:background={dot(item.index)} title={item.calendar ?? t('systeme.calendrier.ferie')}></span>
                      <span class="when">{span(item, locale())}</span>
                      {#if person && item.uid}
                        <button class="name link" onclick={() => edit(item)} title={t('systeme.calendrier.modifier', { nom: item.name })}>{item.name}</button>
                      {:else}
                        <span class="name">{item.name}</span>
                      {/if}
                      <span class="quiet">
                        {#if item.quiet}<small class="tag">{t('systeme.calendrier.jour_calme')}</small>{/if}
                        {#if ongoing(item, data.today)}<small class="tag now-tag">{t('systeme.calendrier.en_cours')}</small>{/if}
                      </span>
                      {#if person && item.uid}
                        <span class="actions">
                          <button class="act" class:on={item.quiet} disabled={busy} onclick={() => toggleQuiet(item)}
                            aria-pressed={item.quiet}
                            title={t(item.quiet ? 'systeme.calendrier.retirer_calme' : 'systeme.calendrier.marquer_calme', { nom: item.name })}
                            aria-label={t(item.quiet ? 'systeme.calendrier.retirer_calme' : 'systeme.calendrier.marquer_calme', { nom: item.name })}><Icon name="moon" size={16} /></button>
                          <button class="act" disabled={busy} onclick={() => remove(item)}
                            title={t('systeme.calendrier.retirer', { nom: item.name })}
                            aria-label={t('systeme.calendrier.retirer', { nom: item.name })}><Icon name="trash" size={16} /></button>
                        </span>
                      {/if}
                    </li>
                  {/if}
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

      {#if person && others.length}
        <div class="imports">
          {#each others as c (`${c.instance}:${c.id}`)}
            <label class="ghost file">
              <Icon name="calendar" size={16} />{t('systeme.calendrier.remplacer', { nom: c.name })}
              <input type="file" accept=".ics,text/calendar" disabled={busy} onchange={(e) => replace(c, e.currentTarget)} />
            </label>
          {/each}
        </div>
      {/if}
    {/if}
  </section>
{/if}

<style>
  .online {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 12px;
    border-radius: var(--r-sm);
    background: var(--surface-2);
  }

  .online .ico {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 50%;
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .online .ico.done {
    background: var(--good-soft);
    color: var(--good);
  }

  .online .text {
    display: grid;
    flex: 1;
    min-width: 0;
    font-size: 14px;
  }

  .give {
    display: grid;
    gap: 8px;
    padding: 4px 2px;
  }

  .give label {
    display: grid;
    gap: 6px;
    font-size: 13px;
    font-weight: 600;
  }

  .give input {
    min-height: 42px;
    padding: 0 12px;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }

  .btn {
    flex: none;
    justify-self: start;
    border: 0;
    padding: 9px 16px;
    border-radius: 999px;
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--ink);
    font: inherit;
    font-size: 13.5px;
    font-weight: 650;
    cursor: pointer;
  }

  .btn.primary {
    background: var(--cool);
    color: var(--on-cool);
  }

  .btn:disabled {
    opacity: 0.5;
  }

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

  /* Where it comes from (the dot), when, what, whether the day is quiet,
     then what a person may do: the same columns on every line. */
  .month li {
    display: grid;
    grid-template-columns: 10px 10.5em minmax(6em, 16em) minmax(6.5em, max-content) 1fr;
    align-items: center;
    gap: 4px 10px;
    padding: 5px 0;
    font-size: 14px;
  }

  .month li.editing {
    display: block;
  }

  .weekends {
    color: var(--ink-2);
  }

  .dot.hollow {
    border: 2px solid var(--ink-3);
    background: none;
  }

  .quiet {
    display: flex;
    gap: 6px;
  }

  .actions {
    display: flex;
    justify-self: end;
    gap: 2px;
  }

  .act {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: none;
    color: var(--ink-3);
    cursor: pointer;
  }

  .act:hover,
  .act.on {
    background: var(--cool-soft);
    color: var(--cool);
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .link:hover {
    text-decoration: underline;
  }

  .add button.plain {
    background: none;
    color: var(--ink-2);
  }

  @media (max-width: 640px) {
    .month li {
      grid-template-columns: 10px 1fr auto;
    }

    .month li .when {
      grid-column: 2 / -1;
    }

    .month li .name {
      grid-column: 2;
    }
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

  .role {
    margin: 0;
    font-size: 13px;
  }

  .add {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    font-size: 13.5px;
  }

  .add > input {
    flex: 1;
    min-width: 12em;
  }

  .add button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 7px 14px;
    border: none;
    border-radius: 999px;
    background: var(--cool-soft);
    color: var(--cool);
    font-weight: 600;
  }

  .calm {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .said {
    margin: 0;
    font-size: 13px;
  }

  .imports {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
  }

  .file {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .file input {
    display: none;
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
