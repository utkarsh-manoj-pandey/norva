<p align="center">
  <img src="assets/norva-banner.png" alt="NORVA Browser Banner" width="100%" />
</p>

<p align="center">
  <img src="assets/norva-logo.svg" alt="NORVA Logo" width="120" height="120" />
</p>

<h1 align="center">NORVA</h1>

<p align="center">
  <strong>Native Open-source Rust-based Virtual Access</strong><br>
  <em>Lightweight • Privacy-First • Native GTK-3 + WebKitGTK • Multi-Vault SQLite Browser</em>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Language-Rust_2024-orange.svg" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/UI-GTK--3-slate.svg" alt="GTK-3" />
  <img src="https://img.shields.io/badge/Engine-WebKitGTK-blue.svg" alt="WebKitGTK" />
  <img src="https://img.shields.io/badge/Databases-7_Isolated_Vaults-purple.svg" alt="7 Isolated Vaults" />
</p>

**NORVA** is a fast, lightweight privacy web browser written in **Rust (2024 Edition)** directly on **GTK-3** and **WebKitGTK**. It ships with zero telemetry, 7 isolated SQLite databases, sandboxed WebKit processes, an encrypted local password vault, HTTPS-only upgrades, zero-trust device permissions, and a native content blocker supporting updatable EasyList/EasyPrivacy/hosts filter lists alongside custom domain rules.

---

## Architecture & Technology Stack

| Layer | Technology | Details |
| :--- | :--- | :--- |
| **Core** | **Rust 2024 Edition** | Native binary (`norva`), LTO + strip + `panic = "abort"` release profile. |
| **Browser Chrome** | **GTK-3 (`gtk 0.18`)** | Title-bar tab strip (or vertical tabs sidebar), dark/light/system themes, embedded Cairo-rendered SVG icons, popovers, command switcher. |
| **Web Engine** | **WebKitGTK (`webkit2gtk 2.0.2`, `v2_40`)** | Sandboxed web processes, ITP enabled, third-party cookies blocked, TLS errors fail closed, DNS prefetching disabled, isolated `norva` script world for internal pages & login prompts. |
| **Content Blocking** | **`WebKitUserContentFilterStore` + `soup3`** | Compiled binary rule stores cached on disk with a deterministic FNV-1a manifest (`manifest.json`), chunked under 40,000 rules per filter with shared budgeted `@@` exception tails, selective `#@#` cosmetic exemptions, and a hardened HTTPS filter updater respecting your configured proxy. |
| **Storage** | **SQLite (`rusqlite 0.40.2`)** | **7 separate SQLite files** (`WAL`, `temp_store = MEMORY`, 2 MB cache, `busy_timeout = 5000`; `secure_delete = ON` on `passwords.db`), swapped to `:memory:` in `--secure` mode. |
| **Password Vault** | **Argon2id + XChaCha20-Poly1305** | `argon2` key derivation + per-field AEAD encryption bound to `domain\0username` AAD; secrets open only in native GTK dialogs. |

---

## Privacy Shields & Updatable Filter Lists (`norva://shields`)

NORVA compiles blocking rules natively inside WebKit's content-blocker engine so blocked requests are dropped before reaching the network:

- **Built-in baseline (works immediately offline)**: 99 high-confidence domains (46 ads, 40 trackers, 6 fingerprinters, 7 cryptominers), 10 ad-network cosmetic selectors, and 28 tracking query parameters (`fbclid`, `gclid`, `gbraid`, `wbraid`, `utm_*`, `msclkid`, `twclid`, `ttclid`, etc.).
- **Preconfigured HTTPS subscriptions** (zero unprompted network traffic on startup — click **Update now** or enable daily auto-updates in `norva://shields`):
  - **EasyList** (`ad`, enabled)
  - **EasyPrivacy** (`tracker`, enabled)
  - **Peter Lowe's Ad & Tracking List** (`ad`, enabled)
  - **EasyList Cookie Notices** (`annoyance`, disabled by default)
