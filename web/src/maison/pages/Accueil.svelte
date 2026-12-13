<script>
  import { onMount } from 'svelte';
  import AppVersion from '../ui/AppVersion.svelte';
  import { home, hub, value, device, hidden, isOn, clock, num, relative, lastSeen, roomList, lampsOf, nameOf, doorOpen, leak, lowBattery, deviceKind, alarmDevices, act, pending, roomOf, protectedRoom } from '../lib/home.svelte.js';
  import { isPrinter, phase } from '../lib/printers.js';
  import { heatsOnly } from '../lib/radiator.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import Icon from '../ui/Icon.svelte';
  import LightTile from '../ui/LightTile.svelte';
  import ClimateCard from '../ui/ClimateCard.svelte';
  import ValveCard from '../ui/ValveCard.svelte';
  import VacuumCard from '../ui/VacuumCard.svelte';
  import WarmthCard from '../ui/WarmthCard.svelte';
  import EnergyCard from '../ui/EnergyCard.svelte';
  import CameraTile from '../ui/CameraTile.svelte';
  import LiveVideo from '../ui/LiveVideo.svelte';
  import HistoryChart from '../ui/HistoryChart.svelte';
  import AmbiancePicker from '../ui/AmbiancePicker.svelte';
  import ScenePicker from '../ui/ScenePicker.svelte';
  import Routines from '../ui/Routines.svelte';
  import SkyHero from '../ui/SkyHero.svelte';
  import { accueil, ordered, move, setHidden, toggleLight, reset, customised, houseBlocks } from '../lib/accueil.svelte.js';
  import { readOutside } from '../lib/outside.js';
  import { pageShown as pageOn } from '../lib/bricks.js';
  import FirstSteps from '../ui/FirstSteps.svelte';
  import AlarmCard from '../ui/AlarmCard.svelte';
  import { listedApps, appName as tvAppName, nowPlaying, remotePlace } from '../lib/tv.js';
  import { customCard } from '../lib/home-cards.js';
  import CustomCard from '../ui/CustomCard.svelte';
  import { calendarPresent, reminder, reminderText } from '../lib/calendars.js';

  const cfg = $derived(home.config ?? {});
  const out = $derived(cfg.outdoor ?? {});
  const alarms = $derived(alarmDevices());
  // A robot goes through every room: it belongs to none.
  const robots = $derived(Object.values(hub.devices).filter((d) => deviceKind(d) === 'vacuum' && !hidden(d.id)));
  // The house's own cards (home.json `cards`).
  const cards = $derived(Array.isArray(cfg.cards) ? cfg.cards : []);

  // The big buttons: this screen's choice, or the house's favourites.
  const houseLights = $derived(cfg.favorites?.lights ?? []);
  const lights = $derived(
    accueil.lights ? accueil.lights.filter((id) => device(id)).map((id) => houseLights.find((l) => l.id === id) ?? { id }) : houseLights,
  );
  /** Every light and plug of the house, room by room: what can get a button. */
  const choices = $derived(
    roomList()
      .map((r) => ({ name: r.name, items: [r.group, ...r.lights, ...r.plugs].filter(Boolean) }))
      .filter((r) => r.items.length),
  );
  const chosen = $derived(lights.map((l) => l.id));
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
    // A dead battery takes its sensor offline: count it all the same. Not
    // a device the house has put away (lost, replaced): nobody will change it.
    const flat = all.filter((d) => !hidden(d.id) && lowBattery(d.id));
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

  // The blocks this house has, in this screen's order. On a wide screen the
  // large ones fill a main column and the others a side one (each packed
  // from the top); below, one flow where small blocks sit side by side.
  // The house's order: home.json `home` when it has one (lib/home-cards.js),
  // else every block.
  const available = $derived(
    houseBlocks(cfg.home, cards.map((c) => c.id)).filter((id) =>
      id === 'warmth'
        ? !!cfg.favorites?.warmth
        : id === 'weather'
          ? !!out.weather
          : id === 'mood'
            ? !!mood
            : id === 'energy'
              ? pageOn('energie', home.present, home.config)
              : id === 'charts'
                ? (cfg.charts ?? []).length > 0
                : id === 'climate'
                  ? (cfg.favorites?.climate ?? []).length > 0
                  : id === 'robot'
                    ? robots.length > 0
                    : id === 'doorbell'
                      ? !!bell
                      : id === 'remote'
                        ? pageOn('salon', home.present, home.config)
                        : id === 'outside'
                          ? pageOn('dehors', home.present, home.config)
                          : id.startsWith('custom:')
                            ? !!customCard(id, cards)
                            : true,
    ),
  );
  let editing = $state(false);
  const blocks = $derived(ordered(available));
  const away = $derived(ordered(available, { all: true }).filter((b) => accueil.hidden.includes(b.id)));
  let wide = $state(false);
  onMount(() => {
    const mq = window.matchMedia('(min-width: 1181px)');
    wide = mq.matches;
    const change = () => (wide = mq.matches);
    mq.addEventListener('change', change);
    return () => mq.removeEventListener('change', change);
  });
  // Two columns only when each has something: a house whose Accueil lists
  // no large block (no lights, no climate) would leave the main one empty.
  // It gets one flow instead, three abreast on a wide screen.
  const split = $derived(wide && blocks.some((b) => b.wide) && blocks.some((b) => !b.wide));
  const columns = $derived(split ? [blocks.filter((b) => b.wide), blocks.filter((b) => !b.wide)] : [blocks]);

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
      (hub.session?.human === true || !protectedRoom(roomOf(hub.devices[bell.id]) ?? '')) &&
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

  /** A block's name in the editor (a house's own card: its title). */
  function blockName(id) {
    const own = customCard(id, cards);
    return own ? own.title || own.id : t(`maison.accueil.bloc.${id}`);
  }
