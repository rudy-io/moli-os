<script>
  import { onMount } from 'svelte';
  import { home, nameOf } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import Icon from '../ui/Icon.svelte';

  /** « Ce que les assistants ont fait »: every change an agent (Claude,
   *  ChatGPT, Moli…) or a person made to the house's configuration, grouped
   *  by the agent's session, with « Défaire » on each line and on each
   *  session, and the restore points taken before each session. Taking back
   *  a person's change, or going back to a point, asks for the code. */
  let data = $state(null);
  let failed = $state(false);
  let everyone = $state(false);
  let busy = $state(null);
  let notice = $state(null);

  const headers = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };
  const AGENTS = ['mcp', 'api', 'assistant'];

  async function load() {
    try {
      const res = await fetch('/api/changes?limit=300');
      if (!res.ok) throw new Error(String(res.status));
      data = await res.json();
      failed = false;
    } catch {
      failed = true;
    }
  }
  onMount(load);

  const when = (ms) =>
    new Intl.DateTimeFormat(locale(), { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(ms));

  const who = (c) => {
    const surface = t(`systeme.historique.origine.${c.origin}`);
    return c.actor ? `${c.actor} · ${surface}` : surface;
  };

  /** What changed, in a sentence. */
  function describe(c) {
    const b = c.before ?? {};
    const a = c.after ?? {};
    if (c.target.kind === 'label') {
      const device = nameOf(c.target.device) || c.target.device;
      const parts = [];
      const none = t('systeme.historique.aucun');
      if ((b.name ?? null) !== (a.name ?? null)) parts.push(t('systeme.historique.nom', { avant: b.name ?? none, apres: a.name ?? none }));
      if ((b.room ?? null) !== (a.room ?? null)) parts.push(t('systeme.historique.piece', { avant: b.room ?? none, apres: a.room ?? none }));
      if (JSON.stringify(b.points ?? {}) !== JSON.stringify(a.points ?? {})) parts.push(t('systeme.historique.prises'));
      return { title: device, detail: parts.join(' · ') };
    }
    const name = a.name ?? b.name ?? c.target.id;
    if (c.before === null) return { title: name, detail: t('systeme.historique.automatisme_cree') };
    if (c.after === null) return { title: name, detail: t('systeme.historique.automatisme_supprime') };
    if (b.name !== a.name) return { title: name, detail: t('systeme.historique.automatisme_renomme', { avant: b.name }) };
    return { title: name, detail: t('systeme.historique.automatisme_modifie') };
  }

  /** The sessions shown (each with its changes), then the persons' changes. */
  const groups = $derived.by(() => {
    if (!data) return [];
    const shown = data.changes.filter((c) => everyone || AGENTS.includes(c.origin));
    const out = [];
    const bySession = new Map();
    for (const c of shown) {
      if (c.session) {
        let g = bySession.get(c.session);
        if (!g) {
          const s = data.sessions.find((x) => x.id === c.session) ?? { id: c.session, open: 0 };
          g = { key: c.session, session: s, changes: [] };
          bySession.set(c.session, g);
          out.push(g);
        }
        g.changes.push(c);
      } else {
        out.push({ key: `c${c.id}`, session: null, changes: [c] });
      }
    }
    return out;
  });

  async function post(path, label) {
    busy = path;
    notice = null;
    try {
      const res = await fetch(path, { method: 'POST', headers });
      const body = await res.json().catch(() => ({}));
      if (res.status === 403) {
        // A person's change, or a restore point: the code first.
        home.held = { label, reason: 'ton code', custom: () => post(path, label) };
        return;
      }
      if (!res.ok) {
        notice = { bad: true, text: body.error ?? String(res.status) };
        return;
      }
      const left = body.skipped?.length ?? 0;
      notice = left
        ? { bad: true, text: t('systeme.historique.en_partie', { count: left, raison: body.skipped[0].error }) }
        : { bad: false, text: t('systeme.historique.fait') };
    } catch {
      notice = { bad: true, text: t('systeme.historique.injoignable') };
    } finally {
      busy = null;
      load();
    }
  }

  const undoChange = (c) => post(`/api/changes/${c.id}/undo`, t('systeme.historique.defaire'));
  const undoSession = (s) => post(`/api/changes/sessions/${encodeURIComponent(s.id)}/undo`, t('systeme.historique.defaire_session'));
  const backTo = (p) => post(`/api/changes/points/${encodeURIComponent(p.id)}/restore`, t('systeme.historique.revenir'));
</script>

<div class="historique">
  <header>
    <div>
      <h1 class="page-title">{t('systeme.historique.titre')}</h1>
      <p class="page-sub">{t('systeme.historique.sous_titre')}</p>
    </div>
    <label class="toggle">
      <input type="checkbox" bind:checked={everyone} />
      {t('systeme.historique.tout')}
    </label>
  </header>

  {#if notice}
    <p class="notice" class:bad={notice.bad} role="status">
      <Icon name={notice.bad ? 'warning' : 'ok'} size={16} />{notice.text}
    </p>
  {/if}

  {#if failed}
    <p class="muted">{t('systeme.historique.injoignable')}</p>
  {:else if !data}
    <p class="muted">{t('systeme.historique.chargement')}</p>
  {:else if !groups.length}
    <p class="muted">{everyone ? t('systeme.historique.rien') : t('systeme.historique.rien_assistant')}</p>
  {:else}
    <div class="list">
      {#each groups as g (g.key)}
        <section class="card">
          {#if g.session}
            <div class="session">
              <Icon name="robot" size={18} />
              <span class="who">{who(g.changes[0])}</span>
              <span class="when">{when(g.session.from ?? g.changes.at(-1).ts)}</span>
              {#if g.session.open > 1}
                <button class="ghost" disabled={busy !== null} onclick={() => undoSession(g.session)}>
                  <Icon name="history" size={16} />{t('systeme.historique.defaire_session_n', { count: g.session.open })}
                </button>
              {/if}
            </div>
          {/if}
          <ul>
            {#each g.changes as c (c.id)}
              {@const d = describe(c)}
              <li class:undone={c.undone_by != null}>
                <div class="what">
                  <strong>{d.title}</strong>
                  <span>{d.detail}</span>
                  {#if c.reason}<q>{c.reason}</q>{/if}
                  <small>
                    {#if !g.session}{who(c)} · {/if}{when(c.ts)}
                    {#if c.undoes?.length} · {t('systeme.historique.est_un_retour')}{/if}
                  </small>
                </div>
                {#if c.undone_by != null}
                  <span class="chip">{t('systeme.historique.defait')}</span>
                {:else}
                  <button class="ghost" disabled={busy !== null} onclick={() => undoChange(c)}>
                    <Icon name="history" size={16} />{t('systeme.historique.defaire')}
                  </button>
                {/if}
              </li>
            {/each}
          </ul>
        </section>
      {/each}
    </div>
  {/if}

  {#if data?.points?.length}
    <section class="card points">
      <h2><Icon name="save" size={18} />{t('systeme.historique.points_titre')}</h2>
      <p class="muted">{t('systeme.historique.points_aide')}</p>
      <ul>
        {#each data.points as p (p.id)}
          <li>
            <div class="what">
              <strong>{when(p.ts)}</strong>
              <small>{t('systeme.historique.point_avant', { qui: p.actor ?? t(`systeme.historique.origine.${p.origin}`) })}</small>
            </div>
            <button class="ghost" disabled={busy !== null} onclick={() => backTo(p)}>
              <Icon name="repeat" size={16} />{t('systeme.historique.revenir')}
            </button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
</div>

<style>
  .historique {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 20px;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--ink-2);
  }

  .list {
    display: grid;
    gap: 16px;
  }

  .card {
    display: grid;
    gap: 10px;
  }

  .session {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }

  .session .who {
    font-weight: 600;
  }

  .session .when {
    color: var(--ink-2);
    font-size: 0.88rem;
    flex: 1;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
  }

  li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }

  li:first-child {
    border-top: none;
  }

  li.undone .what {
    opacity: 0.55;
  }

  .what {
    flex: 1;
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .what span {
    color: var(--ink);
  }

  .what q {
    color: var(--ink-2);
    font-style: italic;
  }

  .what small {
    color: var(--ink-2);
    font-size: 0.82rem;
  }

  .ghost {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    padding: 7px 14px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--surface);
    font-size: 0.9rem;
  }

  .ghost:hover:not(:disabled) {
    background: var(--surface-2);
  }

  .ghost:disabled {
    opacity: 0.5;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: 1rem;
  }

  .notice {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    color: var(--good, var(--ink));
  }

  .notice.bad {
    color: var(--warm);
  }
</style>
