<script>
  import { device, value, act, shownOn, nameOf, num, relative, home, since, deviceKind, pending } from '../lib/home.svelte.js';
  import { hub } from '../../lib/hub.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';
  import LightTile from './LightTile.svelte';
  import { decideCardDeletion } from '../lib/home.svelte.js';
  import CoverTile from './CoverTile.svelte';
  import ImpulseTile from './ImpulseTile.svelte';
  import CameraTile from './CameraTile.svelte';
  import { canWrite } from '../lib/capabilities.js';
  import { impulseIcon } from '../lib/icons.js';
  import { itemTile, contactOpen, splitPoint } from '../lib/custom-card.js';

  /** One of the house's own cards (home.json `cards`, #343), as the server
   *  served it: bounded, and holding only what this screen may see. Every
   *  order goes through `act`, so through the house's guard like anywhere
   *  else (a code asked each time is asked here too). */
  let { card } = $props();

  const deviceOf = (item) => item.device ?? item.camera ?? splitPoint(item.point)[0];
  const label = (item) => item.name ?? (device(deviceOf(item)) ? nameOf(deviceOf(item)) : t('maison.carte.element'));
  const tile = (item) => {
    const d = device(deviceOf(item));
    return itemTile(item, d, deviceKind(d));
  };
  // A camera's pace: the one the house gave it among its cameras
  // (`favorites.cameras[].refresh`), else every 15 s.
  const pace = (id) => (home.config?.favorites?.cameras ?? []).find((c) => c.id === id)?.refresh ?? 15;
  const live = (item) => hub.connected === true && device(deviceOf(item))?.online !== false;
  const writable = (item) => {
    const [id, key] = splitPoint(item.point);
    return live(item) && canWrite(device(id), key) && !pending(id, key);
  };

  /** Whether what an impulse moves is open, from its contact (`null`: not known). */
  function stateOpen(item) {
    const [id, key] = splitPoint(item.state);
    if (!id || device(id)?.online === false) return null;
    return contactOpen(key, value(id, key));
  }

  /** « Fermé », « Ouvert · il y a 12 min »: what an impulse moves. */
  function stateLine(item) {
    const open = stateOpen(item);
    if (open == null) return null;
    if (!open) return t('maison.carte.ferme');
    const [id, key] = splitPoint(item.state);
    const ts = since(id, key);
    return ts ? t('maison.carte.ouvert_quand', { quand: relative(ts, home.now) }) : t('maison.carte.ouvert');
  }

  /** A read-only binary: a contact says open or closed, anything else yes or no. */
  function binaryWord(item) {
    const [id, key] = splitPoint(item.point);
    const v = value(id, key);
    const semantic = device(id)?.points?.find((p) => p.key === key)?.semantic;
    if (semantic === 'contact' || key === 'contact' || key === 'doorcontact_state') {
      const open = contactOpen(key, v);
      return open == null ? '—' : t(open ? 'maison.carte.ouvert' : 'maison.carte.ferme');
    }
    return typeof v === 'boolean' ? t(v ? 'maison.carte.oui' : 'maison.carte.non') : '—';
  }

  function measure(item) {
    const [id, key] = splitPoint(item.point);
    const v = value(id, key);
    if (typeof v !== 'number') return '—';
    const unit = device(id)?.points?.find((p) => p.key === key)?.unit;
    return `${num(v, Number.isInteger(v) ? 0 : 1)}${unit ? ` ${unit}` : ''}`;
  }

  function shown(item) {
    const [id, key] = splitPoint(item.point);
    const v = value(id, key);
    return v == null || v === '' ? '—' : String(v);
  }

  function pulse(item) {
    act(item.point, 'cycle', t('commun.action', { label: label(item), action: t('commun.volet.impulsion') }));
  }

  // An agent asked that the card be deleted (`delete_card`): a person decides.
  let deciding = $state(false);
  async function decide(keep) {
    deciding = true;
    await decideCardDeletion(card.id, keep);
    deciding = false;
  }

  function flip(item) {
    const [id, key] = splitPoint(item.point);
    const on = shownOn(id, key);
    act(item.point, !on, t(on ? 'maison.accueil.raccourci_eteindre' : 'maison.accueil.raccourci_allumer', { name: label(item) }));
  }
</script>

