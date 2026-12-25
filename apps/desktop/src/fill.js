(user, password) => {
  const visible = (e) => e.offsetParent !== null && !e.disabled && !e.readOnly;
  const p = [...document.querySelectorAll("input[type=password]")].find(visible);
  if (!p) return;
  const all = [...(p.form ?? document).querySelectorAll("input")];
  const u = all.slice(0, all.indexOf(p)).filter((e) => ["text", "email", "tel"].includes(e.type) && visible(e)).at(-1);
  const put = (e, value) => {
    // Frameworks replace `value` on the element itself; the prototype's setter still works.
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(e, value);
    e.dispatchEvent(new Event("input", { bubbles: true }));
    e.dispatchEvent(new Event("change", { bubbles: true }));
  };
  if (u && !u.value) put(u, user);
  put(p, password);
}