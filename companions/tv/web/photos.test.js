import test from 'node:test';
import assert from 'node:assert/strict';
import { startPhotos } from './photos.js';

function element() {
    const classes = new Set();
    return {
        children: [], style: {}, dataset: {}, hidden: false, paragraph: {}, querySelector() { return this.paragraph; },
        classList: {
            contains: name => classes.has(name),
            toggle(name, on) { if (on) classes.add(name); else classes.delete(name); },
            add: name => classes.add(name),
            remove: name => classes.delete(name),
        },
        append(child) { this.children.push(child); },
        replaceChildren() { this.children.length = 0; },
        remove() {},
        removeAttribute(name) { delete this[name]; },
    };
}

function setup(t, photos) {
    const saved = Object.fromEntries(
        ['document', 'Image', 'setTimeout', 'clearTimeout'].map(key => [key, globalThis[key]]),
    );
    const timers = new Map();
    const host = element();
    const empty = element();
    const loads = [];
    const catalogue = { photos, reads: 0 };
    let nextTimer = 0;
    let now = 0;
    globalThis.document = { createElement: element };
    globalThis.setTimeout = (callback, delay = 0) => {
        const id = ++nextTimer;
        timers.set(id, { callback, due: now + delay });
        return id;
    };
    globalThis.clearTimeout = id => timers.delete(id);
    globalThis.Image = class {
        naturalWidth = 1600;
        naturalHeight = 900;
        set src(path) {
            loads.push(path);
            queueMicrotask(() => {
                if (path.startsWith('/bad')) this.onerror?.();
                else this.onload?.();
            });
        }
    };
    const stop = startPhotos({
        get: async () => {
            catalogue.reads++;
            return { photos: catalogue.photos };
        },
        host,
        empty,
    });
    t.after(() => {
        try { stop(); }
        finally {
            for (const [key, value] of Object.entries(saved)) {
                if (value === undefined) delete globalThis[key];
                else globalThis[key] = value;
            }
        }
    });

    const settled = () => new Promise(resolve => setImmediate(resolve));
    async function runUntil(predicate, limit = 18) {
        await settled();
        for (let i = 0; i < limit && !predicate(); i++) {
            const pending = [...timers.entries()].sort((a, b) => a[1].due - b[1].due)[0];
            if (!pending) break;
            const [id, { callback, due }] = pending;
            timers.delete(id);
            now = due;
            callback();
            await settled();
        }
        return predicate();
    }

    const hasVisiblePhotos = () => host.children.some(stage =>
        stage.classList.contains('visible') && !stage.hidden && stage.children.length > 0,
    );
    return { catalogue, loads, empty, hasVisiblePhotos, runUntil };
}

test('un lot illisible ne bloque pas les autres photos', async t => {
    const gallery = setup(t, ['/bad1', '/bad2', '/good']);
    assert.ok(await gallery.runUntil(gallery.hasVisiblePhotos), JSON.stringify(gallery.loads));
    assert.ok(gallery.loads.includes('/good'), JSON.stringify(gallery.loads));
});

test('le retrait de toutes les photos efface le dernier affichage', async t => {
    const gallery = setup(t, ['/good']);
    assert.ok(await gallery.runUntil(gallery.hasVisiblePhotos));
    gallery.catalogue.photos = [];
    assert.ok(await gallery.runUntil(() => gallery.catalogue.reads > 1));
    assert.equal(gallery.hasVisiblePhotos(), false);
    assert.equal(gallery.empty.hidden, false);
    assert.equal(gallery.empty.paragraph.textContent, 'Les prochaines photos apparaîtront ici.');
    gallery.catalogue.photos = ['/new'];
    assert.ok(await gallery.runUntil(gallery.hasVisiblePhotos));
    assert.ok(gallery.loads.includes('/new'));
});

test('un nouveau lot remplace les exemples sans relancer la veille', async t => {
    const gallery = setup(t, ['/example1', '/example2']);
    assert.ok(await gallery.runUntil(gallery.hasVisiblePhotos));
    gallery.catalogue.photos = ['/google-new1', '/google-new2'];
    assert.ok(await gallery.runUntil(() => gallery.loads.includes('/google-new1')));
    assert.ok(gallery.hasVisiblePhotos());
});
