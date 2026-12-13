<script>
  import { untrack } from 'svelte';
  import { t } from '../../lib/i18n.svelte.js';
  import { dateOf } from '../lib/agenda.js';
  import { addEvent, saveEvent, dropEvent, readDocument } from '../lib/famille.svelte.js';
  import { home } from '../lib/home.svelte.js';
  import { isHumanOnly } from '../lib/cellier/errors.js';
  import Icon from './Icon.svelte';

  /** The family's own event, made or changed where it shows: the card of
   *  the event itself, its words written in it, its people touched. Or the
   *  events a photographed document announces, ticked before they are
   *  added. `event`: the family's event to change (none: a new one on
   *  `day`); `persons`: the calendar's people (`{name, color, photo}`);
   *  `photo`: start by choosing a photo. */
  let { event = null, day, persons = [], photo = false, onclose } = $props();

  const blank = (d) => ({ name: '', day: d, last: '', start: '18:00', end: '19:00', location: '', note: '', people: [], quiet: false });
  // The editor opens for one event: its first values only.
  let draft = $state(untrack(() => (event ? { ...event, people: [...(event.people ?? [])], start: event.start ?? null, end: event.end ?? null, last: event.last ?? '', quiet: !!event.quiet } : blank(day))));
  // Several days are all day long.
  let allDay = $state(untrack(() => !!event && (!event.start || !!event.last)));
  let busy = $state(false);
  let message = $state('');
  // Reading a photo: null, 'reading', or the events found.
  let found = $state(null);
  let picker;
  // The Moli Maison app shows the dashboard in a WebView: iOS closes an app
  // that opens the camera without declaring it, so the photo is taken
  // straight away only in a plain browser, or once the app says it can
  // (`MoliNative.camera`); before, the phone's own choice (library, files).
  const native = typeof window !== 'undefined' ? window.MoliNative : undefined;
  const camera = !native || native.camera === true;

  const colorOf = (name) => persons.find((p) => p.name === name)?.color ?? 'var(--ink-3)';
  const tint = $derived(draft.people.length === 1 ? colorOf(draft.people[0]) : 'var(--ink-3)');
  const togglePerson = (list, name) => (list.includes(name) ? list.filter((p) => p !== name) : [...list, name]);
  const initial = (name) => (name ?? '?').trim().charAt(0).toUpperCase();
  const longDay = (d) => dateOf(d).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' });

  function shape(e, whole) {
    return {
      name: e.name,
      day: e.day,
      // Its last day, when it lasts several days (all day long).
      last: whole && e.last && e.last > e.day ? e.last : null,
      start: whole ? null : e.start || null,
      end: whole ? null : e.end || null,
      location: e.location || null,
      note: e.note || null,
      people: e.people ?? [],
      quiet: !!e.quiet,
    };
  }

  async function save() {
    if (!draft.name.trim()) {
      message = t('famille.evenement.nom');
      return;
    }
    busy = true;
    message = '';
    try {
      if (event?.id) await saveEvent(event.id, shape(draft, allDay));
      else await addEvent(shape(draft, allDay));
      onclose();
    } catch (e) {
      message = e.message;
    } finally {
      busy = false;
    }
  }

  async function remove() {
    if (!confirm(t('famille.evenement.supprimer_confirmer', { name: event.name }))) return;
    try {
      await dropEvent(event.id);
      onclose();
    } catch (e) {
      message = e.message;
    }
  }

  async function read() {
    const files = picker.files;
    if (!files?.length) {
      if (photo && !found) onclose();
      return;
    }
    found = 'reading';
    message = '';
    try {
      const events = await readDocument(files, persons.map((p) => p.name));
      found = events.map((e) => ({ ...e, keep: true }));
    } catch (e) {
      found = null;
      // The house wants its code first (a person, not a script): asked,
      // then the reading goes on.
      if (isHumanOnly(e.message)) home.held = { label: t('famille.evenement.photo'), reason: e.message, custom: read };
      else message = e.message;
    }
  }

  async function addFound() {
    busy = true;
    message = '';
    try {
      for (const e of found.filter((x) => x.keep)) await addEvent(shape(e, !e.start));
      onclose();
    } catch (e) {
      message = e.message;
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    if (photo && picker && found === null) picker.click();
  });
</script>

