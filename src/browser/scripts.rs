// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/scripts.rs
// Description: Injected JavaScript. Everything that talks to Rust runs in the
//              isolated `norva` world, which page scripts cannot see or call.
// ============================================================================

/// Name of both the isolated world and its message handler.
pub const WORLD: &str = "norva";

/// Drives `norva://` pages, which have no scripts of their own.
pub const BRIDGE: &str = r#"
(() => {
  if (location.protocol !== 'norva:') return;
  const post = m => window.webkit.messageHandlers.norva.postMessage(JSON.stringify(m));
  document.addEventListener('click', e => {
    const el = e.target.closest('[data-a]');
    if (!el || el.tagName === 'FORM' || !e.isTrusted) return;
    e.preventDefault();
    post({ ...el.dataset });
  });
  document.addEventListener('submit', e => {
    e.preventDefault();
    if (e.isTrusted) post({ ...Object.fromEntries(new FormData(e.target)), ...e.target.dataset });
  });
  document.addEventListener('change', e => {
    const el = e.target.closest('[data-change]');
    if (el && e.isTrusted)
      post({ a: el.dataset.change, key: el.name, value: el.type === 'checkbox' ? String(el.checked) : el.value });
  });
  document.addEventListener('input', e => {
    if (!e.target.matches('[data-filter]')) return;
    const q = e.target.value.toLowerCase();
    document.querySelectorAll('[data-row]').forEach(r => r.hidden = !r.textContent.toLowerCase().includes(q));
  });
  const first = document.querySelector('.search input');
  if (first) first.focus();
})();
"#;

/// Offers to save a password when the user submits a login form.
pub const LOGIN_WATCHER: &str = r#"
(() => {
  if (location.protocol !== 'https:' && location.hostname !== 'localhost' && location.hostname !== '127.0.0.1') return;
  document.addEventListener('submit', e => {
    if (!e.isTrusted || !(e.target instanceof HTMLFormElement)) return;
    const fields = [...e.target.elements];
    const at = fields.findIndex(f => f.type === 'password' && f.value);
    if (at < 0) return;
    const user = fields.slice(0, at).reverse().find(f => ['text', 'email', 'tel'].includes(f.type) && f.value);
    window.webkit.messageHandlers.norva.postMessage(JSON.stringify(
      { a: 'login', username: user ? user.value : '', password: fields[at].value }));
  }, true);
})();
"#;

/// Reports elements that point at blocked third parties, for the shield count.
/// (The blocking itself is done natively by WebKit's content filter.)
pub fn block_counter(domains: &[&str]) -> String {
    let list = serde_json::to_string(domains).unwrap_or_else(|_| "[]".into());
    format!(
        r#"(() => {{
  if (!location.protocol.startsWith('http')) return;
  const list = new Set({list});
  const seen = new Set();
  let timer = 0;
  const blocked = h => {{
    if (h === location.hostname) return false;
    for (let p = h; p.includes('.'); p = p.slice(p.indexOf('.') + 1))
      if (list.has(p)) return !(location.hostname === p || location.hostname.endsWith('.' + p));
    return false;
  }};
  const scan = () => {{
    timer = 0;
    const fresh = [];
    document.querySelectorAll('script[src],img[src],iframe[src]').forEach(el => {{
      if (seen.has(el.src) || seen.size >= 200) return;
      let host;
      try {{ host = new URL(el.src, location.href).hostname; }} catch {{ return; }}
      if (blocked(host)) {{ seen.add(el.src); fresh.push(host); }}
    }});
    if (fresh.length) window.webkit.messageHandlers.norva.postMessage(JSON.stringify({{ a: 'blocked', hosts: fresh }}));
  }};
  const later = () => {{ if (!timer) timer = setTimeout(scan, 500); }};
  new MutationObserver(later).observe(document, {{ childList: true, subtree: true }});
  addEventListener('load', later);
}})();"#
    )
}

