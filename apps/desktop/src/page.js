// Runs in every page before its own scripts, inside a closure that pages cannot reach.
(function (send) {
  "use strict";
  const top = self === self.top;
  const seen = new Set();
  let classes = [], ids = [], timer = 0, forms = false;
  const say = (m) => send(JSON.stringify(m));
  const flush = () => {
    timer = 0;
    if (classes.length || ids.length) say({ op: "names", classes, ids });
    classes = []; ids = [];
  };
  const visible = (e) => e.offsetParent !== null && !e.disabled && !e.readOnly;
  const password = () => [...document.querySelectorAll("input[type=password]")].find(visible);
  const user = (p) => {
    const all = [...(p.form ?? document).querySelectorAll("input")];
    const before = all.slice(0, all.indexOf(p)).filter((e) => ["text", "email", "tel", ""].includes(e.type) && visible(e));
    return before.find((e) => /username|email/.test(e.autocomplete)) ?? before.at(-1);
  };
  const look = (e) => {
    for (const c of e.classList) if (!seen.has("." + c)) { seen.add("." + c); classes.push(c); }
    if (e.id && !seen.has("#" + e.id)) { seen.add("#" + e.id); ids.push(e.id); }
  };
  const scan = (root) => {
    if (root.nodeType !== 1) return;
    look(root);
    for (const e of root.querySelectorAll("[class],[id]")) look(e);
    if ((classes.length || ids.length) && !timer) timer = setTimeout(flush, 50);
    if (top && !forms && password()) { forms = true; say({ op: "form" }); }
  };
  new MutationObserver((list) => {
    for (const m of list) {
      if (m.type === "attributes") scan(m.target);
      else m.addedNodes.forEach(scan);
    }
  }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "id", "type"] });

  if (!top) return;
  const keep = () => {
    const p = password();
    if (p?.value) say({ op: "login", user: user(p)?.value ?? "", password: p.value });
  };
  addEventListener("submit", keep, true);
  addEventListener("click", (e) => { if (e.isTrusted && e.target.closest?.("button,input[type=submit],[role=button]")) keep(); }, true);
  addEventListener("keydown", (e) => { if (e.isTrusted && e.key === "Enter" && e.target.type === "password") keep(); }, true);
})
