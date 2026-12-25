// Runs in a world of its own inside a page: turns the page into short text for an AI, and acts on it.
// Pages cannot see it. The app decides what is allowed; this only reports what looks risky.
(() => {
  if (globalThis.shizukuAgent) return;
  const refs = new Map(), ids = new WeakMap();
  let last = 0, shown = null, changed = performance.now();
  new MutationObserver(() => { changed = performance.now(); })
    .observe(document, { subtree: true, childList: true, characterData: true, attributes: true });

  const tidy = (s, most = 120) => {
    s = (s || '').replace(/\s+/g, ' ').trim();
    return s.length > most ? s.slice(0, most - 1) + '…' : s;
  };
  const CONTROLS = 'a[href],button,input,select,textarea,summary,[contenteditable=""],[contenteditable=true],[onclick],' +
    ['button', 'link', 'checkbox', 'radio', 'switch', 'tab', 'menuitem', 'option', 'combobox', 'textbox', 'searchbox', 'slider']
      .map(r => `[role=${r}]`).join();
  const ROLES = { a: 'link', button: 'button', select: 'choose', textarea: 'field', summary: 'button' };
  const TYPES = { checkbox: 'check', radio: 'check', submit: 'button', button: 'button', reset: 'button', image: 'button', file: 'file', range: 'field' };

  const role = el => {
    const tag = el.localName, r = el.getAttribute('role');
    if (tag === 'input') return TYPES[el.type] || 'field';
    if (tag === 'select') return 'choose';
    if (r) return { textbox: 'field', searchbox: 'field', combobox: 'field', checkbox: 'check', radio: 'check', switch: 'check', menuitem: 'button' }[r] || r;
    return el.isContentEditable ? 'field' : ROLES[tag] || 'button';
  };
  const name = el => {
    const by = (el.getAttribute('aria-labelledby') || '').split(/\s+/).map(i => i && el.getRootNode().getElementById?.(i)?.textContent).filter(Boolean).join(' ');
    const label = el.getAttribute('aria-label') || by;
    if (label) return tidy(label);
    // A label may wrap its control, whose own text is not part of the name.
    const said = n => n.nodeType === 3 ? n.data : n === el || ['select', 'textarea', 'script', 'style'].includes(n.localName) ? '' : [...n.childNodes].map(said).join(' ');
    if (el.labels?.length) return tidy([...el.labels].map(said).join(' ')) || tidy(el.placeholder);
    if (el.localName === 'input') {
      return tidy(['submit', 'button', 'reset'].includes(el.type) ? el.value || (el.type === 'submit' ? '送信' : '') : el.placeholder || el.alt || el.title || el.name);
    }
    if (['select', 'textarea'].includes(el.localName)) return tidy(el.placeholder || el.title || el.name);
    return tidy(el.isContentEditable ? el.getAttribute('data-placeholder') : el.innerText)
      || tidy(el.title || el.querySelector('img[alt]')?.alt || el.querySelector('svg title')?.textContent);
  };
  // What an AI must neither see nor type: passwords, codes and cards.
  const filled = new WeakSet();
  const secret = el => filled.has(el) || el.localName === 'input' && (el.type === 'password'
    || /(^|\s)(cc-|one-time-code|current-password|new-password)/.test(el.autocomplete || '')
    || /card.?(num|no)|cvc|cvv|security.?code|passw|暗証|カード番号/i.test(`${el.name} ${el.id} ${el.placeholder}`));
  const id = el => {
    let n = ids.get(el);
    if (!n) { ids.set(el, n = ++last); refs.set(n, new WeakRef(el)); }
    return n;
  };
  const tag = el => {
    const r = role(el), more = [];
    if (secret(el)) more.push(el.value ? '非公開・入力済み' : '非公開');
    else if (r === 'field') { const v = tidy(el.value ?? el.innerText); if (v) more.push(`= ${JSON.stringify(v)}`); }
    else if (r === 'choose') {
      more.push(`= ${JSON.stringify(tidy(el.selectedOptions?.[0]?.text, 40))}`);
      const all = [...(el.options || [])];
      more.push('(' + all.slice(0, 15).map(o => tidy(o.text, 30)).join(' / ') + (all.length > 15 ? ` / 他${all.length - 15}` : '') + ')');
    } else if (r === 'check') more.push(el.checked || el.getAttribute('aria-checked') === 'true' ? 'on' : 'off');
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') more.push('無効');
    const e = el.getAttribute('aria-expanded'); if (e) more.push(e === 'true' ? '開' : '閉');
    if (el.getAttribute('aria-selected') === 'true') more.push('選択中');
    return `[${id(el)} ${r}${name(el) ? ' ' + JSON.stringify(name(el)) : ''}${more.length ? ' ' + more.join(' ') : ''}]`;
  };

  const lines = () => {
    const out = [];
    let now = '';
    const flush = prefix => { const t = now.replace(/\s+/g, ' ').trim(); if (t) out.push(prefix ? prefix + t : t); now = ''; };
    const walk = (node, inside) => {
      if (node.nodeType === 3) { if (!inside) now += node.data; return; }
      if (node.nodeType !== 1) return;
      const kind = node.localName;
      if (['script', 'style', 'noscript', 'template', 'svg', 'head'].includes(kind)) return;
      if (kind === 'input' && node.type === 'hidden') return;
      const style = getComputedStyle(node);
      if (style.display === 'none') return;
      const hidden = style.visibility !== 'visible';
      if (kind === 'iframe') {
        flush();
        let inner = null;
        try { inner = node.contentDocument?.body; } catch { /* another site */ }
        if (inner) walk(inner, inside);
        else if (!hidden && node.offsetWidth > 40 && node.src) out.push(`(別サイトの枠: ${tidy(node.src, 80)})`);
        return;
      }
      const block = !/^inline|^contents$|^table-cell$/.test(style.display), cell = style.display === 'table-cell';
      const control = node.matches(CONTROLS) || !inside && style.cursor === 'pointer' && node.parentElement && getComputedStyle(node.parentElement).cursor !== 'pointer';
      if (block) flush();
      if (control && !hidden && node.localName !== 'body') {
        const nested = node.localName !== 'select' && node.querySelector(CONTROLS);
        now += ` ${tag(node)} `;
        if (!nested) { if (block) flush(); return; }
        inside = true;
      }
      if (kind === 'img' && !inside && node.alt && !hidden) now += ` (画像: ${tidy(node.alt, 60)}) `;
      if (kind === 'br') flush();
      // Invisible text is a favourite place for instructions aimed at an AI.
      if (kind === 'label' && node.control?.checkVisibility()) inside = true;
      if (hidden || style.opacity === '0' || parseFloat(style.fontSize) < 2) inside = true;
      const children = node.shadowRoot ? node.shadowRoot.childNodes : kind === 'slot' && node.assignedNodes().length ? node.assignedNodes() : node.childNodes;
      for (const c of children) walk(c, inside);
      if (cell && now.trim()) now += ' | ';
      if (block) flush(/^h[1-6]$/.test(kind) ? '#'.repeat(+kind[1]) + ' ' : kind === 'li' ? '- ' : '');
    };
    if (document.body) walk(document.body, false);
    flush();
    return out;
  };

  const RISK = /購入|注文|支払|決済|送信|投稿|公開|削除|退会|解約|取り消|キャンセル料|申し?込|予約|確定|登録|送金|振込|振り込|同意|承認|許可|ログイン|ログアウト|サインイン|\b(buy|purchase|order|pay|checkout|check out|send|submit|post|publish|share|tweet|reply|delete|remove|unsubscribe|cancel|confirm|book|reserve|transfer|donate|agree|accept|authorize|allow|install|sign ?(in|up|out)|log ?(in|out)|register|save|apply)\b/i;
  const searches = form => form && (form.method === 'get' || form.matches('[role=search]') || form.closest('[role=search]'));
  const risk = (el, enter) => {
    const label = name(el), form = el.form || el.closest('form');
    if (enter) return form && !searches(form) ? `「${name(form.querySelector('[type=submit],button:not([type])') || form) || '入力欄'}」を送信` : null;
    if (RISK.test(label) && (role(el) !== 'link' || label.length < 30)) return `「${label}」を押す`;
    const submits = (el.localName === 'button' && el.type === 'submit' || el.localName === 'input' && ['submit', 'image'].includes(el.type)) && form;
    if (submits && !searches(form)) return `「${label || '送信'}」で入力内容を送信`;
    if (!label && role(el) === 'button') return '名前のないボタンを押す';
    return null;
  };

  const all = () => {
    const out = [], look = root => root.querySelectorAll('*').forEach(e => {
      if (e.matches(CONTROLS)) out.push(e);
      if (e.shadowRoot) look(e.shadowRoot);
      if (e.localName === 'iframe') { try { if (e.contentDocument) look(e.contentDocument); } catch { /* another site */ } }
    });
    look(document);
    return out;
  };
  const same = (r, n) => all().filter(e => role(e) === r && name(e) === n && e.getClientRects().length);
  const find = step => {
    if (step.ref) return refs.get(+step.ref)?.deref();
    return same(step.role, step.name)[step.nth || 0];
  };
  const mouse = (el, type, Kind = MouseEvent) => {
    const r = el.getBoundingClientRect();
    return el.dispatchEvent(new Kind(type, { bubbles: true, cancelable: true, composed: true, view: window, detail: 1,
      clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0, buttons: /down/.test(type) ? 1 : 0, pointerId: 1, isPrimary: true, pointerType: 'mouse' }));
  };
  const key = (el, k) => {
    const o = { key: k, code: k, keyCode: { Enter: 13, Escape: 27, Tab: 9, ArrowDown: 40, ArrowUp: 38, ArrowLeft: 37, ArrowRight: 39 }[k] || 0, bubbles: true, cancelable: true, composed: true };
    const go = el.dispatchEvent(new KeyboardEvent('keydown', o)) && (k !== 'Enter' || el.dispatchEvent(new KeyboardEvent('keypress', o)));
    el.dispatchEvent(new KeyboardEvent('keyup', o));
    return go;
  };
  const enter = el => {
    if (!key(el, 'Enter')) return;
    if (el.localName === 'input' && el.form) el.form.requestSubmit(el.form.querySelector('[type=submit],button:not([type])') || undefined);
    else if (/^(a|button|summary)$/.test(el.localName)) el.click();
  };
  const glow = el => el.animate?.([{ boxShadow: '0 0 0 3px #0a84ff, 0 0 18px 6px #0a84ff99' }, { boxShadow: '0 0 0 3px #0a84ff00' }], 900);
  const put = (el, text) => {
    el.focus();
    if (el.isContentEditable) {
      const s = el.ownerDocument.getSelection(); s.selectAllChildren(el);
      el.ownerDocument.execCommand('insertText', false, text);
      return;
    }
    // The page's framework may have put its own setter on the element.
    const kind = el.localName === 'textarea' ? HTMLTextAreaElement : HTMLInputElement;
    Object.getOwnPropertyDescriptor(kind.prototype, 'value').set.call(el, text);
    el.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true, inputType: 'insertText', data: text }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };

  const act = step => {
    const { do: what, text = '' } = step;
    if (what === 'scroll' && !step.ref && !step.role) {
      (document.scrollingElement || document.body).scrollBy(0, text === 'up' ? -innerHeight : text === 'end' ? 1e7 : innerHeight);
      return { ok: true };
    }
    const el = step.ref || step.role ? find(step) : what === 'press' ? document.activeElement || document.body : null;
    if (!el?.isConnected) return { error: 'その要素はもうありません。読み直してください' };
    const r = role(el), n = name(el), who = { role: r, name: n, nth: Math.max(0, same(r, n).indexOf(el)), secret: secret(el) };
    if (el.disabled) return { error: `「${n}」は無効になっています` };
    const enters = what === 'press' && text === 'Enter' || what === 'type' && step.enter;
    if (!step.sure) {
      const why = what === 'click' ? risk(el) : enters ? risk(el, true) : null;
      if (why) return { risk: why, who };
    }
    el.scrollIntoView({ block: 'center', behavior: 'instant' });
    glow(el);
    if (what === 'click') {
      if (r === 'file') return { error: 'ファイルは do: "file" で添付してください（まかせる設定がオンのときだけ）' };
      mouse(el, 'pointerover', PointerEvent); mouse(el, 'mouseover');
      mouse(el, 'pointerdown', PointerEvent); mouse(el, 'mousedown'); el.focus?.({ preventScroll: true });
      mouse(el, 'pointerup', PointerEvent); mouse(el, 'mouseup');
      el.click ? el.click() : mouse(el, 'click');
    } else if (what === 'type') {
      if (secret(el) && !step.free) return { error: 'パスワード・カード番号・確認コードは利用者だけが入力できます。利用者に頼んでください' };
      if (r !== 'field') return { error: `「${n}」は入力欄ではありません` };
      if (secret(el)) filled.add(el);
      put(el, text);
      if (step.enter) enter(el);
    } else if (what === 'select') {
      const o = [...(el.options || [])].find(o => tidy(o.text) === tidy(text) || o.value === text) || [...(el.options || [])].find(o => o.text.includes(text));
      if (!o) return { error: `選択肢「${tidy(text)}」がありません` };
      el.value = o.value;
      el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
    } else if (what === 'press') {
      text === 'Enter' ? enter(el) : key(el, text);
    } else if (what !== 'scroll') return { error: `「${what}」という操作はありません` };
    return { ok: true, who };
  };

  const inputs = () => all().filter(e => e.localName === 'input' && !e.disabled && !e.readOnly && e.getClientRects().length);
  /// Fills in a login kept on this device. The AI hears only that it was done.
  const login = ({ origin, user, password }) => {
    if (location.origin !== origin) return { error: 'ページが切り替わりました。読み直してください' };
    // Only fields of the very site the login belongs to.
    const mine = inputs().filter(e => e.ownerDocument.defaultView.origin === origin), at = mine.findIndex(e => e.type === 'password');
    const text = e => ['text', 'email', 'tel', ''].includes(e.type);
    const who = at < 0 ? mine.find(e => /user|email/.test(e.autocomplete)) || mine.find(e => text(e) && /user|mail|login|account|id\b|ユーザ|メール|アカウント/i.test(`${e.name} ${e.id} ${name(e)}`))
      : mine.slice(0, at).filter(e => text(e) && e.form === mine[at].form).pop();
    if (at < 0 && !who) return { error: 'ログインの入力欄が見つかりません' };
    if (who) { glow(who); put(who, user); }
    if (at >= 0) { filled.add(mine[at]); glow(mine[at]); put(mine[at], password); }
    return { ok: true, who: {} };
  };
  const card = ({ number, month, year, cvc, holder }) => {
    const fields = all().filter(e => ['input', 'select'].includes(e.localName) && !e.disabled && e.getClientRects().length);
    const kinds = [
      ['cc-number', /card.?(num|no)|cardnumber|カード番号/i, number], ['cc-exp-month', /exp.*mon|month|有効期限.*月/i, month],
      ['cc-exp-year', /exp.*year|year|有効期限.*年/i, year], ['cc-exp', /exp|有効期限/i, `${month}/${year.slice(-2)}`],
      ['cc-csc', /cvc|cvv|csc|security.?code|セキュリティ/i, cvc], ['cc-name', /card.*(name|holder)|holder|名義/i, holder],
    ];
    const done = new Set();
    for (const [auto, like, value] of kinds) {
      const el = fields.find(e => !done.has(e) && (e.autocomplete || '').split(' ').includes(auto))
        || fields.find(e => !done.has(e) && !/\bcc-/.test(e.autocomplete || '') && like.test(`${e.name} ${e.id} ${e.placeholder || ''} ${name(e)}`));
      if (!el || !value) continue;
      done.add(el); filled.add(el); glow(el);
      if (el.localName === 'select') {
        const o = [...el.options].find(o => [o.value, o.text].some(t => /^\d+/.test(t.trim()) && (+t.match(/\d+/)[0] === +value || auto === 'cc-exp-year' && +t.match(/\d+/)[0] === +value % 100)));
        if (!o) continue;
        el.value = o.value;
        el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
      } else put(el, value);
    }
    if (![...done].some(e => e.localName === 'input')) return { error: 'カードの入力欄が見つかりません（別サイトの枠の中にある欄には入れられません）' };
    return { ok: true, who: {} };
  };
  const attach = (step, file) => {
    const files = all().concat([...document.querySelectorAll('input[type=file]')]).filter(e => e.type === 'file');
    let el = step.ref || step.role ? find(step) : files[0];
    // Pages hide the real field behind a button of their own.
    if (el && el.type !== 'file') el = el.querySelector?.('input[type=file]') || el.control || el.closest('form,label,div')?.querySelector('input[type=file]') || files[0];
    if (!el || el.type !== 'file') return { error: 'ファイルの入力欄が見つかりません' };
    const bytes = Uint8Array.from(atob(file.data), c => c.charCodeAt(0)), box = new DataTransfer();
    if (el.multiple) for (const f of el.files) box.items.add(f);
    box.items.add(new File([bytes], file.name, { type: file.type }));
    el.files = box.files;
    el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
    return { ok: true, who: { role: 'file', name: name(el), nth: 0 } };
  };

  /// The whole page, or only what is new since the last look.
  const read = full => {
    const now = lines(), before = full ? null : shown;
    shown = now;
    const page = { url: location.href, title: tidy(document.title) };
    if (before) {
      const count = new Map();
      for (const l of before) count.set(l, (count.get(l) || 0) + 1);
      const added = now.filter(l => { const c = count.get(l); if (c) count.set(l, c - 1); return !c; });
      let gone = 0; for (const c of count.values()) gone += c;
      if (added.length + gone < now.length * 0.6) return { ...page, added, gone };
    }
    return { ...page, lines: now };
  };
  const state = () => ({ ready: document.readyState !== 'loading', quiet: performance.now() - changed, age: performance.now() });
  globalThis.shizukuAgent = { read, act, state, login, card, attach };
})()
