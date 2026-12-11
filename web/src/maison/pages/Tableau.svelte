<script>
  import { onMount } from 'svelte';
  import { home, hub, value, isOn, readPref } from '../lib/home.svelte.js';
  import { energy, useEnergy, euros, kwh, power, watts, liveLook } from '../lib/energy-live.svelte.js';
  import { todayByHour } from '../lib/energy-advice.js';
  import { weatherOf } from '../lib/icons.js';
  import { choosePhotoLayout } from '../lib/photo-layout.js';
  import { SKINS } from '../plan/skins.js';
  import House3D from '../plan/House3D.svelte';
  import Icon from '../ui/Icon.svelte';
  import { t, locale } from '../../lib/i18n.svelte.js';

  // The TV's dashboard, for a screen nobody touches much (the wall): the
  // family's photos on the left (60 %), the house on the right (40 %): the
  // time and the weather, both floors in 3D with their lights, the
  // temperatures, the electricity now and today, Moli's last word, the scene,
  // the circuits that draw. A 1920 × 1080 stage, scaled to the screen.
  // The photos come from the screen's own copy (`?photos=<address>`, the
  // wall's Raspberry keeps them: moli-mur-photos).

  let plan = $state(null);
  let series = $state(null);
  let clock = $state(new Date());
  let scale = $state(1);
  const photoBase = readPref('maison-photos', '');

  onMount(() => {
    const stop = useEnergy();
    fetch('/api/plan')
      .then((r) => (r.ok ? r.json() : null))
      .then((p) => (plan = p ?? { floors: [] }))
      .catch(() => (plan = { floors: [] }));
    const hours = () =>
      fetch('/api/energy/series?step=hour&count=24')
        .then((r) => (r.ok ? r.json() : null))
        .then((s) => (series = s))
        .catch(() => {});
    hours();
    const slow = setInterval(hours, 5 * 60_000);
    const tick = setInterval(() => (clock = new Date()), 1000);
    const fit = () => (scale = Math.min(innerWidth / 1920, innerHeight / 1080));
    fit();
    addEventListener('resize', fit);
    const stopPhotos = photoBase ? startPhotos() : () => {};
    return () => {
      stop();
      stopPhotos();
      clearInterval(slow);
      clearInterval(tick);
      removeEventListener('resize', fit);
    };
  });

  // ---- photos: compositions of one to three, every 45 s, cross-faded -------------

  let stages = $state([{ frames: [], shown: false }, { frames: [], shown: false }]);
  let photoCount = $state(null);
  function startPhotos() {
    let closed = false;
    let timer;
    let front = 0;
    let at = 0;
    let round = 0;
    let urls = [];
    const load = (src) =>
      new Promise((resolve, reject) => {
        const img = new Image();
        const deadline = setTimeout(() => reject(new Error('timeout')), 8000);
        img.onload = () => (clearTimeout(deadline), resolve({ src, width: img.naturalWidth, height: img.naturalHeight }));
        img.onerror = () => (clearTimeout(deadline), reject(new Error('photo')));
        img.src = src;
      });
    async function show() {
      if (closed) return;
      try {
        const feed = await fetch(`${photoBase}/photos.json`, { cache: 'no-store' }).then((r) => r.json());
        const next = [...new Set(feed.photos ?? [])].map((p) => photoBase + p);
        if (next.join('\n') !== urls.join('\n')) at = 0;
        urls = next;
        photoCount = urls.length;
        if (!urls.length) {
          timer = setTimeout(show, 60_000);
          return;
        }
        const wanted = Math.min([2, 1, 3, 2, 3, 1][round % 6], urls.length);
        const picked = Array.from({ length: wanted }, (_, i) => urls[(at + i) % urls.length]);
        const images = (await Promise.allSettled(picked.map(load))).filter((r) => r.status === 'fulfilled').map((r) => r.value);
        if (closed) return;
        if (!images.length) throw new Error('no photo');
        const layout = choosePhotoLayout(images);
        // Keep the shown composition until the next one is loaded.
        stages[front] = { frames: layout.frames.map((f) => ({ src: f.photo.src, x: f.x, y: f.y, w: f.w, h: f.h })), shown: true };
        stages[1 - front].shown = false;
        front = 1 - front;
        at = (at + wanted) % urls.length;
        round++;
        timer = setTimeout(show, 45_000);
      } catch {
        if (!closed) {
          at = urls.length ? (at + 1) % urls.length : 0;
          timer = setTimeout(show, 10_000);
        }
      }
    }
    show();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }

  // ---- the house -------------------------------------------------------------------

  // Each lived-in floor on its own (no roof, no trees), at most two.
  const floors = $derived(
    (plan?.floors ?? [])
      .filter((f) => f.size && !f.roof)
      .sort((a, b) => (a.elevation ?? 0) - (b.elevation ?? 0))
      .slice(0, 2)
      .map((f) => ({
        id: f.id,
        name: f.name,
        plan: { ...plan, floors: [{ ...f, elevation: 0, offset: [0, 0], items: (f.items ?? []).filter((i) => i.kind !== 'tree') }] },
      })),
  );
  // The TV's night: the house in muted tones on the dark page.
  const skin = {
    ...SKINS.nuit,
    bg: '#161a22',
    wall3d: '#727787',
    wall: '#424b5d',
    glowStrength: 0.88,
    palette: { ...SKINS.nuit.palette, wood: '#78634d', fabric: '#5b6475', soft: '#8d94a2', metal: '#8f98a8' },
    rooms: { ...SKINS.nuit.rooms, living: '#353b49', kitchen: '#3d4149', office: '#343d49', bedroom: '#373c4a', bath: '#32434c', hall: '#303745', veranda: '#303f38' },
  };

  const cfg = $derived(home.config ?? {});
  const point = (p) => {
    const i = String(p ?? '').indexOf('/');
    return i > 0 ? value(p.slice(0, i), p.slice(i + 1)) : null;
  };
  const num = (v, digits = 1) =>
    typeof v === 'number' && Number.isFinite(v) ? v.toLocaleString(locale(), { minimumFractionDigits: digits, maximumFractionDigits: digits }) : '—';

  const w = $derived(cfg.outdoor?.weather);
  const sky = $derived(weatherOf(value(w, 'weather_code'), value(w, 'daylight') !== false));
  const outside = $derived(value(w, 'temperature'));
  const room = $derived((cfg.favorites?.climate ?? []).find((c) => c.sensor));
  const inside = $derived(point(room?.sensor));
  const target = $derived(point(room?.setpoint));
  const lights = $derived(cfg.favorites?.lights ?? []);
  const lit = $derived(lights.filter((l) => [l.id, ...(l.also ?? [])].some((i) => isOn(i))).length);

  // ---- electricity -----------------------------------------------------------------

  const s = $derived(energy.summary);
  const cur = $derived(s?.currency ?? '€');
  const live = $derived(s?.live ? (point(s.live.point) ?? s.live.value) : null);
  const look = $derived(liveLook(live, s?.live?.warn));
  // The dial: full at twice the « watch out » level.
  const ratio = $derived(s?.live?.warn && typeof live === 'number' ? Math.min(1, Math.max(0, live / (2 * s.live.warn))) : 0);
  const hourCost = $derived(typeof live === 'number' && typeof s?.price_now === 'number' ? (live / 1000) * s.price_now : null);
  const byHour = $derived(todayByHour(series, clock.getTime()) ?? []);
  const top = $derived(Math.max(0.1, ...byHour.filter((v) => v != null)));
  const draws = $derived(
    (s?.meters ?? [])
      .filter((m) => (m.role === 'circuit' || m.role === 'appliance') && !m.estimated && m.power)
      .map((m) => {
        const v = point(m.power);
        return { id: m.id, name: m.name, w: typeof v === 'number' ? v : (m.power_w ?? 0) };
      })
      .filter((m) => m.w > 1)
      .sort((a, b) => b.w - a.w)
      .slice(0, 4),
  );

  // ---- Moli's word, the scene --------------------------------------------------------

  let said = $state(null);
  $effect(() => {
    const n = hub.notices.find((x) => x.to == null && typeof x.message === 'string');
    if (n && n.ts !== said?.ts) said = n;
  });
  const fresh = $derived(said && clock.getTime() - said.ts < 10 * 60_000 ? said : null);
  const scene = $derived.by(() => {
    const id = value('scenes:maison', 'scene');
    const rhythm = value('scenes:maison', 'rhythm') === true;
    if (typeof id === 'string' && id !== 'none') {
      const found = (cfg.scenes ?? []).find((x) => x.id === id);
      return { name: found?.name || id.replaceAll('-', ' '), colors: (found?.colors ?? []).slice(0, 4) };
    }
    return { name: rhythm ? t('maison.tableau.rythme') : t('maison.tableau.aucune_scene'), colors: [] };
  });

  const time = $derived(clock.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }));
  const date = $derived(clock.toLocaleDateString(locale(), { weekday: 'long', day: 'numeric', month: 'long' }));
  const hm = (ts) => new Date(ts).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