/// Runs in the page's own world: perturbs canvas read-back with a per-session
/// seed (without altering the visible canvas) and sends Global Privacy Control.
pub fn fingerprint_guard(seed: u32) -> String {
    format!(
        r#"(() => {{
  try {{
    Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', {{ get: () => true, configurable: true }});
    const seed = {seed};
    const read = CanvasRenderingContext2D.prototype.getImageData;
    const noise = data => {{
      for (let i = 0; i < data.length; i += 4)
        if ((Math.imul(i ^ seed, 2654435761) >>> 28) === 0) data[i] ^= 1;
    }};
    CanvasRenderingContext2D.prototype.getImageData = function (...args) {{
      const image = read.apply(this, args);
      noise(image.data);
      return image;
    }};
    const noisyCopy = canvas => {{
      const {{ width, height }} = canvas;
      if (!width || !height || width * height > 4e6) return canvas;
      const copy = document.createElement('canvas');
      copy.width = width; copy.height = height;
      const ctx = copy.getContext('2d');
      ctx.drawImage(canvas, 0, 0);
      const image = read.call(ctx, 0, 0, width, height);
      noise(image.data);
      ctx.putImageData(image, 0, 0);
      return copy;
    }};
    for (const name of ['toDataURL', 'toBlob']) {{
      const original = HTMLCanvasElement.prototype[name];
      HTMLCanvasElement.prototype[name] = function (...args) {{ return original.apply(noisyCopy(this), args); }};
    }}
  }} catch {{}}
}})();"#
    )
}

/// Replaces the page with just its article. Builds with DOM calls only and
/// drops every attribute that could execute.
pub const READER: &str = r#"
(() => {
  const score = el => [...el.querySelectorAll('p')].reduce((n, p) => n + p.textContent.length, 0);
  const candidates = [...document.querySelectorAll('article, main, [role=main]')];
  const source = candidates.sort((a, b) => score(b) - score(a))[0] || document.body;
  const article = source.cloneNode(true);
  article.querySelectorAll('script,style,link,noscript,iframe,frame,object,embed,form,button,input,select,textarea,nav,aside,footer,svg,video,audio')
    .forEach(n => n.remove());
  for (const el of [article, ...article.querySelectorAll('*')]) {
    for (const attr of [...el.attributes]) {
      const keep = (attr.name === 'href' || attr.name === 'src') && /^https?:/i.test(el[attr.name] || '')
        || attr.name === 'alt';
      if (!keep) el.removeAttribute(attr.name);
    }
  }
  const heading = document.createElement('h1');
  heading.textContent = document.title;
  const style = document.createElement('style');
  style.textContent = 'html{background:#16171c;color:#e4e4ea}body{max-width:700px;margin:48px auto;padding:0 24px;font:19px/1.75 Georgia,serif}'
    + 'h1,h2,h3{font-family:system-ui,sans-serif;line-height:1.25}a{color:#a5a6ff}img{max-width:100%;height:auto}pre{overflow:auto}'
    + '@media (prefers-color-scheme:light){html{background:#fbfaf7;color:#222}a{color:#4338ca}}';
  const body = document.createElement('body');
  body.append(heading, article);
  document.head.replaceChildren(style);
  document.body.replaceWith(body);
})();
"#;

/// Fills the login form. Values are JSON-encoded, so they are inert data.
pub fn fill_login(host: &str, username: &str, password: &str) -> String {
    let args = serde_json::json!([host, username, password]);
    format!(
        r#"(([host, user, pass]) => {{
  if (location.hostname !== host) return;
  const set = (el, v) => {{
    el.focus();
    el.value = v;
    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  }};
  const visible = el => el.offsetParent !== null && !el.disabled && !el.readOnly;
  const password = [...document.querySelectorAll('input[type=password]')].find(visible);
  const scope = password?.form || document;
  const users = [...scope.querySelectorAll('input[type=email],input[type=text],input[autocomplete=username]')].filter(visible);
  const before = password ? users.filter(u => u.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING) : users;
  if (before.length && user) set(before[before.length - 1], user);
  if (password) set(password, pass);
}})({args});"#
    )
}