- **Custom lists & local import**: Add any public `https://` subscription URL or import local `.txt` / `.list` files (up to 20 MB). Supports **ABP / EasyList / AdGuard** (including `@@` network/document allowlists and `#@#` cosmetic exceptions), **hosts** (`0.0.0.0` / `127.0.0.1`), and **plain domain** formats. Unsupported procedural syntax (`#+js`, `#?#`, `#@?#`, `#$#`, `#%#`, `:has-text`, mixed `if-domain`/`unless-domain`, non-ASCII regexes) is skipped cleanly so WebKit never rejects a bundle.
- **Custom domain rules & cross-chunk precedence**: Add explicit per-domain `block` (first- and third-party) or `allow` overrides from `norva://shields`. Every compiled filter chunk replicates shared budgeted `@@` list exceptions (compacting `$document` allowlists up to 500 domains per rule and capping shared list tails at 15,000 rules so chunks keep room for blocking rules), `custom_blocks`, `custom_allows`, and per-site `shields_off` overrides in strict order: `block rules < list @@ exceptions < custom_blocks < custom_allows < shields_off`. Cross-category `$document` exemptions apply across ads, trackers, annoyances, and cosmetic chunks, and `#@#` cosmetic exceptions apply selectively via `unless-domain` so unrelated hiding rules remain active.
- **Cached manifest fast startup**: Compiled chunk keys and a compact `DomainMatcher` snapshot are persisted in `manifest.json` (`0600`) keyed by a deterministic FNV-1a 128-bit fingerprint of active toggles, rules, and cached list file metadata. Launches that match the manifest load compiled WebKit binary blobs directly without re-parsing raw filter list text (and fall back cleanly to a full rebuild if any blob is missing or invalid). Stale compiled blobs are pruned only after a new batch compiles cleanly, and overlapping rebuilds are serialized with a generation counter.
- **Independent protection toggles** (all persisted in `privacy_shields.db`):
  - Ad blocking (ads, cryptominers, and `ad` lists)
  - Tracker protection (analytics, telemetry, fingerprinters, and `tracker` lists)
  - Cosmetic filtering (element hiding, `#@#` exemptions, and `annoyance` lists)
  - Tracking-parameter stripping (for omnibox navigation, link clicks, and middle/Ctrl+clicks)
  - Fingerprint defense (per-session canvas read-back noise + `navigator.globalPrivacyControl = true`)
  - Auto-update filter lists daily (opt-in, off by default; disabled in `--secure` mode)
- **Hardened updater**: Uses `soup3` with manual redirect handling (max 5 hops, refuses HTTPS→HTTP downgrades and local/private targets), `ETag` / `If-Modified-Since` conditional fetches, a 30-second timeout, a 20 MB streaming cap, atomic `0600` cache writes, HTML-escaped error reporting in `norva://shields`, and your configured proxy (`settings.db`).
- **Deduplicated block counter & private-window pop-up blocking**: An isolated-world `RESOURCE_WATCHER` reports unique subresource hostnames (no filter list is ever serialized into page JavaScript), and Rust classifies each host once per page against `DomainMatcher` using the same precedence as WebKit (`shields_off`/`custom_allows` > `custom_blocks` > `@@||page^$document` > third-party lists). Because WebKitGTK does not expose a per-request content-blocker hit callback, the counter reports unique blocked hosts observed in page elements rather than duplicate resource paths. Pop-up blocking (`connect_create`) uses the same matcher in both normal and private windows, skipping only database logging in private mode.

---

## Interface & Built-in Features

