<script>
  import { onDestroy, onMount, untrack } from 'svelte';
  import { device, value, home, hub, nameOf, protectedCamera, refreshSession, relative } from '../lib/home.svelte.js';
  import { people } from '../lib/people.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';

  /** A camera image, refreshed every `refresh` seconds while visible.
   *  Battery cameras refresh only when asked: every image wakes them.
   *  A protected camera shows a padlock to a screen nobody signed in on: a
   *  tap asks for the code, then its images come.
   *  `onsize(w, h)`: the image's proportions, as each one shows. */
  let { id, name, refresh = 10, battery = false, big = false, onopen = null, onsize = null } = $props();

  /** Never two automatic images closer than this, whatever re-runs. */
  const MIN_GAP = 1000;
  /** An image that has not come in this long is given up. */
  const LOAD_TIMEOUT = 10_000;

  let src = $state(null);
  let loading = $state(false);
  let failed = $state(false);
  // The server wants a person for this camera (the code).
  let refused = $state(false);
  let shotAt = $state(null);
  // A tab in the background asks for nothing (it catches up when shown).
  let visible = document.visibilityState === 'visible';
  let lastAt = 0;
  let destroyed = false;

  // Plain values: a parent rebuilding its camera objects does not restart
  // the tile (each restart fetched an image: one per live event).
  const camera = $derived(id);
  const guarded = $derived(protectedCamera(id));
  const human = $derived(hub.session?.human === true);
  // A guest's code opens nothing more: they keep « no image ».
  const locked = $derived(refused && people.me?.role !== 'guest');
  const every = $derived(!battery && refresh > 0 ? refresh * 1000 : 0);

  async function load(asked = false) {
    if (loading || !visible) return;
    // Refused: nothing to ask again before the code (or another room).
    if (!asked && (refused || Date.now() - lastAt < MIN_GAP)) return;
    lastAt = Date.now();
    loading = true;
    // A request left hanging (Moli restarting, a slow camera, the browser's
    // connections all taken) must not freeze the tile: given up after 10 s,
    // the next round asks again.
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), LOAD_TIMEOUT);
    try {
      const res = await fetch(`/api/devices/${encodeURIComponent(id)}/snapshot`, { signal: abort.signal });
      if (res.status === 403 && protectedCamera(id)) {
        refused = true;
        // The last image was a person's: gone with their session.
        if (src) URL.revokeObjectURL(src);
        src = null;
        // It lapsed without this page knowing: the next code must be seen.
        if (hub.session?.human) refreshSession();
      }
      if (!res.ok) throw new Error(res.status);
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      // Swap only once decoded: no flash between frames.
      const img = new Image();
      img.src = url;
      // A hidden tab never settles decode(): never wait for it for long.
      await Promise.race([img.decode().catch(() => {}), new Promise((r) => setTimeout(r, 2000))]);
      // Gone while it loaded: nobody will show (nor free) it.
      if (destroyed) {
        URL.revokeObjectURL(url);
        return;
      }
      if (src) URL.revokeObjectURL(src);
      src = url;
      shotAt = Date.now();
      failed = false;
      refused = false;
    } catch {
      failed = true;
    } finally {
      clearTimeout(timer);
      loading = false;
    }
  }

  /** The code, then the image. */
  function unlock() {
    // « protected »: the sheet says why in its own words (`PinSheet`).
    home.held = { label: name || nameOf(id), reason: 'protected camera', custom: () => load(true), above: true };
  }

  function tap() {
    if (locked) unlock();
    else if (onopen) onopen(id);
    else load(true);
  }

  function onVisibility() {
    visible = document.visibilityState === 'visible';
    if (visible) load();
  }

  onMount(() => {
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  });

  $effect(() => {
    void camera;
    // The code typed, the camera in another room: asked again at once.
    void human;
    void guarded;
    const ms = every;
    // Untracked: `load` reads and writes `loading`, which must not restart this.
    untrack(() => load(true));
    if (!ms) return;
    const timer = setInterval(() => load(), ms);
    return () => clearInterval(timer);
  });

  onDestroy(() => {
    destroyed = true;
    if (src) URL.revokeObjectURL(src);
  });

  const EVENTS = [
    ['doorbell', 'salon.evenement.sonnette', 'bell', 'alert'],
    ['person', 'salon.evenement.personne', 'account', 'warm'],
    ['vehicle', 'salon.evenement.vehicule', 'car', 'cool'],
    ['animal', 'salon.evenement.animal', 'dog', 'good'],
    ['package', 'salon.evenement.colis', 'package', 'good'],
    ['motion', 'salon.evenement.mouvement', 'motion', ''],
  ];
  const active = $derived(EVENTS.filter(([key]) => value(id, key) === true || (key === 'person' && Number(value(id, 'person')) > 0)));
  const online = $derived(device(id)?.online !== false);
