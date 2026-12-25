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
  const native = {};
  for (const k of ['getZoom', 'setZoom', 'getZoomSettings', 'setZoomSettings', 'detectLanguage']) native[k] = api.tabs?.[k]?.bind(api.tabs);
  // Chromium takes no number to mean the window in front, which it does not know.
  const onTab = (k) => async (...a) => { const [id, ...rest] = split(a); return native[k]((await one(id)).id, ...rest); };
  const split = (a) => typeof a[0] === 'number' || a[0] == null ? a : [undefined, ...a];
  const tabs = {
    query, get: one,
    create: (o = {}) => ask('create', { ...o, url: o.url && new URL(o.url, api.runtime.getURL('/')).href }),
    update: async (...a) => { const [id, o] = split(a); const t = await one(id); return ask('update', { ...o, id: t.id, url: o.url && new URL(o.url, api.runtime.getURL('/')).href }); },
    remove: async (ids) => { for (const id of [ids].flat()) await ask('remove', { id }); },
    reload: async (...a) => { const [id, o] = split(a); return ask('reload', { id: (await one(id)).id, hard: !!o?.bypassCache }); },
    goBack: async (id) => ask('back', { id: (await one(id)).id }),
    goForward: async (id) => ask('forward', { id: (await one(id)).id }),
    duplicate: async (id) => ask('create', { url: (await one(id)).url }),
    highlight: async (o) => { await ask('update', { id: (await query({ index: [o.tabs].flat()[0] }))[0]?.id, active: true }); return pane(); },
    getCurrent: async () => (await ask('current')) ?? undefined,
    move: async (ids, o) => { const out = []; let to = o.index; for (const id of [ids].flat()) { await ask('move', { id, index: to < 0 ? undefined : to++ }); out.push(await one(id)); } return Array.isArray(ids) ? out : out[0]; },
    captureVisibleTab: (...a) => ask('capture', split(a)[1] ?? {}),
    getZoom: onTab('getZoom'), setZoom: onTab('setZoom'), getZoomSettings: onTab('getZoomSettings'),
    setZoomSettings: onTab('setZoomSettings'), detectLanguage: (...a) => onTab('detectLanguage')(...a).catch(() => 'und'),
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

  // Bookmarks are kept as a list with folder names; extensions expect a tree with ids.
  const root = { id: '0', title: '' }, bar = 'ブックマーク';
  const folderOf = (id) => id === undefined || id === '0' || id === '1' ? '' : id.startsWith('f:') ? id.slice(2) : null;
  const tree = async () => {
    const top = { id: '1', parentId: '0', index: 0, title: bar, syncing: false, folderType: 'bookmarks-bar', children: [] }, all = new Map([['', top]]);
    const folder = (path) => {
      if (all.has(path)) return all.get(path);
      const cut = path.lastIndexOf('/'), up = folder(cut < 0 ? '' : path.slice(0, cut));
      const f = { id: 'f:' + path, parentId: up.id, index: up.children.length, title: path.slice(cut + 1), syncing: false, children: [] };
      up.children.push(f); all.set(path, f);
      return f;
    };
    for (const b of await ask('bookmarks')) {
      const up = folder(b.folder);
      up.children.push({ id: 'b:' + b.url, parentId: up.id, index: up.children.length, title: b.title, url: b.url, dateAdded: b.time, syncing: false });
    }
    return { ...root, syncing: false, children: [top] };
  };
  const nodes = (n) => [n, ...(n.children ?? []).flatMap(nodes)];
  const flat = async () => nodes(await tree());
  const bare = ({ children, ...n }) => n;
  const node = async (id) => {
    const n = (await flat()).find((n) => n.id === id);
    if (!n) throw new Error("Can't find bookmark for id.");
    return n;
  };
  const change = async (id, now) => {
    const n = await node(id);
    if (!n.url) throw new Error('フォルダーの変更には対応していません');
    const url = now.url ?? n.url;
    await ask('bookmark', { old: n.url, url, title: now.title ?? n.title, folder: folderOf(now.parentId ?? n.parentId) ?? '' });
    return bare(await node('b:' + url));
  };
  const drop = async (id) => { const n = await node(id); for (const b of nodes(n)) if (b.url) await ask('unbookmark', { url: b.url }); hear('onRemoved', 'bookmarks', id, { parentId: n.parentId, index: n.index, node: bare(n) }); };
  const hear = (name, space, ...args) => globalThis.__shizukuEvent(space + '.' + name, args);
  const bookmarks = {
    getTree: async () => [await tree()], getSubTree: async (id) => [await node(id)],
    get: async (ids) => { const out = []; for (const id of [ids].flat()) out.push(bare(await node(id))); return out; },
    getChildren: async (id) => ((await node(id)).children ?? []).map(bare),
    getRecent: async (n) => (await flat()).filter((b) => b.url).sort((a, b) => b.dateAdded - a.dateAdded).slice(0, n),
    search: async (q) => {
      const o = typeof q === 'string' ? { query: q } : q, words = (o.query ?? '').toLowerCase().split(/\s+/).filter(Boolean);
      return (await flat()).filter((b) => b.id.length > 1 && (o.url === undefined || b.url === o.url) && (o.title === undefined || b.title === o.title)
        && words.every((w) => (b.title + ' ' + (b.url ?? '')).toLowerCase().includes(w))).map(bare);
    },
    create: async (o) => {
      const up = folderOf(o.parentId) ?? '';
      if (!o.url) { const path = (up ? up + '/' : '') + (o.title ?? '').replaceAll('/', '／'); return { id: 'f:' + path, parentId: o.parentId ?? '1', index: 0, title: o.title ?? '', syncing: false }; }
      const url = new URL(o.url).href;
      await ask('bookmark', { url, title: o.title ?? '', folder: up });
      const made = bare(await node('b:' + url));
      hear('onCreated', 'bookmarks', made.id, made);
      return made;
    },
    update: change, move: change, remove: drop, removeTree: drop,
  };
  const visits = {
    search: async (q) => {
      const words = (q.text ?? '').toLowerCase().split(/\s+/).filter(Boolean), from = q.startTime ?? Date.now() - 864e5;
      return (await ask('history')).filter((h) => h.lastVisitTime >= from && h.lastVisitTime <= (q.endTime ?? Infinity)
        && words.every((w) => (h.title + ' ' + h.url).toLowerCase().includes(w)))
        .sort((a, b) => b.lastVisitTime - a.lastVisitTime).slice(0, q.maxResults || (q.maxResults === 0 ? Infinity : 100));
    },
    getVisits: async ({ url }) => (await ask('history')).filter((h) => h.url === url)
      .map((h) => ({ id: h.id, visitId: '1', visitTime: h.lastVisitTime, referringVisitId: '0', transition: 'link', isLocal: true })),
    addUrl: (o) => ask('visit', { url: o.url, title: o.title ?? '' }), deleteUrl: (o) => ask('forget', { url: o.url }),
    deleteRange: (o) => ask('forget', { from: o.startTime, to: o.endTime }), deleteAll: () => ask('forget'),
  };

  // The menu of the page belongs to us as well.
  let items = null, turn = Promise.resolve();
  const edit = (f) => turn = turn.catch(() => {}).then(async () => { items ??= await ask('menus'); f(); await ask('menu', { items }); });
  const clean = ({ onclick, ...o }) => o;
  const same = (a) => (i) => i.id === a;
  const menus = api.contextMenus && {
    create: (o, back) => {
      const id = o.id ?? 'shizuku-' + crypto.randomUUID();
      const made = edit(() => {
        if (items.some(same(id))) throw new Error(`Cannot create item with duplicate id ${id}`);
        items.push({ type: 'normal', ...clean(o), id });
      });
      made.then(() => back?.(), (e) => { console.error(e); back?.(); });
      return id;
    },
    update: call((id, o) => edit(() => { const i = items.find(same(id)); if (!i) throw new Error(`Cannot find menu item with id ${id}`); Object.assign(i, clean(o)); })),
    remove: call((id) => edit(() => { const gone = new Set([id]); for (let n = -1; n !== gone.size;) { n = gone.size; for (const i of items) if (gone.has(i.parentId)) gone.add(i.id); } items = items.filter((i) => !gone.has(i.id)); })),
    removeAll: call(() => edit(() => { items = []; })),
  };

  for (const [space, functions, events] of [
    [api.tabs, tabs, ['onCreated', 'onUpdated', 'onActivated', 'onRemoved']],
    [api.windows, windows, []],
    [api.bookmarks, bookmarks, []],
    [api.history, visits, []],
    [api.tabGroups, { query: async () => [] }, []],
    [api.commands, {}, ['onCommand']],
    [api.action, {}, ['onClicked']],
    [api.omnibox, {}, ['onInputEntered']],
  ]) {
    if (!space) continue;
    for (const k in functions) put(space, k, call(functions[k]));
    for (const k of events) put(space, k, event(k));
  }
  if (api.bookmarks) for (const k of ['onCreated', 'onRemoved']) put(api.bookmarks, k, event('bookmarks.' + k));
  if (menus) { for (const k in menus) put(api.contextMenus, k, menus[k]); put(api.contextMenus, 'onClicked', event('onMenu')); }
  if (api.search) put(api.search, 'query', call((o) => ask('search', { text: o.text, here: (o.disposition ?? 'CURRENT_TAB') === 'CURRENT_TAB' })));
  if (api.identity) put(api.identity, 'launchWebAuthFlow', call((o) => ask('login', { url: String(o.url) })));
  // Chromium keeps the state of the button, and we have to show it.
  const also = (space, name, tell) => {
    const real = space?.[name]?.bind(space);
    if (real) put(space, name, (...a) => { const t = tell(a[0] ?? {}); if (t) ask('face', t).catch(() => {}); return real(...a); });
  };
  also(api.action, 'setPopup', (o) => ({ tab: o.tabId, popup: o.popup ? new URL(o.popup, api.runtime.getURL('/')).href : '' }));
  also(api.action, 'setBadgeText', (o) => ({ tab: o.tabId, badge: String(o.text ?? '') }));
  also(api.sidePanel, 'setPanelBehavior', (o) => o.openPanelOnActionClick === undefined ? null : { side: o.openPanelOnActionClick });
  if (api.sidePanel) put(api.sidePanel, 'open', call(async (o) => {
    const { path } = await api.sidePanel.getOptions(o?.tabId ? { tabId: o.tabId } : {});
    return ask('side', { url: path && new URL(path, api.runtime.getURL('/')).href });
  }));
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
