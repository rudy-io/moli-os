<script>
  import AppVersion from '../ui/AppVersion.svelte';
  import { onMount } from 'svelte';
  import { home, hub, value, device, isOn, clock, num, relative, lastSeen, roomList, lampsOf, nameOf, doorOpen, leak, lowBattery, deviceKind, hidden, alarmDevices, act, pending, roomOf, protectedRoom } from '../lib/home.svelte.js';
  import { isPrinter, phase } from '../lib/printers.js';
  import { heatsOnly } from '../lib/radiator.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import Icon from '../ui/Icon.svelte';
  import LightTile from '../ui/LightTile.svelte';
  import ClimateCard from '../ui/ClimateCard.svelte';
  import ValveCard from '../ui/ValveCard.svelte';
  import VacuumCard from '../ui/VacuumCard.svelte';
  import EnergyCard from '../ui/EnergyCard.svelte';
  import EnergyFlow from '../ui/EnergyFlow.svelte';
  import HistoryChart from '../ui/HistoryChart.svelte';
  import CameraTile from '../ui/CameraTile.svelte';
  import LiveVideo from '../ui/LiveVideo.svelte';
  import AmbiancePicker from '../ui/AmbiancePicker.svelte';
  import ScenePicker from '../ui/ScenePicker.svelte';
  import Routines from '../ui/Routines.svelte';
  import SkyHero from '../ui/SkyHero.svelte';
  import { readOutside } from '../lib/outside.js';
  import { pageShown as pageOn } from '../lib/bricks.js';
  import FirstSteps from '../ui/FirstSteps.svelte';
  import AlarmCard from '../ui/AlarmCard.svelte';
  import { listedApps, appName as tvAppName, nowPlaying, remotePlace } from '../lib/tv.js';
  import { homeSlots, customCard } from '../lib/home-cards.js';
  import CustomCard from '../ui/CustomCard.svelte';
  import { calendarPresent, reminder, reminderText } from '../lib/calendars.js';

  const cfg = $derived(home.config ?? {});
  const alarms = $derived(alarmDevices());
  const out = $derived(cfg.outdoor ?? {});
  // A robot goes through every room: it belongs to none.
  const robots = $derived(Object.values(hub.devices).filter((d) => deviceKind(d) === 'vacuum' && !hidden(d.id)));

  const lights = $derived(cfg.favorites?.lights ?? []);
  // Which cards, in what order (home.json `home`; without it, all of them).
  // The house's own cards (`cards`): first in the grid, or where `home` puts them.
  const cards = $derived(Array.isArray(cfg.cards) ? cfg.cards : []);
  const slots = $derived(homeSlots(cfg.home, cards.map((c) => c.id)));
  const litCount = $derived(lights.filter((l) => [l.id, ...(l.also ?? [])].some((i) => isOn(i))).length);

  // Ambiances, room by room (the last room chosen is remembered here).
  const moodRooms = $derived(roomList().map((r) => ({ name: r.name, lamps: lampsOf(r) })).filter((r) => r.lamps.length));
  let moodPick = $state((() => {
    try {
      return localStorage.getItem('moli.mood-room');
    } catch {
      return null;
    }
  })());
  const mood = $derived(moodRooms.find((r) => r.name === moodPick) ?? moodRooms.find((r) => r.name === 'Salon') ?? moodRooms[0]);
  function pickRoom(name) {
    moodPick = name;
    try {
      localStorage.setItem('moli.mood-room', name);
    } catch {
      /* remembered for this visit only */
    }
  }

  // The house's mode (a helper, « Mode Maison »): one tap, like Home
  // Assistant's mode buttons.
  const modeDevice = $derived(Object.values(hub.devices).find((d) => d.id.endsWith(':mode_maison')));
  const modes = $derived(modeDevice?.points.find((p) => p.key === 'state')?.kind.values ?? []);
  const mode = $derived(modeDevice ? value(modeDevice.id, 'state') : null);
  const MODE_ICON = { Normal: 'home', Nuit: 'moon', Absent: 'lock', Vacances: 'palm' };
  /** A mode's name in the house's language (an unknown one shows as it is). */
  function modeName(m) {
    const key = `maison.accueil.mode.${String(m).toLowerCase()}`;
    const word = t(key);
    return word === key ? m : word;
  }
  function setMode(m) {
    if (m !== mode) act(`${modeDevice.id}/state`, m, t('maison.accueil.mode_action', { mode: modeName(m) }));
  }

  // Shortcuts: the switches the house uses most (home.json
  // `favorites.switches`), one tap away, first thing on the page.
  const shortcuts = $derived(
    (cfg.favorites?.switches ?? [])
      .map((s) => {
        const cut = String(s.point ?? '').lastIndexOf('/');
        return { ...s, id: s.point?.slice(0, cut), key: s.point?.slice(cut + 1) };
      })
      .filter((s) => s.id && s.key && device(s.id)),
  );
  // A shortcut with a `value` writes that value (a scene, a mode) and is
  // lit while the point holds it; without, it switches the point on or off.
  function shortcutOn(s) {
    return s.value === undefined ? isOn(s.id, s.key) : value(s.id, s.key) === s.value;
  }
  function toggleShortcut(s) {
    if (s.value !== undefined) {
      act(s.point, s.value, t('maison.accueil.raccourci_lancer', { name: s.name }));
      return;
    }
    const on = isOn(s.id, s.key);
    act(s.point, !on, t(on ? 'maison.accueil.raccourci_eteindre' : 'maison.accueil.raccourci_allumer', { name: s.name }));
  }

  // The speakers that talk (announcements): one tap silences them all, for
  // four hours at most (they speak again by themselves).
  const talkers = $derived(Object.values(hub.devices).filter((d) => d.points.some((p) => p.key === 'quiet' && p.access?.write)));
  const quiet = $derived(talkers.some((d) => value(d.id, 'quiet') === true));
  const quietUntil = $derived(Math.max(0, ...talkers.map((d) => Number(value(d.id, 'quiet_until') ?? 0))));
  function toggleQuiet() {
    for (const d of talkers) act(`${d.id}/quiet`, !quiet, quiet ? t('maison.accueil.annonces_retablies') : t('maison.accueil.annonces_coupees'));
  }

  // What deserves a word right now. Silence when all is well.
  const notices = $derived.by(() => {
    const list = [];
    // Smoke and water from any sensor that knows it, not only the listed ones.
    const all = Object.values(hub.devices);
    for (const d of all) {
      if (value(d.id, 'smoke') === true) list.push({ tone: 'alert', icon: 'fire', text: t('maison.accueil.fumee', { name: nameOf(d.id) }), href: '#/pieces' });
      if (leak(d.id)) list.push({ tone: 'alert', icon: 'water', text: t('maison.accueil.fuite', { name: nameOf(d.id) }), href: '#/pieces' });
    }
    if (hub.approvals?.length) list.push({ tone: 'cool', icon: 'lock', text: t('maison.accueil.demandes', { count: hub.approvals.length }), href: hub.session.atelier !== false ? '#/atelier' : undefined });
    for (const door of cfg.doors ?? []) {
      const d = device(door.id);
      if (!d) continue;
      if (doorOpen(door.id) === true) list.push({ tone: 'warm', icon: 'door-open', text: t('maison.accueil.porte_ouverte', { name: door.name }), href: '#/pieces' });
    }
    const bell = (cfg.favorites?.cameras ?? [])[0]?.id;
    if (bell && value(bell, 'doorbell') === true) list.push({ tone: 'alert', icon: 'bell', text: t('maison.accueil.sonnette'), href: '#/cameras' });
    if (bell && value(bell, 'person') === true) list.push({ tone: 'warm', icon: 'account', text: t('maison.accueil.quelquun'), href: '#/cameras' });
    for (const p of Object.values(hub.devices).filter(isPrinter)) {
      if (p.online === false) continue;
      const st = phase(value(p.id, 'state'));
      const left = value(p.id, 'remaining');
      const pct = Math.round(Number(value(p.id, 'progress') ?? 0));
      if (st === 'printing') {
        const text =
          typeof left === 'number'
            ? t('maison.accueil.impression_fin', { name: nameOf(p.id), pct, time: clock(home.now + left * 60_000) })
            : t('maison.accueil.impression', { name: nameOf(p.id), pct });
        list.push({ tone: 'cool', icon: 'printer3d', text, href: '#/impression' });
      } else if (st === 'paused') {
        list.push({ tone: 'warm', icon: 'printer3d', text: t('maison.accueil.impression_pause', { name: nameOf(p.id), pct }), href: '#/impression' });
      } else if (st === 'error') {
        list.push({ tone: 'alert', icon: 'printer3d', text: t('maison.accueil.impression_erreur', { name: nameOf(p.id) }), href: '#/impression' });
      }
    }
    if (value('energie:maison', 'over_budget') === true) {
      const bill = value('energie:maison', 'bill_projection');
      list.push({ tone: 'warm', icon: 'bolt', text: t('maison.accueil.facture', { bill: num(bill) }), href: '#/energie' });
    }
    // A dead battery takes its sensor offline: count it all the same.
    const flat = all.filter((d) => lowBattery(d.id));
    if (flat.length) {
      const text =
        flat.length <= 3
          ? t('maison.accueil.piles_liste', { count: flat.length, names: flat.map((d) => nameOf(d.id)).join(', ') })
          : t('maison.accueil.piles', { count: flat.length });
      list.push({ tone: 'cool', icon: 'alert', text, href: '#/pieces' });
    }
    if (out.pool && value(out.pool, 'action_required') === true) list.push({ tone: 'cool', icon: 'pool', text: t('maison.accueil.piscine_oeil'), href: '#/dehors' });
    return list;
  });

  const tv = $derived(cfg.salon?.tv);
  const speaker = $derived(cfg.salon?.speaker);
  const tvOn = $derived(value(tv, 'power') === true);
  const playing = $derived(value(speaker, 'playing') === true);
  // What the TV shows (Cast, or the app on screen), as on the Salon page.
  const tvShows = $derived(
    nowPlaying({
      on: tvOn,
      title: value(tv, 'media_title'),
      castApp: value(tv, 'media_app'),
      app: tvAppName(value(tv, 'app'), listedApps(value(tv, 'apps')), t),
      paused: value(tv, 'media_state') === 'paused',
    }),
  );
  // More than one TV: the card says which one it drives (the Salon page's).
  const tvs = $derived(Object.values(hub.devices).filter((d) => deviceKind(d) === 'tv' && !hidden(d.id)).map((d) => d.id));
  const tvPlace = $derived(remotePlace(tvs, tv, roomOf(device(tv)), device(tv)?.label?.name || device(tv)?.native_name));
  const tvImage = $derived(tvOn ? value(tv, 'media_image') : null);
  let tvImageFailed = $state(null);
  const aqi = $derived(value(out.air, 'aqi'));
  const aqiWord = $derived(
    aqi == null
      ? '—'
      : aqi <= 20
        ? t('maison.air.tres_bon')
        : aqi <= 40
          ? t('maison.air.bon')
          : aqi <= 60
            ? t('maison.air.moyen')
            : aqi <= 80
              ? t('maison.air.mediocre')
              : t('maison.air.mauvais'),
  );
  const bell = $derived((cfg.favorites?.cameras ?? [])[0]);
  // The door plays live (WebRTC, straight from the camera) where this
  // browser reaches it: at home, or away too where the house opened its
  // cameras' WebRTC port (home.json `live_outside`); never for a protected
  // room (its live view needs a person). Elsewhere, or when the live view
  // fails, its images every 15 s.
  const atHome = $derived(!['access', 'outside'].includes(hub.session?.via));
  const liveHere = $derived(atHome || cfg.live_outside === true);
  let noLive = $state(null);
  // Live only while someone looks: the page shown, and a touch, a click, a
  // key or a scroll in the last 2 minutes (a wall tablet left alone, a
  // forgotten tab, decode nothing). Back to images then; any gesture, or the
  // screen waking, plays it again.
  const LIVE_IDLE = 2 * 60_000;
  let pageShown = $state(typeof document === 'undefined' || document.visibilityState === 'visible');
  let idle = $state(false);
  let idleTimer;
  let lastGesture = 0;
  function gesture() {
    const now = Date.now();
    if (!idle && now - lastGesture < 2000) return; // pointer moves come by the dozen
    lastGesture = now;
    idle = false;
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => (idle = true), LIVE_IDLE);
  }
  onMount(() => {
    const events = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart', 'scroll'];
    const onVisibility = () => {
      pageShown = document.visibilityState === 'visible';
      if (pageShown) gesture();
    };
    for (const e of events) window.addEventListener(e, gesture, { passive: true, capture: true });
    document.addEventListener('visibilitychange', onVisibility);
    gesture();
    return () => {
      clearTimeout(idleTimer);
      for (const e of events) window.removeEventListener(e, gesture, { capture: true });
      document.removeEventListener('visibilitychange', onVisibility);
    };
  });
  const liveShown = $derived(
    !!bell &&
      liveHere &&
      pageShown &&
      !idle &&
      !!hub.devices[bell.id]?.live &&
      !protectedRoom(roomOf(hub.devices[bell.id]) ?? '') &&
      noLive !== bell.id,
  );

  // The next holiday or quiet day (#375), from the calendars: read on
  // arrival, then every hour (a guest does not read them: no line).
  let ahead = $state(null);
  const withCalendar = $derived(calendarPresent(hub.drivers));
  $effect(() => {
    if (!withCalendar) return;
    const load = () =>
      fetch('/api/calendars')
        .then((res) => (res.ok ? res.json() : null))
        .then((data) => (ahead = data))
        .catch(() => {});
    load();
    const timer = setInterval(load, 3_600_000);
    return () => clearInterval(timer);
  });
  const coming = $derived(withCalendar ? reminder(ahead, cfg.reminders) : null);

  // The last real passage at the door (the history knows; the live value
  // is refreshed every few seconds whatever happens).
  let passage = $state(null);
  onMount(() => {
    const refresh = () => bell && lastSeen(bell.id).then((ts) => (passage = ts));
    const t = setInterval(refresh, 120_000);
    return () => clearInterval(t);
  });
  $effect(() => {
    if (bell) lastSeen(bell.id).then((ts) => (passage = ts));
  });