</script>

<figure class="cam" class:big>
  <button class="frame" onclick={tap} aria-label={t(locked ? 'salon.camera.deverrouiller' : onopen ? 'salon.camera.agrandir' : 'salon.camera.actualiser', { nom: name })}>
    {#if src}
      <img {src} alt={t('salon.camera.image', { nom: name })} onload={(e) => onsize?.(e.currentTarget.naturalWidth, e.currentTarget.naturalHeight)} />
    {:else if locked}
      <span class="placeholder"><Icon name="lock" size={34} /><small>{t('salon.camera.protegee')}</small><span class="chip cool">{t('salon.camera.saisir_code')}</span></span>
    {:else}
      <span class="placeholder"><Icon name="cctv" size={34} /><small>{failed ? t('salon.camera.indisponible') : t('salon.camera.chargement')}</small></span>
    {/if}
    <span class="top">
      <span class="live" class:off={!online || failed}><i></i>{name}</span>
      {#if battery}<span class="chip">{t('salon.camera.batterie')} · {shotAt ? relative(shotAt, home.now) : t('salon.camera.toucher_voir')}</span>{/if}
    </span>
    {#if active.length}
      <span class="events">
        {#each active as [key, label, icon, tone] (key)}
          <span class="chip {tone}"><Icon name={icon} size={15} />{t(label)}</span>
        {/each}
      </span>
    {/if}
    {#if loading && !src}<span class="spinner" aria-hidden="true"></span>{/if}
  </button>
</figure>

<style>
  .cam {
    margin: 0;
  }

  .frame {
    all: unset;
    box-sizing: border-box;
    position: relative;
    display: block;
    width: 100%;
    aspect-ratio: 16 / 9;
    border-radius: var(--r-md);
    overflow: hidden;
    background: #111621;
    cursor: pointer;
  }

  .frame:focus-visible {
    outline: 3px solid var(--cool);
    outline-offset: 3px;
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .placeholder {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 8px;
    color: #8a93a8;
    font-size: 13px;
  }

  .top {
    position: absolute;
    top: 12px;
    left: 12px;
    right: 12px;
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .live {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px 6px 10px;
    border-radius: 999px;
    background: rgb(10 14 22 / 55%);
    backdrop-filter: blur(6px);
    color: #fff;
    font-weight: 650;
    font-size: 13px;
  }

  .live i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #3ddc97;
    box-shadow: 0 0 0 4px rgb(61 220 151 / 25%);
  }

  .live.off i {
    background: #8a93a8;
    box-shadow: none;
  }

  .top .chip {
    background: rgb(10 14 22 / 55%);
    color: #e8ecf4;
    backdrop-filter: blur(6px);
  }

  .events {
    position: absolute;
    left: 12px;
    bottom: 12px;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .spinner {
    position: absolute;
    right: 14px;
    bottom: 14px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    border: 2px solid #fff6;
    border-top-color: #fff;
    animation: spin 0.8s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