</script>

<div class="accueil">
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

  <FirstSteps />

  {#each alarms as a (a.id)}
    <AlarmCard id={a.id} />
  {/each}

  <div class="grid" class:wide={split} class:three={wide && !split} class:editing>
    {#each columns as col, c (c)}
      <div class="col" class:main={split && c === 0} class:aside={split && c === 1}>
        {#each col as b (b.id)}
          <div class="block" class:tiny={b.tiny} class:full={b.wide}>
            {#if editing}
              <div class="edit-bar">
                <span class="edit-name">{blockName(b.id)}</span>
                <button onclick={() => move(b.id, -1, available)} disabled={blocks[0]?.id === b.id} aria-label={t('maison.accueil.perso.monter')}><Icon name="chevron-up" size={18} /></button>
                <button onclick={() => move(b.id, 1, available)} disabled={blocks.at(-1)?.id === b.id} aria-label={t('maison.accueil.perso.descendre')}><Icon name="chevron-down" size={18} /></button>
                <button onclick={() => setHidden(b.id, true)} aria-label={t('maison.accueil.perso.masquer')}><Icon name="eye-off" size={18} /></button>
              </div>
            {/if}
            {@render block(b.id)}
          </div>
        {/each}
      </div>
    {/each}
  </div>

  {#if editing}
    <section class="card perso">
      {#if away.length}
        <p class="perso-title">{t('maison.accueil.perso.masques')}</p>
        <div class="away">
          {#each away as b (b.id)}
            <button onclick={() => setHidden(b.id, false)}><Icon name="plus" size={16} />{blockName(b.id)}</button>
          {/each}
        </div>
      {/if}
      <div class="perso-end">
        {#if customised()}<button class="ghost" onclick={reset}>{t('maison.accueil.perso.defaut')}</button>{/if}
        <button class="done" onclick={() => (editing = false)}>{t('maison.accueil.perso.termine')}</button>
      </div>
    </section>
  {:else}
    <button class="customise" onclick={() => (editing = true)}><Icon name="tune" size={16} />{t('maison.accueil.perso.ouvrir')}</button>
  {/if}
  <!-- In the Moli app: its version, and Play's update when one waits. -->
  <AppVersion />
</div>

{#snippet block(id)}
  {#if id === 'weather'}
    <SkyHero />
  {:else if id === 'lights'}
    <section class="card lights">
      <div class="card-head">
        <h2><Icon name="light" size={18} />{t('maison.accueil.lumieres')} <span class="count">{litCount ? t('maison.accueil.allumees', { count: litCount }) : t('maison.accueil.tout_eteint')}</span></h2>
        <a class="more" href="#/pieces" aria-label={t('maison.accueil.toutes_pieces')}><Icon name="arrow-top-right" size={18} /></a>
      </div>
      {#if editing}
        <p class="pick-hint">{t('maison.accueil.perso.boutons')}</p>
        <div class="pick">
          {#each choices as r (r.name)}
            <div class="pick-room">
              <small>{r.name}</small>
              <div class="pick-items">
                {#each r.items as d (d.id)}
                  <button class:on={chosen.includes(d.id)} aria-pressed={chosen.includes(d.id)} onclick={() => toggleLight(d.id, chosen)}>{nameOf(d.id)}</button>
                {/each}
              </div>
            </div>
          {/each}
        </div>
      {:else}
        <div class="tiles">
          {#each lights as l (l.id)}
            <LightTile id={l.id} name={l.name} icon={l.icon} also={l.also ?? []} dimmer />
          {/each}
        </div>
      {/if}
    </section>
  {:else if id === 'scenes'}
    <section class="card"><ScenePicker plain /></section>
  {:else if id === 'mood'}
    <section class="card">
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
    </section>
  {:else if id === 'energy'}
    <EnergyCard />
  {:else if id === 'routines'}
    <Routines />
  {:else if id === 'charts'}
    {#each cfg.charts ?? [] as c, i (i)}
      <HistoryChart title={c.title} minutes={c.minutes ?? 60} points={c.points ?? []} />
    {/each}
  {:else if id === 'robot'}
    {#each robots as robot (robot.id)}
      <VacuumCard id={robot.id} />
    {/each}
  {:else if customCard(id, cards)}
    <CustomCard card={customCard(id, cards)} />
  {:else if id === 'warmth'}
    <section class="card warmth">
      <div class="card-head"><h2><Icon name="thermometer" size={18} />{t('maison.chaleur.titre')}</h2></div>
      <WarmthCard point={cfg.favorites.warmth} />
    </section>
  {:else if id === 'climate'}
    <section class="card climate">
      <div class="card-head"><h2><Icon name="air-conditioner" size={18} />{t('maison.accueil.clim')}</h2></div>
      <div class="clims">
        {#each cfg.favorites?.climate ?? [] as c (c.id)}
          {#if heatsOnly(device(c.id))}<ValveCard id={c.id} name={c.name} />{:else}<ClimateCard id={c.id} name={c.name} />{/if}
        {/each}
      </div>
    </section>
  {:else if id === 'doorbell'}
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
  {:else if id === 'remote'}
    <a class="card remote" href="#/salon">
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
    </a>
  {:else if id === 'outside'}
    <a class="card outside" href="#/dehors">
      <div class="card-head"><h2><Icon name="flower-outline" size={18} />{t('maison.accueil.dehors')}</h2></div>
      <div class="facts">
        <div><small>{t('maison.accueil.air')}</small><b>{aqiWord}</b></div>
        <div><small>UV</small><b class="num">{num(readOutside(value, 'uv_index', out.air), 0)}</b></div>
        <div><small>{t('maison.accueil.humidite')}</small><b class="num">{readOutside(value, 'humidity', out.weather) != null ? `${num(readOutside(value, 'humidity', out.weather))} %` : '—'}</b></div>
        {#if out.pool}
          <div><small>{t('maison.accueil.piscine')}</small><b class="num">{value(out.pool, 'temperature') != null ? `${num(value(out.pool, 'temperature'), 1)}°` : '—'}</b></div>
        {/if}
      </div>
    </a>
  {/if}
{/snippet}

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

  /* One flow: large blocks take the row, the others sit side by side when
     there is room (two small ones abreast even on a phone). */
  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 20px;
    align-items: start;
    /* A half-width block alone on its row lets the next one come beside it. */
    grid-auto-flow: dense;
  }

  .col {
    display: contents;
  }

  .block {
    min-width: 0;
    display: grid;
    gap: 8px;
  }

  .block.full {
    grid-column: 1 / -1;
  }

  /* A block with nothing to show (no routine yet) takes no place. */
  .block:not(:has(*)) {
    display: none;
  }

  /* A wide screen without a large block: one flow, three abreast. */
  .grid.three {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }

  /* A wide screen: a main column and a side one, each packed from the top. */
  .grid.wide {
    grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
  }

  .grid.wide .col {
    display: grid;
    gap: 20px;
    align-content: start;
    min-width: 0;
  }

  .edit-bar {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 4px 4px 12px;
    border-radius: 999px;
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .edit-name {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    font-weight: 700;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .edit-bar button {
    flex: none;
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border: 0;
    border-radius: 50%;
    background: color-mix(in srgb, var(--warm-ink) 12%, transparent);
    color: inherit;
    cursor: pointer;
  }

  .edit-bar button:disabled {
    opacity: 0.3;
    cursor: default;
  }

  .customise {
    justify-self: center;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    border-radius: 999px;
    padding: 8px 14px;
    font: inherit;
    font-size: 13px;
    font-weight: 650;
    background: none;
    color: var(--ink-3);
    cursor: pointer;
  }

  .perso {
    display: grid;
    gap: 12px;
  }

  .perso-title,
  .pick-hint {
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-3);
  }

  .away,
  .pick-items {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .away button,
  .pick-items button,
  .perso-end button {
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
    color: var(--ink-2);
    cursor: pointer;
  }

  .pick-items button.on,
  .perso-end .done {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .perso-end {
    display: flex;
    justify-content: end;
    gap: 8px;
  }

  .pick {
    display: grid;
    gap: 12px;
  }

  .pick-room {
    display: grid;
    gap: 6px;
  }

  .pick-room small {
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-3);
  }
  .moods {
    grid-template-columns: minmax(0, 1fr);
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
    grid-template-columns: repeat(auto-fill, minmax(148px, 1fr));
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

  .outside {
    color: inherit;
    text-decoration: none;
    transition: transform 0.2s var(--ease);
  }

  .facts {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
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

  @media (max-width: 760px) {
    .grid {
      gap: 14px;
    }

    /* On a phone only the small blocks share a row. */
    .block:not(.tiny) {
      grid-column: 1 / -1;
    }

    .clims {
      grid-template-columns: 1fr;
    }

    .facts {
      grid-template-columns: 1fr 1fr;
    }
  }
</style>