</script>

<div class="accueil">
  <SkyHero />

  <FirstSteps />

  {#if shortcuts.length}
    <div class="shortcuts" role="group" aria-label={t('maison.accueil.raccourcis')}>
      {#each shortcuts as s (s.point)}
        {@const on = shortcutOn(s)}
        <button
          class:on
          aria-pressed={on}
          disabled={pending(s.id, s.key) || device(s.id)?.online === false}
          onclick={() => toggleShortcut(s)}
        >
          <span class="dot"><Icon name={s.icon ?? 'power'} size={20} /></span>{s.name}
        </button>
      {/each}
    </div>
  {/if}

  {#if modes.length}
    <div class="modes" role="radiogroup" aria-label={t('maison.accueil.mode_maison')}>
      {#each modes as m (m)}
        <button role="radio" aria-checked={m === mode} class:on={m === mode} disabled={pending(modeDevice.id, 'state')} onclick={() => setMode(m)}>
          <Icon name={MODE_ICON[m] ?? 'home'} size={16} />{modeName(m)}
        </button>
      {/each}
      {#if talkers.length}
        <span class="sep" aria-hidden="true"></span>
        <button class="hush" class:on={quiet} aria-pressed={quiet} onclick={toggleQuiet} title={quiet ? t('maison.accueil.sonos_reparle') : t('maison.accueil.sonos_coupe')}>
          <Icon name={quiet ? 'volume-off' : 'speaker'} size={16} />{quiet && quietUntil ? t('maison.accueil.sonos_muette_jusqua', { time: new Date(quietUntil).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }) }) : t('maison.accueil.sonos_muette')}
        </button>
      {/if}
    </div>
  {/if}

  <section class="notices" aria-label={t('maison.accueil.a_savoir')}>
    {#each notices as n (n.text)}
      <a class="chip {n.tone}" href={n.href}><Icon name={n.icon} size={16} />{n.text}</a>
    {:else}
      <span class="chip good"><Icon name="leaf" size={16} />{t('maison.accueil.calme')}</span>
    {/each}
    {#if coming}
      <span class="chip reminder"><Icon name="calendar" size={16} />{reminderText(coming, t, locale())}</span>
    {/if}
  </section>

  {#each alarms as a (a.id)}
    <AlarmCard id={a.id} />
  {/each}

  <!-- The cards, in home.json's `home` order when it has one (lib/home-cards.js). -->
  {#snippet card(name)}
    {#if name === 'lights'}
      <section class="card lights">
        <div class="card-head">
          <h2><Icon name="light" size={18} />{t('maison.accueil.lumieres')} <span class="count">{litCount ? t('maison.accueil.allumees', { count: litCount }) : t('maison.accueil.tout_eteint')}</span></h2>
          <a class="more" href="#/pieces" aria-label={t('maison.accueil.toutes_pieces')}><Icon name="arrow-top-right" size={18} /></a>
        </div>
        <div class="tiles">
          {#each lights as l (l.id)}
            <LightTile id={l.id} name={l.name} icon={l.icon} also={l.also ?? []} />
          {/each}
        </div>
        <ScenePicker />
        {#if mood}
          <div class="moods">
            <div class="moods-head">
              <span class="moods-title"><Icon name="palette" size={16} />{t('maison.accueil.ambiance')}</span>
              <div class="rooms" role="group" aria-label={t('maison.accueil.piece')}>
                {#each moodRooms as r (r.name)}
                  <button class:on={r.name === mood.name} onclick={() => pickRoom(r.name)} aria-pressed={r.name === mood.name}>{r.name}</button>
                {/each}
              </div>
            </div>
            <AmbiancePicker lights={mood.lamps} label={mood.name} />
          </div>
        {/if}
      </section>
    {:else if name === 'climate'}
      {#if (cfg.favorites?.climate ?? []).length}
        <section class="card climate">
          <div class="card-head"><h2><Icon name="air-conditioner" size={18} />{t('maison.accueil.clim')}</h2></div>
          <div class="clims">
            {#each cfg.favorites?.climate ?? [] as c (c.id)}
              {#if heatsOnly(device(c.id))}<ValveCard id={c.id} name={c.name} />{:else}<ClimateCard id={c.id} name={c.name} />{/if}
            {/each}
          </div>
        </section>
      {/if}
    {:else if name === 'robot'}
      {#each robots as robot (robot.id)}
        <div class="robot-slot"><VacuumCard id={robot.id} /></div>
      {/each}
    {:else if name === 'doorbell'}
      {#if bell}
        <section class="card doorbell">
          <div class="card-head">
            <h2><Icon name="bell" size={18} />{t('maison.accueil.devant_porte')}</h2>
            <a class="more" href="#/cameras" aria-label={t('maison.accueil.toutes_cameras')}><Icon name="arrow-top-right" size={18} /></a>
          </div>
          {#if liveShown}
            <div class="cam-live"><LiveVideo id={bell.id} onfail={() => (noLive = bell.id)} /></div>
          {:else}
            <CameraTile id={bell.id} name={bell.name} refresh={15} />
          {/if}
          <p class="muted small">{passage ? t('maison.accueil.dernier_passage', { when: relative(passage, home.now) }) : t('maison.accueil.personne')}</p>
        </section>
      {/if}
    {:else if name === 'remote'}
      {#if pageOn('salon', home.present, home.config)}<a class="card remote" href="#/salon">
        <span class="tv-object" aria-hidden="true">
          <span class="screen" class:lit={tvOn} class:paused={tvShows?.paused}>
            {#if typeof tvImage === 'string' && tvImage && tvImageFailed !== tvImage}
              <img src={tvImage} alt="" referrerpolicy="no-referrer" onerror={() => (tvImageFailed = tvImage)} />
            {/if}
          </span>
          <span class="stand"></span>
        </span>
        <span class="remote-text">
          <strong>{t('maison.accueil.telecommande')}{tvPlace ? ` · ${tvPlace}` : ''}</strong>
          <span class="muted">{tvShows
              ? `${tvShows.line}${tvShows.paused ? ` · ${t('maison.accueil.tele_pause')}` : ''}`
              : tvOn
                ? t('maison.accueil.tele_allumee')
                : t('maison.accueil.tele_veille')}{playing ? ` · ${t('maison.accueil.son_joue')}` : ''}</span>
        </span>
        <span class="go"><Icon name="arrow-top-right" size={20} /></span>
      </a>{/if}
    {:else if customCard(name, cards)}
      <div class="custom-slot"><CustomCard card={customCard(name, cards)} /></div>
    {:else if name === 'outdoor'}
      {#if pageOn('dehors', home.present, home.config)}<a class="card outside" href="#/dehors">
        <div class="card-head"><h2><Icon name="flower-outline" size={18} />{t('maison.accueil.dehors')}</h2><span class="more" aria-hidden="true"><Icon name="arrow-top-right" size={18} /></span></div>
        <div class="facts">
          <div><small>{t('maison.accueil.air')}</small><b>{aqiWord}</b></div>
          <div><small>UV</small><b class="num">{num(readOutside(value, 'uv_index', out.air), 0)}</b></div>
          <div><small>{t('maison.accueil.humidite')}</small><b class="num">{readOutside(value, 'humidity', out.weather) != null ? `${num(readOutside(value, 'humidity', out.weather))} %` : '—'}</b></div>
          {#if out.pool}
            <div><small>{t('maison.accueil.piscine')}</small><b class="num">{value(out.pool, 'temperature') != null ? `${num(value(out.pool, 'temperature'), 1)}°` : '—'}</b></div>
          {/if}
        </div>
      </a>{/if}
    {/if}
  {/snippet}

  {#snippet sideCard(name)}
    {#if name === 'energy'}
      {#if pageOn('energie', home.present, home.config)}
        <EnergyCard />
        <EnergyFlow home />
      {/if}
    {:else if name === 'charts'}
      {#each cfg.charts ?? [] as c, i (i)}
        <HistoryChart title={c.title} minutes={c.minutes ?? 60} points={c.points ?? []} />
      {/each}
    {:else if name === 'routines'}
      <Routines />
    {/if}
  {/snippet}

  <div class="grid">
    {#each slots as slot (typeof slot === 'string' ? slot : 'side')}
      {#if typeof slot === 'string'}
        {@render card(slot)}
      {:else}
        <div class="side">
          {#each slot.side as name (name)}
            {@render sideCard(name)}
          {/each}
        </div>
      {/if}
    {/each}
  </div>
  <!-- In the Moli app: its version, and Play's update when one waits. -->
  <AppVersion />
</div>

<style>
  .cam-live {
    border-radius: var(--r-md, 14px);
    overflow: hidden;
    aspect-ratio: 16 / 9;
    background: #000;
  }

  .accueil {
    display: grid;
    gap: 22px;
  }

  .modes {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    scrollbar-width: none;
    min-width: 0;
  }

  .modes button {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    border-radius: 999px;
    padding: 8px 14px;
    font: inherit;
    font-size: 14px;
    font-weight: 650;
    background: var(--surface-2);
    color: var(--ink-3);
    cursor: pointer;
  }

  .modes button.on {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .modes .sep {
    flex: none;
    width: 1px;
    margin: 6px 4px;
    background: var(--line, color-mix(in srgb, var(--ink) 14%, transparent));
  }

  .modes button.hush.on {
    background: color-mix(in srgb, var(--alert) 16%, var(--surface-2));
    color: var(--alert);
  }

  .shortcuts {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }

  .shortcuts button {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    border: 0;
    border-radius: 999px;
    padding: 8px 18px 8px 8px;
    font: inherit;
    font-size: 15px;
    font-weight: 650;
    background: var(--surface-2);
    color: var(--ink-2);
    cursor: pointer;
    transition: background 0.2s var(--ease), color 0.2s var(--ease);
  }

  .shortcuts .dot {
    width: 36px;
    height: 36px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--surface, #fff);
    color: var(--ink-3);
  }

  .shortcuts button.on {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .shortcuts button.on .dot {
    background: var(--warm-ink);
    color: var(--surface, #fff);
  }

  .shortcuts button:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .notices {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }

  .notices a {
    text-decoration: none;
  }

  .notices .chip {
    padding: 9px 14px;
    font-size: 14px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 20px;
    align-items: start;
  }

  .lights {
    grid-column: span 8;
  }

  .side {
    grid-column: span 4;
  }

  .robot-slot {
    grid-column: span 5;
    display: grid;
  }

  .climate {
    grid-column: span 7;
  }

  .doorbell {
    grid-column: span 5;
    grid-row: span 2;
  }

  .remote {
    grid-column: span 3;
  }

  .outside {
    grid-column: span 4;
  }

  .custom-slot {
    grid-column: span 4;
    display: grid;
  }

  .moods {
    grid-template-columns: minmax(0, 1fr);
    margin-top: 18px;
    padding-top: 16px;
    border-top: 1px solid var(--line);
    display: grid;
    gap: 12px;
  }

  .moods-head {
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px 14px;
    flex-wrap: wrap;
  }

  .moods-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 700;
    font-size: 14px;
  }

  .rooms {
    display: flex;
    gap: 6px;
    overflow-x: auto;
    scrollbar-width: none;
    min-width: 0;
    flex: 1;
  }

  .rooms button {
    flex: none;
    border: 0;
    border-radius: 999px;
    padding: 6px 12px;
    font: inherit;
    font-size: 13px;
    font-weight: 650;
    background: var(--surface-2);
    color: var(--ink-3);
    cursor: pointer;
  }

  .rooms button.on {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .count {
    font-weight: 550;
    color: var(--ink-3);
    margin-left: 4px;
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }

  .clims {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }

  .small {
    font-size: 13px;
    margin-top: 10px;
  }

  .remote {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 14px;
    color: inherit;
    text-decoration: none;
    min-height: 168px;
    align-content: space-between;
    transition: transform 0.2s var(--ease);
  }

  .remote:hover,
  .outside:hover {
    transform: translateY(-2px);
  }

  .tv-object {
    grid-column: 1 / -1;
    display: grid;
    justify-items: center;
  }

  .screen {
    display: block;
    overflow: hidden;
    width: 96px;
    height: 56px;
    border-radius: 8px;
    background: #171c28;
    box-shadow: inset 0 0 0 3px #2a3142;
    transition: background 0.4s;
  }

  /* What plays, inside the frame (the gradient shows when there is no image). */
  .screen img {
    display: block;
    width: 100%;
    height: 100%;
    border: 3px solid #2a3142;
    border-radius: 8px;
    object-fit: cover;
    transition: opacity 0.4s;
  }

  .screen.paused img {
    opacity: 0.55;
  }

  .screen.lit {
    background: linear-gradient(135deg, #5fb4f0, #8f8cf5 55%, #f0a53a);
    box-shadow: inset 0 0 0 3px #2a3142, 0 8px 26px -6px #8f8cf5aa;
  }

  .stand {
    width: 30px;
    height: 6px;
    border-radius: 0 0 6px 6px;
    background: #2a3142;
  }

  .remote-text {
    display: grid;
  }

  .remote-text strong {
    font-size: 18px;
  }

  .remote-text span {
    font-size: 13px;
  }

  .go {
    align-self: end;
    width: 36px;
    height: 36px;
    border-radius: 50%;
    background: var(--surface-2);
    display: grid;
    place-items: center;
    color: var(--ink-2);
  }

  .outside {
    color: inherit;
    text-decoration: none;
    transition: transform 0.2s var(--ease);
  }

  .facts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(0, 1fr));
    gap: 8px;
  }

  .facts small {
    display: block;
    font-size: 11px;
    color: var(--ink-3);
    font-weight: 650;
  }

  .facts b {
    font-size: 17px;
    font-weight: 650;
  }

  /* Without the air-conditioning card the twelve-column grid no longer tiles:
     a row is as tall as its tallest card (the energy side, the doorbell over
     two rows) and leaves empty space under the short ones. On a wide screen
     the cards then stack in columns, which leaves no hole whichever cards
     the house has. */
  @media (min-width: 1181px) {
    .grid:not(:has(.climate)) {
      display: block;
      columns: 420px 3;
      column-gap: 20px;
    }

    .grid:not(:has(.climate)) > * {
      width: 100%;
      margin: 0 0 20px;
      break-inside: avoid;
    }

    /* Out of a grid, a card that is a link turns inline again and loses its
       background. Block it, with no specificity, so a card that declares its
       own display (the remote) keeps it. */
    :where(.grid:not(:has(.climate))) > :where(a) {
      display: block;
    }
  }

  @media (max-width: 1180px) {
    .lights,
    .climate {
      grid-column: span 12;
    }

    .side,
    .doorbell {
      grid-column: span 6;
      grid-row: auto;
    }

    .remote,
    .outside,
    .custom-slot {
      grid-column: span 6;
    }
  }

  @media (max-width: 760px) {
    .grid > * {
      grid-column: span 12 !important;
    }

    .tiles {
      grid-template-columns: 1fr 1fr;
    }

    .clims {
      grid-template-columns: 1fr;
    }
  }
</style>
