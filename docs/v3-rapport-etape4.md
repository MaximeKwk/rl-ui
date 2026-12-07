# RL-UI v3 — rapport de l'étape 4 (intégrations)

Branche `v3-integrations` (worktree `rl-ui-integrations`), 6 commits locaux, rien de poussé.

| Commit | Contenu |
|---|---|
| `618907a` | thèmes, zip et compose (`jsval`, `zip`, `compose`, `theme_format`, `theme_starters`, `themes`) + dépendances |
| `4405b88` | galerie de thèmes, assets caster et client HTTP (`fetch`, `market`, `caster_assets`) |
| `47b7962` | pont OBS / Streamlabs (`stream_bridge`) |
| `7fbf4cb` | chat Twitch (`twitch`) |
| `6cdea25` | diagnostic (`diagnostic`) |
| (dernier) | ce rapport + test CSS des thèmes intégrés |

État : `cargo test -p rlui-core` vert (**95 tests**, dont 57 nouveaux), `cargo clippy -p rlui-core --all-targets` sans aucun
avertissement, `cargo check --workspace --all-targets` vert.

## Modules et API publique

Toutes les erreurs « métier » sont des `String` (le message de la v2, dans la langue de l'app, via `tr!`), comme `Store::write`.
Les objets que la v2 envoyait tels quels aux pages restent des `serde_json::Value` avec **les mêmes clés dans le même ordre**
(`preserve_order`) : le serveur de l'étape 3 peut les renvoyer sans conversion.

### `jsval.rs` (nouveau, aide)
Conversions « façon JavaScript » utilisées par tous les ports : `to_number` (`Number(v)`), `to_js_string` (`String(v)`),
`str_or_empty`, `truthy`, `or_val`/`or_empty`/`or_zero` (`v || d`), `strict_eq` (`===`), `is_num`, `is_str`, `is_finite_num`,
`slice16`/`len16` (longueurs en unités UTF-16), `no_ctrl`, `js_trim`, `str_to_number`, `normalize`, `stringify`,
`stringify_pretty` (`JSON.stringify(v, null, 2)`, entiers sans `.0`), `parse` (BOM toléré), `spread` (`{...a, ...b}`), `vars`.

### `zip.rs`
`ZipEntry { name, data }`, `ZipLimits { max_files, max_total }` (500 / 60 Mo par défaut), `read_zip(&[u8]) -> Result<Vec<ZipEntry>, String>`,
`read_zip_with(buf, limits)`, `write_zip(&[ZipEntry]) -> Vec<u8>`, `crc32(&[u8]) -> u32`.

### `compose.rs` (copie de `web/shared/compose.js`, partie données)
- Constantes : `FORMAT`, `TYPES`, `CASTER_TYPES`, `SESSION_TYPES`, `FONTS`, `KINDS`, `GAUGE`, `SESSION_BINDS`, `LIVE_BINDS`,
  `ALERT_BINDS`, `RECAP_BINDS`, `CASTER_GROUPS`, `IMAGE_BINDS`, `ARC_BINDS`, `ALERT_WHEN`, `CASTER_WHEN`, `ENTER`, `TOKENS`, `LIMITS`.
- Tables par overlay : `size_of(kind)`, `types_for`, `binds_for`, `arc_binds_for`, `when_for`, `tokens_for`, `samples`, `binds()`,
  `caster_binds()`, `when_list()`, `is_when`.
- `type Tr<'a> = &'a dyn Fn(&str, &[(&str, String)]) -> String` ; `tr_keys` (la clé elle-même), `tr_app` (textes de l'app).
- `clean(&Value) -> Result<Value, String>` (`composition` / `too-many`), `clean_element(&Value, i, &mut HashSet<String>) -> Option<Value>`,
  `images(&Value) -> Vec<String>`, `image_path`, `has_image_ext`.
- Données affichées : `data_from(state, cfg, tr, alert) -> Map`, `alert_fields`, `caster_data(st, tr, now) -> Map`, `sample`,
  `sample_alert`, `sample_caster`, `sample_for`, `value_of(bind, &Map) -> ValueText { text, tone }`, `visible(when, &Map) -> bool`,
  `event_tone`, `event_team`, `brighten`, `fmt_clock`, `fmt_played`.

### `theme_format.rs`
`FORMAT`, `BASES`, `TAGS`, `GALLERY`, `ThemeFile { path, data }`, `is_semver`, `is_hex_color`, `is_composed_file`, `is_image_file`,
`image_kind(&[u8]) -> Option<&str>`, `slug(&str)`, `slug_v(Option<&Value>)`, `text`, `cmp_version(a, b) -> f64`,
`clean_theme(&Value) -> Result<Value, String>`, `used_images`, `CheckResult { ok, problems, theme }` (+ `to_json()`),
`check(meta, files, sizes: &[(String, u64)], app_version) -> CheckResult`, `review(&[ThemeFile], app_version) -> CheckResult`.

### `theme_starters.rs`
`STARTER_IDS`, `OVERLAY_STARTERS`, `starter(kind, tr) -> Value`, `overlay_starter(kind, tr) -> Option<Value>`.

### `themes.rs`
- `ThemeManager::new(builtin_dir, user_dir) -> (ThemeManager, UnboundedReceiver<ThemeEvent>)` ; `ThemeEvent::Changed`
  (regroupé sur 250 ms comme `clearTimeout`/`setTimeout`).
- `list() -> Vec<ThemeInfo>`, `get(id) -> Option<ThemeInfo>`, `file(id, rel) -> Option<PathBuf>`, `stamp(id) -> f64`,
  `install(&[u8]) -> Result<InstallResult { id, name, files, refused }>`, `duplicate(id, name: Option<&str>) -> Result<(id, dir)>`,
  `install_files(&[ThemeFile], id: Option<&str>, wanted) -> Result<InstalledFiles { id, name, version }>`,
  `create(name, kind, author) -> Result<(id, dir)>`, `source(id) -> Result<Source { id, builtin, theme, images }>`,
  `save_source(id, &Value) -> Result<(id, theme)>`, `save_image(id, &[u8], name) -> Result<String>` (chemin `images/…`),
  `save_preview(id, &[u8])`, `check(id, app_version) -> Result<CheckResult>`, `export_zip(id) -> Result<(nom, octets)>`,
  `remove(id) -> bool`, `watch()` (dans le runtime tokio), `stop()`.
- `ThemeInfo` se sérialise en camelCase avec les champs de la v2 (`format, problem, base, tags, minApp, compose, editable, id,
  builtin, name, author, version, description, colors, sounds, hasCss, hasPreview, dir`).
- Libres : `safe_rel`, `walk`, `SOUND_TYPES`, `DEFAULT_THEME`, `RETIRED_THEMES`.

### `caster_assets.rs`
`CasterAssets::new(dir)`, `save(kind, key, &[u8], ext) -> Result<String, String>` (`format`/`empty`/`size`/`name`), `remove`,
`swap_logos`, `file(name) -> Option<PathBuf>`, `logo_url(0|1)`, `photo_url(pseudo)`, `photos() -> Vec<Value>`, `key_of`.
`caster.json` identique (`{ logos, photos }`, `JSON.stringify(…, null, 2)`).

### `fetch.rs` (nouveau : le « petit trait HTTP »)
`trait Fetch { fn fetch(&self, Request) -> FetchFuture<'_> }`, `Request { method, url, headers, body, limit, timeout }`
(`get`, `post`, `header`, `form`), `Response { status, headers, body }` (`ok()`, `header()`, `json()`),
`FetchError::{Timeout, Network}`, `HttpClient` (reqwest + rustls, redirections suivies, lecture arrêtée après `limit`),
`encode_uri_component`.

### `market.rs`
- `Market::new(store: Arc<dyn MarketStore>, themes: Arc<ThemeManager>, version, fetch: Arc<dyn Fetch>)`.
- `trait MarketStore { custom_url, market, set_market(Value, save) }`, implémenté pour `std::sync::Mutex<Store>`
  (le serveur peut en implémenter un autre s'il garde le store ailleurs).
- `custom()`, `url()`, `catalog(force).await -> Catalog`, `view(force).await -> Value`, `install(id).await -> Result<Value>`,
  `file(id, rel).await -> Option<MarketFile { data, mime }>`, `theme(id).await -> Option<Value>`, `can_open(url)`, `favorite(id, on)`, `forget(theme_id)`.
- Libres : `clean_entry`, `entry_from_files(id, files, extra)`, `allowed_url`, `site_page`, `default_url`, `CATALOG_FORMAT`, `LIMITS`, `OFFICIAL`.

### `stream_bridge.rs`
`StreamBridge::new(GetSettings) -> (StreamBridge, UnboundedReceiver<StreamEvent>)` avec `GetSettings = Arc<dyn Fn() -> Value>`
(réglages complets, le pont lit `obs`). `StreamEvent::{Status(StreamStatus), Log(String)}`.
`apply()` (= `start()` = `configure()`), `stop()`, `status() -> StreamStatus { state, error, software, name, version }`,
`list_scenes().await`, `add_browser_source(&BrowserSource { name, url, width, height, audio, canvas }).await -> Result<Value>`,
`trigger(type).await -> bool`. Libre : `obs_auth_string`.

### `twitch.rs`
`TwitchChat::new(TwitchOptions) -> (TwitchChat, UnboundedReceiver<TwitchEvent>)` ; `TwitchOptions::new(data_dir, get_settings,
render, vault)` puis champs modifiables (`fetch`, `irc_url`, `poll_ms`, `client_id`). `TwitchEvent::{Status(TwitchStatus), Command { name, user, text }}`.
`status()`, `start_login().await -> Result<TwitchStatus>`, `logout()`, `start()`, `configure()`, `connect()`, `disconnect(keep_state)`, `stop()`.
Libres : `parse_irc -> IrcMessage`, `match_command`, `chat_safe`, `TWITCH_CLIENT_ID`, `IRC_URL`.

### `diagnostic.rs`
`DiagCore { version, settings, rl_running, api, log_watcher, rl_config, mmr_known, mmr_tracks, overlay_clients, journal,
has_match, logs, data_dir, matches, sessions }` (instantané en JSON, voir ci-dessous), `checks(&DiagCore) -> Vec<Check>`,
`worst`, `entry_view(core, e, trace)`, `journal_view(core, trace)`, `notice(core) -> Option<Value>`, `report(core) -> String`, `when(at, now)`.

## Écarts avec le JS, et pourquoi

1. **Événements → canaux** (consigne) : `themes` (`changed`), `stream_bridge` (`status`, `log`), `twitch` (`status`, `command`).
   Hors runtime tokio, `ThemeManager` envoie `Changed` tout de suite (pas de minuterie possible). Le pont et le chat doivent
   être appelés depuis le runtime de l'app (ils lancent des tâches).
2. **Diagnostic sans `core`** : la v2 lisait `core.stats`, `core.logWatcher`, `core.mmr`, `core.server`… qui sont en cours de
   portage dans l'autre session. `DiagCore` reçoit ces mêmes champs en JSON (mêmes noms qu'en v2). Seul vrai écart : la ligne 2
   du rapport dit `win32 10.0.x · x64 · Rust · en` au lieu de `… · Node x.y · Electron z`.
3. **Dates locales** (`chrono`) : `toLocaleTimeString` / `toLocaleDateString` refaits à la main pour `fr-FR` et `en-US`,
   vérifiés contre Node 24 sur le même jeu de données (espace normale avant AM/PM, comme Node ; un Electron avec un ICU plus
   récent pourrait y mettre une espace fine U+202F).
4. **Tri des thèmes** : `localeCompare` (ICU) remplacé par une comparaison sans accents ni casse, puis exacte. Même ordre pour les
   noms courants ; un ordre ICU exotique (ligatures, langues non latines) peut différer.
5. **Lettres de `!commande`** : `\p{L}\p{N}` → `char::is_alphanumeric` (inclut quelques marques combinantes « alphabétiques »).
6. **`slice` sur une paire de substitution** : JS peut couper un émoji en deux (substitut isolé) ; Rust retire le caractère entier.
7. **zip** : un zip abîmé donne toujours `s.zipCorrupt` (la v2 laissait passer l'erreur brute de zlib ou un `RangeError`).
   Le flux deflate écrit diffère octet pour octet (miniz au lieu de zlib), le format reste standard (mêmes en-têtes que `core/zip.js`).
8. **Galerie** : un catalogue qui n'est pas du JSON donne `s.mk.badCatalog` (la v2 renvoyait le message de `SyntaxError`).
   Les compositions vues « en direct » (`theme(id)`) ont leur propre réserve au lieu de partager celle des images.
   `MarketStore` remplace l'accès direct à `store.data.market`.
9. **OBS / Streamlabs** : une connexion arrêtée est coupée net (la tâche est annulée), comme `terminate()` en v2.
   `BrowserSource.width/height` sont des nombres (la v2 acceptait n'importe quoi).
10. **Twitch** : `twitch-auth.json` en `enc:v1` (v2) ou en clair est relu puis **rescellé en `enc:v2`** ; illisible → pas de
    connexion, comme la v2. TLS du chat (`wss://`) fait à la main avec `tokio-rustls` + `client_async` (tokio-tungstenite
    n'a pas sa fonctionnalité TLS activée, voir plus bas). Un NOTICE d'échec d'authentification relance le renouvellement
    du jeton dans une tâche à part.
11. **Fournisseur TLS** : `ring` (comme reqwest 0.12), pas aws-lc (qui demande CMake + NASM sous Windows). `rustls 0.23.48`
    marque `ring::default_provider` « déprécié (pas de post-quantique) » : `#[allow(deprecated)]` commenté dans `twitch.rs`.

## Dépendances ajoutées

À la fin de `[workspace.dependencies]` et dans `crates/rlui-core/Cargo.toml` :
`sha2 0.10`, `flate2 1` (miniz, sans zlib C), `url 2`, `reqwest 0.12` (sans défauts, `rustls-tls-webpki-roots`),
`tokio-rustls 0.26` (`ring`, `tls12`), `webpki-roots 1`, `chrono 0.4` (`clock`, `std`), `notify 8` (sans défauts).
Vérifié : un seul fournisseur crypto dans l'arbre (`ring`), pas d'`aws-lc-rs`.

## Tests

95 tests au total dans `rlui-core` (38 avant l’étape 4), répartis ainsi pour l'étape 4 :
`compose` 8, `theme_format` 5, `theme_starters` 2, `themes` 11, `zip` 3, `jsval` 1, `caster_assets` 1, `fetch` 2, `market` 8,
`stream_bridge` 10, `twitch` 4, `diagnostic` 2.

- Portés : les 17 cas de `test/compose.test.js`, les 9 de `test/market.test.js`, les 8 de `test/streamBridge.test.js`, les 3 de
  `test/twitch.test.js`, et ceux de `test/themes.test.js` qui touchent ces modules (zip, chemins, liste, CSS des intégrés,
  personnaliser / exporter / réinstaller, scripts refusés, zip sans `theme.json`).
- Non portés ici (hors de mon périmètre) : « thème retiré → thème par défaut » (store) et les deux tests de langue (i18n).
- En plus : relecture et rescellement de `twitch-auth.json` (DPAPI), client HTTP réel sur un serveur local (limite de taille,
  port fermé), coupure du serveur OBS puis nouvel essai programmé, surveillance du dossier des thèmes, rapport de diagnostic.
- Faux serveurs OBS, Streamlabs et IRC sur `127.0.0.1:0` ; galerie et OAuth Twitch derrière un faux `Fetch`. Aucun accès à
  Internet, aucun port réservé, dossiers temporaires uniques supprimés à la fin.
- **Non testé** : `wss://` vers le vrai Twitch et `HttpClient` en https (il faudrait Internet). Le chemin TLS compile et suit
  l'API de rustls ; à vérifier une fois à la main au moment de l'étape 5.

## Changements que j'aurais voulu faire dans les fichiers interdits

- `store.rs` : rien d'obligatoire. `market` passe par `MarketStore` (implémenté pour `Mutex<Store>`) ; si le serveur garde le
  store sous un autre verrou (`RwLock`, `tokio::sync::Mutex`), il suffit d'une implémentation de plus de ce trait, à côté.
  Le test v2 « thème intégré retiré » (`RETIRED_THEMES` → `signature`, caster → `''`) reste à faire côté store/settings :
  la constante est exportée par `themes::RETIRED_THEMES`.
- `Cargo.toml` de `rlui-core` : plutôt que d'activer la fonctionnalité `rustls-tls-webpki-roots` de `tokio-tungstenite`
  (ligne existante), j'ai fait le TLS du chat moi-même. Si l'autre session préfère, on peut activer cette fonctionnalité et
  remplacer `twitch::connect_ws` par `connect_async_tls_with_config` (avec un `ClientConfig` construit sur `ring`).
- `settings.rs` : aucun changement nécessaire (`obs`, `chat`, `market.url` existent déjà dans les réglages par défaut).