<section class="card custom" aria-label={card.title ?? t('maison.carte.carte')}>
  {#if card.title}
    <div class="card-head"><h2><Icon name={card.icon ?? 'home'} size={18} />{card.title}</h2></div>
  {/if}
  {#if card.delete_asked && hub.session?.human}
    <div class="asked" role="status">
      <span>{t('maison.carte.suppression_demandee', { qui: card.delete_asked })}</span>
      <button disabled={deciding} onclick={() => decide(false)}>{t('maison.carte.supprimer')}</button>
      <button disabled={deciding} onclick={() => decide(true)}>{t('maison.carte.garder')}</button>
    </div>
  {/if}
  {#each card.rows as row, r (r)}
    <div class="row">
      {#each row as item, i (i)}
        {@const kind = tile(item)}
        {#if kind === 'camera'}
          <div class="cam"><CameraTile id={item.camera} name={label(item)} refresh={pace(item.camera)} onopen={() => (location.hash = '#/cameras')} /></div>
        {:else if kind === 'light'}
          <LightTile id={item.device} name={item.name ?? null} icon={item.icon ?? 'light'} />
        {:else if kind === 'cover'}
          <CoverTile id={item.device} name={item.name ?? null} />
        {:else if kind === 'impulse-device'}
          <ImpulseTile id={item.device} name={item.name ?? null} />
        {:else if kind === 'impulse'}
          {@const line = item.state ? stateLine(item) : null}
          <!-- Open: said in the house's warning colour, as an open door in Pièces. -->
          <button class="pad" class:open={item.state && stateOpen(item) === true} disabled={!writable(item)} onclick={() => pulse(item)} aria-label={t('commun.action', { label: label(item), action: t('commun.volet.impulsion') })}>
            <span class="dot"><Icon name={live(item) ? (item.icon ?? impulseIcon(label(item))) : 'offline'} size={20} /></span>
            <span class="text"><b>{label(item)}</b>{#if line}<small>{line}</small>{/if}</span>
          </button>
        {:else if kind === 'switch'}
          {@const [id, key] = splitPoint(item.point)}
          {@const on = shownOn(id, key)}
          <button class="pad" class:on aria-pressed={on} disabled={!writable(item)} onclick={() => flip(item)}>
            <span class="dot"><Icon name={live(item) ? (item.icon ?? 'power') : 'offline'} size={20} /></span>
            <span class="text"><b>{label(item)}</b></span>
          </button>
        {:else if kind === 'missing'}
          <div class="pad off" role="status"><span class="dot"><Icon name="offline" size={20} /></span><span class="text"><b>{label(item)}</b><small>{t('maison.carte.indisponible')}</small></span></div>
        {:else}
          <div class="pad info">
            <span class="dot"><Icon name={item.icon ?? (kind === 'binary' ? 'door' : kind === 'measure' ? 'thermometer' : 'info')} size={20} /></span>
            <span class="text"><b>{label(item)}</b><small class="num">{kind === 'binary' ? binaryWord(item) : kind === 'measure' ? measure(item) : kind === 'value' ? shown(item) : live(item) ? t('maison.carte.en_ligne') : t('maison.carte.indisponible')}</small></span>
          </div>
        {/if}
      {/each}
    </div>
  {/each}
</section>

<style>
  .custom {
    display: grid;
    gap: 10px;
  }

  .custom .card-head {
    margin-bottom: 6px;
  }

  .asked {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--r-md);
    background: var(--warm-soft);
    color: var(--warm-ink);
    font-weight: 650;
  }

  .asked span {
    flex: 1 1 180px;
  }

  .asked button {
    min-height: 40px;
    padding: 0 14px;
    border: 0;
    border-radius: var(--r-md);
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    cursor: pointer;
  }

  .asked button:focus-visible {
    outline: 3px solid var(--cool);
    outline-offset: 3px;
  }

  .row {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 10px;
  }

  .cam {
    grid-column: 1 / -1;
  }

  .pad {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    min-height: 56px;
    padding: 10px 12px;
    border: 0;
    border-radius: var(--r-md);
    background: var(--surface-2);
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  button.pad {
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color 160ms ease, transform 160ms ease;
  }

  button.pad:not(:disabled):active {
    transform: scale(0.97);
  }

  button.pad:disabled {
    color: var(--ink-2);
    cursor: default;
  }

  button.pad:focus-visible {
    outline: 3px solid var(--cool);
    outline-offset: 3px;
  }

  .pad.on {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .pad.off {
    color: var(--ink-3);
  }

  .pad.open .dot {
    background: var(--warm);
    color: var(--on-warm);
  }

  .pad.open small {
    color: var(--warm-ink);
    font-weight: 650;
  }

  .dot {
    display: grid;
    place-items: center;
    flex: none;
    width: 34px;
    height: 34px;
    border-radius: 50%;
    background: var(--surface);
    color: var(--ink-3);
  }

  .pad.on .dot {
    background: var(--warm);
    color: var(--on-warm);
  }

  .text {
    display: grid;
    min-width: 0;
    line-height: 1.3;
  }

  .text b {
    font-weight: 650;
    overflow-wrap: anywhere;
  }

  .text small {
    color: var(--ink-2);
    font-size: 13px;
  }

  @media (hover: hover) {
    button.pad:not(:disabled):hover {
      background: var(--surface-3);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    button.pad {
      transition: none;
    }
    button.pad:not(:disabled):active {
      transform: none;
    }
  }
</style>