- **Tab Strip & Vertical Tabs**: Title-bar tabs with pinned tabs, drag reordering, audio mute buttons, idle background tab memory saver (configurable 5 min / 30 min / 2 h / off), and a toggleable vertical tabs sidebar (`Ctrl+Shift+E`).
- **Navigation Toolbar & Omnibox**: Back/Forward (right-click for tab history menu), Reload/Stop, centered Omnibox with host-name highlighting, local-only suggestions (open tabs, bookmarks, history — keystrokes never leave your machine), zoom badge, password fill button, bookmark star popover, Shields popover, Downloads popover, and main menu.
- **Bookmarks Bar & Manager**: Folders directly on the bar (`Ctrl+Shift+B`), Netscape HTML bookmark import/export (rejects `javascript:` and `file:` URLs).
- **Command & Tab Switcher (`Ctrl+Shift+A`)**: Fuzzy search across open tabs, recently closed tabs, and browser commands.
- **Site Information Popover**: TLS certificate status, per-site JavaScript toggle, per-site cookie & storage wipe, and shortcut to `norva://permissions`.
- **Page Tools**: Reader view (DOM-only, strips scripts and unsafe attributes), full-document PNG screenshot (`Ctrl+Shift+S`), MHTML save page (`Ctrl+S`), copy clean link (`Ctrl+Shift+C`), view source (`Ctrl+U`), DevTools (`F12` / `Ctrl+Shift+I`), Print (`Ctrl+P`), and Find in page (`Ctrl+F`).
- **Themes & Proxy**: Dark, Light, and System themes, plus SOCKS5/HTTP(S) proxy configuration (e.g. `socks5://127.0.0.1:9050` for Tor) in `norva://settings`.
- **Zero-Trust Permissions**: Camera, microphone, geolocation, and notification requests require HTTPS (or `localhost`) and explicit approval; site policies and request audit logs live in `norva://permissions`.
- **Private Windows & `--secure` Mode**: Private windows use an ephemeral WebKit context that discards cookies/storage on close. Launching with `--secure` / `-s` / `--incognito` also backs every SQLite database with `:memory:` and places temporary compiled filters in a `0700` runtime directory deleted on exit.

---

## 7 Isolated SQLite Vaults

Stored under `$XDG_DATA_HOME/norva/databases/` (directory locked to `0700`; WebKit cookies/site data live in `web_data/` and HTTP cache in `cache/`):

1. **`history.db`** — Visited URLs, titles, detected search queries, visit counts, and timestamps (`VACUUM` on clear).
2. **`permissions.db`** — Per-domain `Allow` / `Block` / `Ask` rules for camera, microphone, and location, plus request audit log.
3. **`privacy_shields.db`** — Blocked event logs (with lock-free atomic counters for ads, trackers, fingerprinters, cryptominers, and stripped params), `filter_lists`, `custom_shield_rules`, and `shield_settings`.
4. **`settings.db`** — Search engine catalog, bang shortcuts, and browser preferences (kept intact when history is cleared).
5. **`bookmarks.db`** — Bookmarks, folders, and visit counts (seeded with 8 starters: DuckDuckGo, GitHub, Wikipedia, Rust Lang, Hacker News, Tor Project, EFF Privacy, Brave Search).
6. **`downloads.db`** — Download transfer history, destinations, sizes, and final states.
7. **`passwords.db`** — Master-password-protected credentials encrypted with Argon2id + XChaCha20-Poly1305 (`PRAGMA secure_delete = ON`); accessed only via native GTK dialogs.

Internal pages (`norva://newtab`, `history`, `bookmarks`, `downloads`, `passwords`, `shields`, `permissions`, `settings`) carry no scripts and enforce `default-src 'none'; style-src 'unsafe-inline'`.

---

## Built-in Search Engines & Bangs

| Engine | Bang | URL Template |
| :--- | :--- | :--- |
| **DuckDuckGo** *(default)* | `!ddg` | `https://duckduckgo.com/?q={}` |
| **Google Search** | `!g` | `https://www.google.com/search?q={}` |
| **Microsoft Bing** | `!b` | `https://www.bing.com/search?q={}` |
| **Yahoo Search** | `!y` | `https://search.yahoo.com/search?p={}` |
| **Ahmia (.onion Search)** | `!ahmia` / `!onion` | `https://ahmia.fi/search/?q={}` |
| **Startpage** | `!sp` | `https://www.startpage.com/sp/search?query={}` |
| **Brave Search** | `!brave` | `https://search.brave.com/search?q={}` |
| **GitHub** | `!gh` | `https://github.com/search?q={}` |
| **Wikipedia** | `!w` | `https://en.wikipedia.org/wiki/Special:Search?search={}` |

