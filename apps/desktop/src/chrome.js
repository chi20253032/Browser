// Shizuku shows its tabs itself, so Chromium's tab functions know nothing of them. This gives
// extensions the real ones. The browser provides __shizukuSend.
(() => {
  const api = globalThis.chrome;
  if (!api?.runtime?.id || globalThis.__shizukuReply) return;
  const waiting = new Map(), hears = {};
  let last = 0;
  const link = (text) => globalThis.__shizukuSend(text);
  const ask = (op, args = {}) => new Promise((yes, no) => {
    waiting.set(++last, [yes, no]);
    link(JSON.stringify({ n: last, op, args }));
  });
  const put = (o, name, value) => { try { Object.defineProperty(o, name, { value, configurable: true, writable: true, enumerable: true }); } catch {} };
  put(globalThis, '__shizukuReply', (n, ok, value) => { const w = waiting.get(n); waiting.delete(n); w?.[ok ? 0 : 1](ok ? value : new Error(value)); });
  put(globalThis, '__shizukuEvent', (name, args) => { for (const f of [...(hears[name] ?? [])]) try { f(...args); } catch (e) { console.error(e); } });
  // Chrome functions take a callback or return a promise.
  const call = (f) => (...args) => {
    const back = typeof args.at(-1) === 'function' ? args.pop() : null;
    const result = f(...args);
    if (!back) return result;
    result.then(back, (e) => { console.error(e); back(); });
  };
  const event = (name) => {
    const list = hears[name] = new Set();
    return { addListener: (f) => void list.add(f), removeListener: (f) => void list.delete(f), hasListener: (f) => list.has(f), hasListeners: () => list.size > 0 };
  };
  const fits = (pattern, url) => {
    if (!url) return false;
    if (pattern === '<all_urls>') return /^(https?|file|ftp):/.test(url);
    const m = /^(\*|[a-z-]+):\/\/([^/]*)(\/.*)$/.exec(pattern);
    if (!m) return false;
    const u = new URL(url), glob = (s) => new RegExp('^' + s.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*') + '$');
    return (m[1] === '*' ? /^https?:$/.test(u.protocol) : u.protocol === m[1] + ':')
      && (m[2] === '*' || u.host === m[2] || u.hostname === m[2] || m[2].startsWith('*.') && (u.hostname === m[2].slice(2) || u.hostname.endsWith(m[2].slice(1))))
      && glob(m[3]).test(u.pathname + u.search);
  };
  const query = async (q = {}) => (await ask('tabs')).filter((t) =>
    ['active', 'status', 'index', 'pinned', 'audible', 'highlighted', 'incognito', 'discarded'].every((k) => q[k] === undefined || q[k] === t[k])
    && (q.windowId === undefined || q.windowId === -2 || q.windowId === t.windowId)
    && (q.title === undefined || fits('http://x/' + q.title, 'http://x/' + t.title))
    && (q.url === undefined || [q.url].flat().some((p) => fits(p, t.url))));
  const one = async (id) => {
    const t = (await ask('tabs')).find((t) => id === undefined ? t.active : t.id === id);
    if (!t) throw new Error(`No tab with id: ${id}.`);
    return t;
  };
  const split = (a) => typeof a[0] === 'number' || a[0] == null ? a : [undefined, ...a];
  const tabs = {
    query, get: one,
    create: (o = {}) => ask('create', { ...o, url: o.url && new URL(o.url, api.runtime.getURL('/')).href }),
    update: async (...a) => { const [id, o] = split(a); const t = await one(id); return ask('update', { ...o, id: t.id }); },
    remove: async (ids) => { for (const id of [ids].flat()) await ask('remove', { id }); },
    reload: async (...a) => ask('reload', { id: (await one(split(a)[0])).id }),
    goBack: async (id) => ask('back', { id: (await one(id)).id }),
    goForward: async (id) => ask('forward', { id: (await one(id)).id }),
    duplicate: async (id) => ask('create', { url: (await one(id)).url }),
    highlight: async (o) => { await ask('update', { id: (await query({ index: [o.tabs].flat()[0] }))[0]?.id, active: true }); return pane(); },
  };
  const pane = async (o) => {
    const w = { id: 1, focused: true, type: 'normal', state: 'normal', incognito: false, alwaysOnTop: false };
    return o?.populate ? { ...w, tabs: await query() } : w;
  };
  const windows = {
    get: (_, o) => pane(o), getCurrent: pane, getLastFocused: pane, getAll: async (o) => [await pane(o)],
    create: async (o = {}) => { for (const url of [o.url ?? []].flat()) await tabs.create({ url }); return pane({ populate: true }); },
    update: () => pane(), remove: async () => {},
  };
  for (const [space, functions, events] of [
    [api.tabs, tabs, ['onCreated', 'onUpdated', 'onActivated', 'onRemoved']],
    [api.windows, windows, []],
  ]) {
    if (!space) continue;
    for (const k in functions) put(space, k, call(functions[k]));
    for (const k of events) put(space, k, event(k));
  }
  if (api.runtime.openOptionsPage) put(api.runtime, 'openOptionsPage', call(() => ask('options')));
  if (api.action) put(api.action, 'openPopup', call(() => ask('popup')));
  ask('hello').catch(() => {});
  // The bubble under the toolbar is as large as the page wants to be.
  if (globalThis.document) addEventListener('DOMContentLoaded', () => {
    let before = '';
    const measure = () => {
      const page = document.documentElement, old = page.style.width;
      page.style.width = 'max-content';
      const w = Math.ceil(Math.max(page.getBoundingClientRect().width, document.body.getBoundingClientRect().width));
      page.style.width = old;
      const h = Math.ceil(Math.max(page.getBoundingClientRect().height, document.body.scrollHeight));
      if (before !== (before = w + 'x' + h)) ask('size', { url: location.href, w, h }).catch(() => {});
    };
    new ResizeObserver(measure).observe(document.body);
    addEventListener('load', measure);
    measure();
  });
})();
