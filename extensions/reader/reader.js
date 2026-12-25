let view = null;

const article = () => {
  const weight = (el) => [...el.querySelectorAll("p")].reduce((n, p) => n + p.textContent.trim().length, 0);
  const all = [...document.querySelectorAll("article, main, [role=main], section, div")];
  const total = weight(document.body);
  // The smallest block that still holds most of the text.
  return all.filter((el) => weight(el) > Math.max(200, total * 0.6))
    .sort((a, b) => a.getElementsByTagName("*").length - b.getElementsByTagName("*").length)[0];
};

shizuku.onCommand("read", () => {
  if (view) { view.remove(); view = null; return; }
  const found = article();
  if (!found) return void shizuku.notify("本文が見つかりませんでした");
  view = document.createElement("div");
  const root = view.attachShadow({ mode: "closed" });
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`
    :host { position: fixed; inset: 0; z-index: 2147483647; overflow: auto; background: #fbf8f1; color: #24211c; }
    main { max-width: 38em; margin: 0 auto; padding: 80px 24px 160px; font: 19px/1.95 system-ui, sans-serif; }
    h1 { font-size: 1.6em; line-height: 1.4; }
    img { max-width: 100%; height: auto; }
    a { color: #1a5fb4; }
  `);
  root.adoptedStyleSheets = [sheet];
  const main = document.createElement("main");
  const title = document.createElement("h1");
  title.textContent = document.title;
  main.append(title);
  for (const el of found.querySelectorAll("p, h2, h3, ul, ol, pre, blockquote, img")) {
    if (el.parentElement.closest("p, ul, ol, pre, blockquote")) continue;
    const copy = el.cloneNode(true);
    for (const c of [copy, ...copy.querySelectorAll("*")]) { c.removeAttribute("style"); c.removeAttribute("class"); }
    main.append(copy);
  }
  root.append(main);
  document.documentElement.append(view);
});