</script>

<div class="tv">
  <div class="screen" style:transform="scale({scale})">
    <section class="photos" aria-label={t('maison.tableau.photos')}>
      {#each stages as stage, i (i)}
        <div class="composition" class:visible={stage.shown}>
          {#each stage.frames as f (f.src)}
            <figure style:left="{f.x}px" style:top="{f.y}px" style:width="{f.w}px" style:height="{f.h}px"><img src={f.src} alt="" /></figure>
          {/each}
        </div>
      {/each}
      {#if !photoBase || photoCount === 0}
        <div class="empty">
          <svg viewBox="0 0 100 100" aria-hidden="true"><path d="M18 46 50 20 82 46V83H18Z" /><path d="M40 83V59H61V83" /></svg>
          <h2>{t('maison.tableau.souvenirs')}</h2>
          <p>{photoBase ? t('maison.tableau.photos_attente') : t('maison.tableau.photos_ailleurs')}</p>
        </div>
      {/if}
      <div class="caption"><span>Moli</span><span>{t('maison.tableau.photos')}</span></div>
      <a class="menu" href="#/" aria-label={t('maison.tableau.menu')}><Icon name="home" size={26} /></a>
    </section>

    <section class="dashboard">
      <header class="sky">
        <div class="brand">
          <svg viewBox="0 0 40 40" aria-hidden="true"><path d="M6 18 20 6 34 18V35H6Z" /><path d="M16 35V24H24V35" /></svg>
          <div>
            <h1>{t('maison.tableau.la_maison')}</h1>
            <p>{t('maison.tableau.en_direct')}</p>
          </div>
        </div>
        <div class="clock"><strong class="num">{time}</strong><span>{date}</span></div>
        {#if w}
          <div class="weather"><Icon path={sky.icon} size={30} /><strong class="num">{num(outside, 0)}°</strong><span>{sky.label}</span></div>
        {/if}
      </header>

      <div class="house">
        <div class="levels">
          {#each floors as f (f.id)}
            <div class="level">
              <span>{f.name}</span>
              <House3D plan={f.plan} floorId={f.id} {skin} />
            </div>
          {/each}
        </div>
        <div class="house-bottom">
          <span class="lit">{lights.length ? (lit ? t('maison.accueil.allumees', { count: lit }) : t('maison.accueil.tout_eteint')) : ''}</span>
          <div class="temps">
            {#if room}
              <span>{room.name}</span><strong class="num">{num(inside)}°</strong>
              {#if typeof target === 'number'}<small>{t('maison.tableau.consigne', { value: num(target) })}</small>{/if}
            {/if}
            {#if w}<span>{t('maison.tableau.dehors')}</span><strong class="num">{num(outside)}°</strong>{/if}
          </div>
        </div>
      </div>

      <div class="energy">
        <section class="power">
          <h2>{t('maison.tableau.electricite')}</h2>
          <div class="dial">
            <svg viewBox="0 0 260 160" aria-hidden="true">
              <path class="track" d="M30 130 A100 100 0 0 1 230 130" />
              <path class="fill" pathLength="100" d="M30 130 A100 100 0 0 1 230 130" style:stroke-dasharray="{ratio * 100} 100" style:stroke={look.hue != null ? `hsl(${look.hue} 75% 60%)` : null} />
            </svg>
            <strong class="num">{s?.live ? power(live, s.live.unit) : '—'}</strong>
            <span>{look.word}</span>
          </div>
          <div class="tariff">{hourCost != null ? t('maison.tableau.sur_une_heure', { cost: euros(hourCost, cur) }) : ''}</div>
        </section>
        <section class="daily">
          <div class="daily-head">
            <div>
              <h2>{t('maison.tableau.aujourdhui')}</h2>
              <strong class="num">{euros(s?.today?.total?.cost, cur)}</strong>
              <span class="kwh num">{kwh(s?.today?.total?.kwh)} kWh</span>
            </div>
            <div class="previous"><span>{t('maison.tableau.hier_journee')}</span><b class="num">{euros(s?.yesterday?.total?.cost, cur)}</b></div>
          </div>
          <div class="chart" aria-label={t('maison.tableau.par_heure')}>
            {#each Array.from({ length: 24 }, (_, h) => h) as h (h)}
              <i class:now={h === clock.getHours()} style:height="{byHour[h] != null ? Math.max(4, (byHour[h] / top) * 100) : 0}%"></i>
            {/each}
          </div>
          <div class="ticks"><span>0 h</span><span>6 h</span><span>12 h</span><span>18 h</span><span>24 h</span></div>
        </section>
      </div>

      <div class="notice-row">
        <section class="announce" aria-live="polite">
          <div class="label"><i></i><strong>{t('maison.tableau.moli_dit')}</strong><span>{fresh ? hm(fresh.ts) : t('maison.tableau.en_direct_court')}</span></div>
          <h2>{fresh ? fresh.title || t('maison.tableau.message') : t('maison.tableau.calme')}</h2>
          <p>{fresh ? fresh.message : t('maison.tableau.calme_detail')}</p>
        </section>
        <aside class="scene">
          <span>{t('maison.tableau.scene')}</span>
          <svg viewBox="0 0 32 32" aria-hidden="true"><circle cx="16" cy="16" r="7" /><path d="M16 1v5m0 20v5M1 16h5m20 0h5M5 5l4 4m14 14 4 4M5 27l4-4M23 9l4-4" /></svg>
          <strong>{scene.name}</strong>
          <div class="dots">{#each scene.colors as c (c)}<i style:background={c}></i>{/each}</div>
        </aside>
      </div>

      <footer>
        <div class="circuits">
          {#each draws as d (d.id)}
            <div><span>{d.name}</span><strong class="num">{watts(d.w)}</strong><b><i style:width="{Math.min(100, (d.w / Math.max(live ?? d.w, 1)) * 100)}%"></i></b></div>
          {/each}
        </div>
      </footer>
    </section>
  </div>
</div>

<style>
  /* The whole screen, over the menu: the TV's look whatever the theme. */
  .tv {
    position: fixed;
    inset: 0;
    z-index: 200;
    overflow: hidden;
    background: #0d1016;
    color: #eceff5;
    --muted: #b3bac8;
    --warm: #f5ae4c;
    --cool: #7e9dff;
    --surface: #161a22;
  }
  .screen {
    width: 1920px;
    height: 1080px;
    transform-origin: top left;
    display: grid;
    grid-template-columns: 1152px 768px;
  }
  h1,
  h2,
  p {
    margin: 0;
  }

  .photos {
    position: relative;
    height: 1080px;
    overflow: hidden;
    background: radial-gradient(ellipse at 45% 40%, #25302c, #111815 76%);
  }
  .composition {
    position: absolute;
    left: 16px;
    top: 16px;
    width: 1120px;
    height: 992px;
    opacity: 0;
    transition: opacity 2.4s ease;
  }
  .composition.visible {
    opacity: 1;
  }
  .composition figure {
    position: absolute;
    margin: 0;
    overflow: hidden;
    border-radius: 5px;
    box-shadow: 0 12px 32px #0004;
  }
  .composition img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .caption {
    position: absolute;
    left: 0;
    bottom: 0;
    width: 100%;
    height: 68px;
    padding: 14px 30px 20px 96px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    background: linear-gradient(transparent, #101713b3);
    color: #fff;
  }
  .caption span:first-child {
    font-size: 29px;
    font-weight: 650;
  }
  .caption span:last-child {
    font-size: 18px;
    opacity: 0.8;
  }
  .menu {
    position: absolute;
    left: 24px;
    bottom: 14px;
    display: grid;
    place-items: center;
    width: 52px;
    height: 52px;
    border-radius: 50%;
    background: #ffffff1f;
    color: #fff;
  }
  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    justify-content: center;
    padding: 64px;
    background: radial-gradient(ellipse at 0 80%, #293b41, transparent 70%), #1b2029;
  }
  .empty svg {
    width: 100px;
    fill: none;
    stroke: var(--warm);
    stroke-width: 3;
    margin-bottom: 42px;
  }
  .empty h2 {
    font-weight: 450;
    font-size: 59px;
    line-height: 1.12;
    letter-spacing: -2px;
    white-space: pre-line;
  }
  .empty p {
    margin-top: 30px;
    color: var(--muted);
    font-size: 26px;
    line-height: 1.5;
  }

  .dashboard {
    display: grid;
    grid-template-rows: 150px 350px 245px 145px 66px;
    gap: 14px;
    padding: 34px 26px;
    min-width: 0;
  }

  .sky {
    position: relative;
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    padding: 18px 22px;
    overflow: hidden;
    border-radius: 24px;
    background: linear-gradient(160deg, #24435a, #172730 55%, #10202a);
  }
  .brand {
    display: flex;
    gap: 9px;
    align-items: center;
  }
  .brand svg {
    width: 28px;
    height: 28px;
    fill: none;
    stroke: var(--warm);
    stroke-width: 2.3;
  }
  .brand h1 {
    font-size: 22px;
    font-weight: 600;
  }
  .brand p {
    font-size: 12px;
    color: #c4cbd0;
    margin-top: 3px;
  }
  .clock {
    display: flex;
    flex-direction: column;
    text-align: right;
  }
  .clock strong {
    font-size: 49px;
    font-weight: 450;
    letter-spacing: -1px;
    line-height: 1;
  }
  .clock span {
    margin-top: 8px;
    font-size: 15px;
    color: #dee2e7;
  }
  .clock span::first-letter {
    text-transform: uppercase;
  }
  .weather {
    position: absolute;
    left: 23px;
    bottom: 16px;
    display: flex;
    align-items: center;
    gap: 10px;
    color: #f8ca6b;
  }
  .weather strong {
    font-size: 32px;
    font-weight: 450;
    color: #eceff5;
  }
  .weather span {
    font-size: 17px;
    color: #e2e6e4;
  }

  .house {
    position: relative;
    overflow: hidden;
    border-radius: 26px;
    background: var(--surface);
  }
  .levels {
    position: absolute;
    left: 0;
    top: 17px;
    right: 0;
    height: 300px;
    display: grid;
    grid-template-columns: 1fr 1fr;
  }
  .level {
    position: relative;
    min-width: 0;
  }
  .level > span {
    position: absolute;
    top: 0;
    left: 20px;
    z-index: 1;
    font-size: 19px;
    color: var(--muted);
  }
  .level :global(.house3d) {
    position: absolute;
    inset: 24px 0 0;
    height: auto;
    border-radius: 0;
    box-shadow: none;
  }
  .level :global(.house3d .reset),
  .level :global(.house3d .loading) {
    display: none;
  }
  .house-bottom {
    position: absolute;
    left: 20px;
    right: 20px;
    bottom: 13px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    font-size: 15px;
    color: var(--muted);
  }
  .lit {
    color: var(--warm);
  }
  .temps {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .temps span {
    font-size: 14px;
  }
  .temps strong {
    font-size: 20px;
    font-weight: 500;
    color: #eceff5;
  }
  .temps small {
    font-size: 12px;
    margin-right: 7px;
  }

  .energy {
    display: grid;
    grid-template-columns: 260px 1fr;
    gap: 14px;
  }
  .power,
  .daily {
    padding: 18px;
    overflow: hidden;
    border-radius: 26px;
    background: var(--surface);
  }
  .energy h2 {
    font-size: 18px;
    font-weight: 500;
    color: var(--muted);
  }
  .power h2 {
    text-align: center;
  }
  .dial {
    position: relative;
    height: 154px;
  }
  .dial svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    fill: none;
    stroke-width: 10;
    stroke-linecap: round;
  }
  .track {
    stroke: #303643;
  }
  .fill {
    stroke: var(--warm);
    transition: stroke-dasharray 1s ease;
  }
  .dial strong {
    position: absolute;
    top: 61px;
    left: 0;
    width: 100%;
    text-align: center;
    font-size: 38px;
    font-weight: 500;
    letter-spacing: -1px;
  }
  .dial span {
    position: absolute;
    bottom: 10px;
    left: 0;
    width: 100%;
    text-align: center;
    font-size: 14px;
    color: var(--muted);
  }
  .tariff {
    text-align: center;
    font-size: 20px;
    font-weight: 500;
    color: var(--warm);
  }
  .daily-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
  }
  .daily-head strong {
    display: block;
    margin-top: 5px;
    font-size: 34px;
    font-weight: 450;
    letter-spacing: -1px;
  }
  .kwh {
    display: block;
    margin-top: 3px;
    font-size: 18px;
    color: var(--muted);
  }
  .previous {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 8px;
    padding-top: 4px;
    color: var(--muted);
  }
  .previous span {
    font-size: 13px;
  }
  .previous b {
    font-size: 19px;
    font-weight: 450;
  }
  .chart {
    display: flex;
    align-items: flex-end;
    gap: 4px;
    height: 56px;
    margin-top: 8px;
  }
  .chart i {
    flex: 1;
    border-radius: 4px 4px 0 0;
    background: var(--cool);
    opacity: 0.65;
  }
  .chart i.now {
    background: var(--warm);
    opacity: 1;
  }
  .ticks {
    display: flex;
    justify-content: space-between;
    margin-top: 4px;
    font-size: 12px;
    color: var(--muted);
  }

  .notice-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 192px;
    gap: 14px;
    min-width: 0;
  }
  .announce {
    min-width: 0;
    padding: 16px 18px;
    overflow: hidden;
    border: 1px solid #3b4558;
    border-radius: 22px;
    background: linear-gradient(115deg, #202a3b, #171d29);
  }
  .label {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 15px;
    color: var(--cool);
  }
  .label strong {
    font-weight: 550;
  }
  .label span {
    margin-left: auto;
    font-size: 11px;
    color: var(--muted);
  }
  .label i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--cool);
    box-shadow: 0 0 16px #7e9dff88;
  }
  .announce h2 {
    margin-top: 10px;
    font-size: 21px;
    font-weight: 550;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .announce p {
    margin-top: 5px;
    font-size: 18px;
    line-height: 1.3;
    color: #ccd3e1;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  .scene {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 16px 17px;
    overflow: hidden;
    border: 1px solid #404337;
    border-radius: 22px;
    background: #20241f;
  }
  .scene > span {
    font-size: 14px;
    color: #d0d2c7;
  }
  .scene svg {
    width: 25px;
    height: 25px;
    fill: none;
    stroke: #edbb68;
    stroke-width: 1.7;
  }
  .scene strong {
    font-size: 19px;
    font-weight: 500;
    line-height: 1.12;
  }
  .dots {
    position: absolute;
    right: 17px;
    top: 47px;
    display: flex;
    gap: 3px;
  }
  .dots i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }

  .circuits {
    display: flex;
    gap: 12px;
    justify-content: space-between;
    padding: 0 3px;
  }
  .circuits > div {
    display: flex;
    flex-direction: column;
    gap: 3px;
    flex: 1;
    min-width: 0;
  }
  .circuits span {
    font-size: 13px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .circuits strong {
    font-size: 19px;
    font-weight: 450;
  }
  .circuits b {
    display: block;
    height: 2px;
    border-radius: 3px;
    background: #303643;
    overflow: hidden;
  }
  .circuits b i {
    display: block;
    height: 100%;
    background: var(--cool);
  }

  @media (prefers-reduced-motion: reduce) {
    .composition,
    .fill {
      transition: none;
    }
  }
</style>