{#if !home.held}
<button class="scrim" aria-label={t('calendrier.fermer')} onclick={onclose}></button>
{/if}
<div class:hidden={!!home.held} class="sheet" role="dialog" aria-modal="true" aria-label={t('famille.evenement.nouveau')} style:--c={tint}>
  <input bind:this={picker} type="file" accept="image/*" capture={camera ? 'environment' : undefined} multiple hidden onchange={read} />

  {#if found === 'reading'}
    <div class="reading"><span class="spin" aria-hidden="true"></span>{t('famille.evenement.lecture')}</div>
  {:else if Array.isArray(found)}
    <h2>{found.length ? t('famille.evenement.lus', { count: found.length }) : t('famille.evenement.aucun')}</h2>
    <ul class="found">
      {#each found as e, i (i)}
        <li>
          <label class:off={!e.keep} style:--c={e.people.length === 1 ? colorOf(e.people[0]) : 'var(--ink-3)'}>
            <input type="checkbox" bind:checked={e.keep} />
            <span class="fbody">
              <input class="inline fname" bind:value={e.name} aria-label={t('famille.evenement.nom')} />
              <span class="fwhen">{longDay(e.day)}{e.start ? ` · ${e.start}${e.end ? `–${e.end}` : ''}` : ` · ${t('famille.evenement.journee')}`}{e.location ? ` · ${e.location}` : ''}</span>
              {#if e.note}<span class="fnote">{e.note}</span>{/if}
              <span class="faces">
                {#each persons as p (p.name)}
                  <button type="button" class="face small" class:on={e.people.includes(p.name)} style:--c={p.color} onclick={() => (e.people = togglePerson(e.people, p.name))} aria-pressed={e.people.includes(p.name)} aria-label={p.name}>
                    {#if p.photo}<img src={p.photo} alt="" />{:else}{initial(p.name)}{/if}
                  </button>
                {/each}
              </span>
            </span>
          </label>
        </li>
      {/each}
    </ul>
    <div class="actions">
      <button class="ghost" onclick={onclose}>{t('famille.evenement.annuler')}</button>
      {#if found.some((e) => e.keep)}
        <button class="primary" disabled={busy} onclick={addFound}><Icon name="plus" size={18} />{t('famille.evenement.ajouter_n', { count: found.filter((e) => e.keep).length })}</button>
      {/if}
    </div>
  {:else if !photo}
    <input class="inline title" bind:value={draft.name} placeholder={t('famille.evenement.nom')} aria-label={t('famille.evenement.nom')} />
    <div class="row">
      <Icon name="calendar" size={20} />
      <input class="inline" type="date" bind:value={draft.day} aria-label={t('famille.jour_attendu')} />
    </div>
    <div class="row">
      <Icon name="clock" size={20} />
      <button class="pill" class:on={allDay} aria-pressed={allDay} onclick={() => (allDay = !allDay)}>{t('famille.evenement.journee')}</button>
      {#if !allDay}
        <input class="inline time" type="time" value={draft.start ?? '18:00'} onchange={(e) => (draft.start = e.currentTarget.value)} aria-label={t('famille.evenement.debut')} />
        <span>–</span>
        <input class="inline time" type="time" value={draft.end ?? ''} onchange={(e) => (draft.end = e.currentTarget.value)} aria-label={t('famille.evenement.fin')} />
      {:else}
        <span>{t('famille.evenement.jusquau')}</span>
        <input class="inline until" type="date" min={draft.day} bind:value={draft.last} aria-label={t('famille.evenement.dernier_jour')} />
      {/if}
    </div>
    <div class="row">
      <Icon name="moon" size={20} />
      <button class="pill" class:on={draft.quiet} aria-pressed={draft.quiet} onclick={() => (draft.quiet = !draft.quiet)}>{t('famille.evenement.calme')}</button>
      <span class="aside">{t('famille.evenement.calme_aide')}</span>
    </div>
    <div class="row">
      <Icon name="map" size={20} />
      <input class="inline" bind:value={draft.location} placeholder={t('famille.evenement.lieu')} aria-label={t('famille.evenement.lieu')} />
    </div>
    <div class="row">
      <Icon name="info" size={20} />
      <input class="inline" bind:value={draft.note} placeholder={t('famille.evenement.note')} aria-label={t('famille.evenement.note')} />
    </div>
    <div class="faces" role="group" aria-label={t('famille.evenement.pour')}>
      {#each persons as p (p.name)}
        <button class="face" class:on={draft.people.includes(p.name)} style:--c={p.color} onclick={() => (draft.people = togglePerson(draft.people, p.name))} aria-pressed={draft.people.includes(p.name)}>
          <span class="disc">{#if p.photo}<img src={p.photo} alt="" />{:else}{initial(p.name)}{/if}</span>{p.name}
        </button>
      {/each}
    </div>
    {#if !draft.people.length}<p class="hint">{t('famille.evenement.tout_le_monde')}</p>{/if}
    <div class="actions">
      {#if event?.id}<button class="ghost danger" onclick={remove}><Icon name="trash" size={18} />{t('famille.evenement.supprimer')}</button>{/if}
      <button class="ghost" onclick={onclose}>{t('famille.evenement.annuler')}</button>
      <button class="primary" disabled={busy} onclick={save}>{event?.id ? t('famille.evenement.enregistrer') : t('famille.evenement.ajouter')}</button>
    </div>
  {/if}
  {#if message}<p class="error" role="alert">{message}</p>{/if}
</div>

<style>
  .hidden {
    display: none !important;
  }

  .scrim {
    position: fixed;
    inset: 0;
    z-index: 50;
    border: 0;
    background: rgb(0 0 0 / 35%);
  }

  .sheet {
    position: fixed;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    z-index: 51;
    width: min(620px, calc(100vw - 32px));
    max-height: calc(100dvh - 40px);
    overflow-y: auto;
    display: grid;
    gap: 14px;
    padding: 26px 28px 22px;
    border-radius: var(--r-xl, 24px);
    background: color-mix(in srgb, var(--c) 12%, var(--surface));
    box-shadow: var(--shadow-lift);
  }

  h2 {
    margin: 0;
    font-size: 22px;
  }

  .inline {
    min-width: 0;
    padding: 6px 8px;
    border: 0;
    border-bottom: 2px solid var(--line);
    border-radius: 6px 6px 0 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-size: 18px;
  }

  .inline:focus {
    outline: none;
    border-bottom-color: var(--ink);
    background: color-mix(in srgb, var(--surface) 70%, transparent);
  }

  .inline.title {
    font-size: 28px;
    font-weight: 780;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--ink-2);
  }

  .row .inline {
    flex: 1;
  }

  .row .inline.time,
  .row .inline.until {
    flex: 0 0 auto;
  }

  .aside {
    color: var(--ink-3);
    font-size: 15px;
  }

  .pill,
  .ghost,
  .primary {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 46px;
    padding: 0 18px;
    border: 0;
    border-radius: 999px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-weight: 650;
    cursor: pointer;
  }

  /* A switch: an outline when off, filled when on. */
  .pill {
    background: transparent;
    box-shadow: inset 0 0 0 2px var(--line);
  }

  .pill.on,
  .primary {
    background: var(--ink);
    color: var(--surface);
  }

  .primary:disabled {
    opacity: 0.5;
  }

  .danger {
    color: var(--alert);
    margin-right: auto;
  }

  .faces {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .face {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 48px;
    padding: 3px 14px 3px 3px;
    border: 0;
    border-radius: 999px;
    background: var(--surface);
    color: var(--ink-2);
    font: inherit;
    font-weight: 650;
    cursor: pointer;
    opacity: 0.55;
  }

  .face.on {
    opacity: 1;
    color: var(--ink);
    box-shadow: 0 0 0 3px var(--c);
  }

  .disc,
  .face.small {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: var(--c);
    color: #fff;
    font-weight: 780;
    overflow: hidden;
  }

  .face.small {
    padding: 0;
    width: 34px;
    height: 34px;
    min-height: 0;
  }

  .disc img,
  .face.small img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .hint {
    margin: -6px 0 0;
    color: var(--ink-3);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    flex-wrap: wrap;
  }

  .error {
    margin: 0;
    color: var(--alert);
  }

  .reading {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 20px 0;
    font-size: 20px;
    font-weight: 650;
  }

  .spin {
    width: 28px;
    height: 28px;
    border: 3px solid var(--line);
    border-top-color: var(--ink);
    border-radius: 50%;
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .spin {
      animation-duration: 3s;
    }
  }

  .found {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .found label {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    padding: 12px;
    border-radius: 16px;
    background: color-mix(in srgb, var(--c) 14%, var(--surface));
    cursor: pointer;
  }

  .found label.off {
    opacity: 0.45;
  }

  .found input[type='checkbox'] {
    width: 24px;
    height: 24px;
    margin-top: 6px;
    accent-color: var(--ink);
  }

  .fbody {
    display: grid;
    gap: 4px;
    flex: 1;
    min-width: 0;
  }

  .fname {
    font-weight: 750;
  }

  .fwhen,
  .fnote {
    color: var(--ink-2);
  }

  .fwhen::first-letter {
    text-transform: uppercase;
  }
</style>