Custom HTTPS search engines can be added from `norva://settings`.

---

## Building, Installing & Testing

### Prerequisites
- Linux with GTK-3 (`gtk+-3.0`), WebKitGTK 4.1 (`webkit2gtk-4.1`, `>= 2.40`), and `libsoup-3.0` development headers
- Rust toolchain with Edition 2024 support (`cargo`)

### Build, Run & Install
```bash
# Run in standard mode
cargo run

# Run in ephemeral secure mode (all SQLite DBs in :memory:)
cargo run -- --secure

# Open a URL or local file
cargo run -- https://duckduckgo.com

# Build release binary and install to ~/.local (bin, desktop entry, icon)
./install.sh

# Uninstall (leaves your profile data untouched)
./install.sh --uninstall
```

### Tests
```bash
cargo test --all-targets
```

Includes unit and integration tests for all 7 databases, query routing, bookmark HTML round-tripping, proxy/host validation, EasyList/hosts/`#@#` cosmetic parsing, WebKit rule constraints, multi-chunk (>40,000-rule) `@@` exception replication and precedence, tail budgeting, manifest cache round-tripping and invalidation, `norva://shields` error escaping, custom rule overrides, local list imports, theme CSS parsing, icon rendering, and live WebKitGTK multi-chunk content-filter compilation, blocking, `$document`/`#@#` exemptions, and fast blob reload (`tests/webkit_filters.rs`).

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+T` / `Ctrl+W` | New tab / Close tab |
| `Ctrl+Shift+T` | Reopen recently closed tab |
| `Ctrl+N` / `Ctrl+Shift+N` | New window / New private window |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous tab (also `Ctrl+PageDown` / `Ctrl+PageUp`) |
| `Ctrl+Shift+PageDown` / `Ctrl+Shift+PageUp` | Move active tab right / left |
| `Ctrl+1`–`Ctrl+8`, `Ctrl+9` | Switch to tab 1–8 / Last tab |
| `Ctrl+L` / `Alt+D` / `F6` | Focus address bar |
| `Ctrl+R` / `F5` / `Ctrl+Shift+R` | Reload / Hard reload (bypass cache) |
| `Alt+Left` / `Alt+Right` / `Alt+Home` | Back / Forward / Start page |
| `Ctrl+F` / `Ctrl+G` / `Ctrl+Shift+G` | Find in page / Next / Previous match |
| `Ctrl+D` | Bookmark current page (open edit popover) |
| `Ctrl+B` / `Ctrl+Shift+O` | Bookmarks page (`norva://bookmarks`) |
| `Ctrl+Shift+B` | Toggle bookmarks bar |
| `Ctrl+Shift+E` | Toggle vertical tabs sidebar |
| `Ctrl+Shift+A` | Search tabs, closed tabs, and commands |
| `Ctrl+H` / `Ctrl+J` / `Ctrl+,` | History / Downloads / Settings |
| `Ctrl+Shift+L` | Fill saved password |
| `Ctrl+Shift+S` | Screenshot full page to Downloads |
| `Ctrl+Shift+C` | Copy clean link (strips tracking parameters) |
| `Ctrl+S` / `Ctrl+P` / `Ctrl+U` | Save page (MHTML) / Print / View source |
| `Ctrl+M` | Mute / Unmute active tab |
| `Ctrl++` (`=`) / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset (also `Ctrl+Scroll`) |
| `F11` / `F12` (`Ctrl+Shift+I`) | Fullscreen / Developer tools |
| `Ctrl+Shift+Del` | Clear browsing data prompt |
| `Escape` | Close find bar, leave fullscreen, or stop loading |
| `Ctrl+Q` | Quit NORVA |
