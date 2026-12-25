const sheet = new CSSStyleSheet();
sheet.replaceSync(`
  html { filter: invert(0.92) hue-rotate(180deg); background: #fff !important; }
  img, video, canvas, iframe, [style*="background-image"] { filter: invert(1) hue-rotate(180deg); }
`);
let on = false;
const show = () => {
  const others = document.adoptedStyleSheets.filter((s) => s !== sheet);
  document.adoptedStyleSheets = on ? [...others, sheet] : others;
};
// Pages that are dark already stay as they are.
const bright = () => {
  for (const el of [document.body, document.documentElement]) {
    const [r, g, b, a = 1] = (getComputedStyle(el).backgroundColor.match(/[\d.]+/g) ?? []).map(Number);
    if (a > 0.5) return r * 0.3 + g * 0.6 + b * 0.1 > 110;
  }
  return true;
};
const key = `off:${location.host}`;
shizuku.storage.get(key).then((off) => { on = !off && bright(); show(); });
shizuku.onCommand("toggle", () => {
  on = !on;
  show();
  shizuku.storage.set(key, on ? null : true);
});
