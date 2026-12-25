// Wraps one extension. Rust fills in SPEC and the scripts; see extension.rs.
(() => {
  "use strict";
  const spec = /*SPEC*/;
  /*TRANSPORT*/
  if (self !== top) return;
  const fits = (list) => list.some((r) => new RegExp(r).test(location.href));
  const active = spec.scripts.map((s) => fits(s.matches) && !fits(s.exclude));
  if (!active.includes(true)) return;

  const waiting = new Map();
  const commands = new Map();
  let last = 0;
  const post = (op, args) => { if (send) send(JSON.stringify({ ...args, id: ++last, op })); return last; };
  const call = (op, args) => new Promise((resolve, reject) => {
    if (!send) return reject(new Error("この環境では使えません"));
    waiting.set(post(op, args), { resolve, reject });
  });
  receive = (text) => {
    const m = JSON.parse(text);
    if (m.command !== undefined) return commands.get(m.command)?.();
    const w = waiting.get(m.id);
    waiting.delete(m.id);
    if (m.error !== undefined) w?.reject(new Error(m.error)); else w?.resolve(m.ok ?? undefined);
  };
  const shizuku = Object.freeze({
    storage: Object.freeze({
      get: (key) => call("storageGet", { key: String(key) }),
      set: (key, value) => call("storageSet", { key: String(key), value: value ?? null }),
      remove: (key) => call("storageSet", { key: String(key), value: null }),
    }),
    onCommand: (id, run) => { commands.set(String(id), run); },
    openTab: (url) => call("openTab", { url: String(new URL(url, location.href)) }),
    copy: (text) => call("copy", { text: String(text) }),
    notify: (text) => call("notify", { text: String(text) }),
  });

  const hello = () => post("hello", {});
  hello();
  // A page that comes back from the history keeps running where it was.
  addEventListener("pageshow", (e) => { if (e.persisted) hello(); });

  const code = [/*CODE*/];
  spec.scripts.forEach((s, i) => {
    if (!active[i]) return;
    for (const css of s.css) {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(css);
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    }
    const run = () => {
      for (const f of code[i]) {
        try { f.call(undefined, shizuku); } catch (e) { console.error(`[${spec.name}]`, e); }
      }
    };
    if (s.start || document.readyState !== "loading") run();
    else document.addEventListener("DOMContentLoaded", run, { once: true });
  });
})();
