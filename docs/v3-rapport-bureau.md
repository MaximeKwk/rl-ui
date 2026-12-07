# RL-UI v3 — rapport : bureau Windows et overlay en jeu

Branche locale `v3-bureau` (partie de `v3` @ `b28c2e4`), 5 commits de code + ce rapport, rien de poussé ni publié.

| Commit | Contenu |
| --- | --- |
| `0c1d135` | instance unique, démarrage avec Windows, liens `rlui://` (+ dépendances de `rlui-app`) |
| `c55bae8` | zone de notification, raccourcis globaux |
| `f706f5e` | mise à jour depuis les releases (`latest.yml`, SHA-512, installation silencieuse) |
| `9035454` | overlay en jeu natif (compteur en 3 dispositions, HUD caster) |
| `6f17d2c` | exemple `ingame_demo`, aperçu de l'overlay en image, captures |

**Vérification** :
- `cargo test -p rlui-app` : **33 tests verts**, tous nouveaux.
- `cargo clippy -p rlui-app --all-targets` : **0 avertissement**.
- Le binaire actuel (`main.rs` de l'autre session) compile toujours.
- Aucun fichier de `rlui-core`, `main.rs`, `lib.rs` ni `ui/` n'a été modifié.

---

## 1. API publique

### `desktop::single_instance`

```rust
pub const APP_ID: &str = "RL-UI-v3";            // mutex Local\RL-UI-v3 (la v2 garde le sien)
pub enum Acquired { First(Primary), Other { delivered: bool } }
pub struct Primary { pub rx: std::sync::mpsc::Receiver<Vec<String>>, /* verrou + serveur */ }
pub fn acquire(id: &str, args: &[String]) -> Acquired;
pub fn acquire_notify(id: &str, args: &[String], notify: impl Fn() + Send + 'static) -> Acquired;
```
Fonctionnement :
- mutex nommé `Local\<id>` ;
- pipe nommé `\\.\pipe\<id>-s<session>` (`FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`,
  64 Kio max) ;
- la seconde instance envoie ses arguments en JSON et réessaie pendant 3 s (la première peut être en train de
  démarrer) ;
- `Primary` rend le verrou à sa destruction, `notify` réveille l'interface.

### `desktop::tray`

```rust
pub const TRAY_ICON_PNG: &[u8];   // web/assets/icon-tray.png (64 px, réduite à 32 px)
pub const APP_ICON_PNG: &[u8];    // web/assets/icon.png (256 px, pour la fenêtre)
pub enum TrayEvent { Open, Win, Loss, Undo, Pause, NewSession, Quit }
impl TrayEvent { pub fn action(self) -> Option<&'static str> }   // "win", "toggle-pause", "new-session"…
pub struct TrayModel { pub wins, pub losses, pub played, pub win_rate: i64, pub label_win, pub label_loss: String, pub paused: bool }
impl TrayModel { pub fn from_state(state: &Value, settings: &Value) -> TrayModel }
pub struct TrayTexts { pub tooltip: String, pub session: String, pub pause: String }
pub fn texts(m: &TrayModel) -> TrayTexts;
pub fn decode_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)>;
pub fn halve(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32);
pub struct Tray;
impl Tray {
    pub fn new(png: &[u8], notify: impl Fn() + Send + Sync + 'static) -> Result<(Tray, Receiver<TrayEvent>), String>; // fil principal
    pub fn update(&mut self, m: &TrayModel);   // ne touche à rien si le modèle n'a pas changé
    pub fn retranslate(&mut self);             // changement de langue
}
```
Le menu est identique à `updateTray()` : session (grisée), ouvrir, +1 V, +1 D, annuler, pause/reprendre, nouvelle
session, quitter. Les textes `e.*` passent par `rlui_core::tr!`. Un clic gauche sur l'icône donne `Open`.

### `desktop::hotkeys`

```rust
pub enum HotkeyAction { Win, Loss, Undo, ToggleIngame }
impl HotkeyAction { pub const ALL: [(HotkeyAction, &str); 4]; pub fn action(self) -> &'static str } // "toggle-ingame"
pub fn parse(acc: &str) -> Option<(Modifiers, Code)>;   // accélérateurs Electron, insensibles à la casse
pub fn wanted(hotkeys: &Value) -> Vec<(HotkeyAction, String)>;
pub struct Hotkeys;
impl Hotkeys {
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Result<(Hotkeys, Receiver<HotkeyAction>), String>; // fil principal
    pub fn apply(&mut self, hotkeys: &Value) -> Vec<String>;   // refusés (= core.hotkeyErrors de la v2)
    pub fn refused(&self) -> &[String];
    pub fn clear(&mut self);
}
```

### `desktop::autostart`

```rust
pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const RUN_NAME: &str = "com.zoxam.rlui";      // nom écrit par la v2 (AppUserModelId d'Electron)
pub const HIDDEN_ARG: &str = "--hidden";
pub fn command(exe: &str, args: &[&str]) -> String;  // "\"<exe>\" --hidden"
pub fn command_exe(cmd: &str) -> &str;
pub enum Entry { Absent, Ours, Other(String) }
pub struct Autostart { pub key: String, pub name: String }
impl Autostart {
    pub fn new(key, name) -> Autostart;  pub fn windows() -> Autostart;
    pub fn get(&self) -> io::Result<Option<String>>;
    pub fn entry(&self, exe: &str) -> io::Result<Entry>;
    pub fn set(&self, enabled: bool, exe: &str) -> io::Result<()>;
}
```
Vérifié en lecture sur ce PC : la v2 installée a bien la valeur `com.zoxam.rlui` = `"…\RL-UI.exe" --hidden`.
La v3 garde ce nom : activer le démarrage remplace l'entrée de la v2 au lieu d'en ajouter une seconde.

### `desktop::links`

```rust
pub const PROTOCOL_KEY: &str = "Software\\Classes\\rlui";
pub fn theme_id(url: &str) -> Option<String>;          // ^rlui://theme/([a-z0-9-]{1,40})/?$ (i), en minuscules
pub fn link_in<S: AsRef<str>>(argv: &[S]) -> Option<String>;
pub fn open_command(exe: &str) -> String;               // "\"<exe>\" \"%1\""
pub enum Registration { Written, AlreadyOurs, KeptOther(String) }
pub fn register(key: &str, exe: &str, replace: bool) -> io::Result<Registration>;  // n'écrase pas sans replace
pub fn unregister(key: &str, exe: &str) -> io::Result<bool>;                       // seulement si c'est nous
pub fn registered_command(key: &str) -> io::Result<Option<String>>;
```
Vérifié en lecture : la v2 a enregistré `rlui` (`URL:rlui`, `URL Protocol`, `shell\open\command` =
`"…\RL-UI.exe" "%1"`). `register(.., replace = false)` renvoie `KeptOther` et n'y touche pas.

### `desktop::updater`

```rust
pub const RELEASES, DOWNLOAD_BASE: &str;  pub const EVERY: Duration (4 h);  pub const FIRST_CHECK: Duration (15 s);
pub const INSTALL_ARGS: [&str; 3] = ["--updated", "/S", "--force-run"];
pub enum Mode { Installed, Portable, Store, Dev }
impl Mode { pub fn code(self) -> &'static str; pub fn detect(exe: &Path, dev: bool) -> Mode }
pub fn newer(a: &str, b: &str) -> bool;                       // portage exact de newer() de la v2
pub struct Latest { pub version, pub path, pub sha512: String, pub size: Option<u64> }
pub fn parse_latest(text: &str) -> Option<Latest>;            // latest.yml d'electron-builder
pub fn verify_sha512(bytes: &[u8], b64: &str) -> bool;
pub fn launch_detached(exe: &Path, args: &[&str]) -> io::Result<()>;
pub struct UpdaterOptions { pub fetch: Arc<dyn Fetch>, pub version, pub mode, pub dir: PathBuf,
                            pub on_status: OnStatus, pub launcher: Launcher, pub base: String }
impl UpdaterOptions { pub fn new(fetch, version, mode, dir, on_status) -> UpdaterOptions }
pub struct Updater;
impl Updater {
    pub fn new(o: UpdaterOptions) -> Updater;   pub fn mode(&self) -> Mode;   pub fn status(&self) -> Value;
    pub fn start(&self);                                            // premier état publié
    pub async fn run(self: Arc<Self>, enabled: impl Fn() -> bool + Send + 'static); // 15 s puis toutes les 4 h
    pub async fn check(&self, manual: bool, enabled: bool) -> Value;
    pub fn install(&self) -> bool;                                  // lance l'installeur vérifié
}
```
L'état publié a la forme de la v2 : `{ state: idle|checking|none|downloading|ready|manual|error, mode, current,
version, percent, error, checkedAt (ms), url }`. Les états successifs sont fusionnés, comme `_set`.

### `ingame` (overlay en jeu)

```rust
pub const OVERLAY_TITLE: &str;  pub fn viewport_id() -> ViewportId;
pub struct IngameInput<'a> { pub state: &'a Value, pub caster: Option<&'a Value>, pub settings: &'a Value,
                             pub game: watch::GameWindow, pub mode: rlui_core::rl_config::WindowMode }
pub enum HiddenReason { Disabled, GameNotRunning, ExclusiveFullscreen, Minimized, NotFocused, NothingToShow }
impl HiddenReason { pub fn code(self) -> &'static str }   // disabled|noGame|fullscreen|minimized|notFocused|nothing
pub enum IngameStatus { Shown, Hidden(HiddenReason) }
impl IngameStatus { pub fn is_shown(self) -> bool; pub fn code(self) -> &'static str }
pub struct Scene { pub counter: Option<(CounterView, CounterPlace)>, pub caster: Option<(CasterView, f32)> }
pub fn decide(input: &IngameInput) -> (IngameStatus, Option<Scene>);   // pure
pub struct Overlay;
impl Overlay {
    pub fn new() -> Overlay;
    pub fn show(&mut self, ctx: &egui::Context, input: &IngameInput) -> IngameStatus;  // à chaque image
    pub fn status(&self) -> IngameStatus;
    pub fn caster_event(&mut self, ctx: &egui::Context, e: &Value, mph: bool);   // casterEvent « goal »
    pub fn screenshot(&self, ctx, done: impl FnOnce(Arc<ColorImage>) + Send + 'static) -> bool; // aperçu
    pub fn is_placed(&self) -> bool;
}
pub fn place_overlay(rect: (i32, i32, i32, i32), visible: bool) -> bool;   // gardée pour main.rs actuel
pub fn find_overlay_window() -> Option<isize>;
```
Sous-modules :
- `ingame::view` : vues pures (`counter_view`, `caster_view`, `GoalView`, `CounterLayout`, `Corner`, `hex`,
  `fmt_clock`…).
- `ingame::layout` : placement pur (`hud_scale`, `boost_panel` → `BoostGeom`, `counter_rect`, `counter_size`,
  `caster_layout` → `CasterGeom`).
- `ingame::draw` : rendu egui (`counter`, `caster`, `boost_guide`, `Anim`, `CounterPlace`).
- `ingame::watch` : suivi de la fenêtre du jeu (prototype de l'étape 0). Changement : il ignore les fenêtres
  « outil », dont l'overlay lui-même.

Comportement :
- **Affiché** si `ingame.enabled`, jeu trouvé, pas en plein écran exclusif, pas réduit, et au premier plan si
  `ingame.onlyWhenFocused` (vrai par défaut). Sinon caché, avec la raison.
- **HUD caster** quand `ingame.caster` et un état caster en match (`match.active`). Il remplace alors le compteur :
  en spectateur, la session du joueur n'est pas à l'écran.
- **Compteur** sinon, si `ingame.counter`, selon `ingame.counterLayout` :
  - `boost` : collé à la jauge de boost, en partie seulement (la jauge n'existe pas dans les menus) ;
  - `horizontal` / `vertical` : dans le coin `ingame.position`, tout le temps.
  - Données et couleurs : celles de l'overlay compteur web (`overlay.winColor`, `lossColor`, `otColor`,
    `labelWin`/`labelLoss`, `showMmr`/`showStreak`/`showWinrate`/`showOt`/`showOtBadge`, `mmrMode`,
    `boostTeamColor`), plus le badge OVERTIME, l'éclat d'une victoire/défaite ajoutée et la couleur de mon équipe.
- **Échelle** : `ingame.scale` (bornée à 0,5–2,5) × l'échelle du HUD du jeu (`min(l/1920, h/1080)`). Le panneau
  « boost » reprend les mesures de `counter.js` (`GAUGE` / `PANEL`) et le calibrage `overlay.boostX/boostY`
  (repère `overlay.boostGuide`).
- **Fenêtre** : jamais active, clics traversants, hors barre des tâches, toujours au-dessus (styles de
  `place_overlay`), calée au pixel près sur la zone client.
  - Jeu réduit ou pas au premier plan : la fenêtre est seulement cachée, pour un retour rapide.
  - Désactivé, jeu absent, plein écran ou rien à montrer : la fenêtre est fermée.
- **Repeintes** : seulement quand la `Scene` change (comparaison des vues), plus des images à 16 ms pendant une
  animation courte (éclat de 1 s, bandeau de but de 5,6 s).
  - Un appel de `show` ne coûte qu'une comparaison.
  - `SetWindowPos` n'est appelé que si la zone ou la visibilité change, et le HWND est mis en cache.

---

## 2. Ce que `main.rs` doit faire pour tout brancher

```rust
// 1. tout au début (avant eframe) — instance unique
let args: Vec<String> = std::env::args().collect();
let primary = match desktop::single_instance::acquire_notify(desktop::single_instance::APP_ID, &args, || repaint()) {
    Acquired::First(p) => p,
    Acquired::Other { .. } => return Ok(()),           // l'autre instance se montre (et suit le lien)
};
let hidden = links::link_in(&args).is_none() && (args.iter().any(|a| a == "--hidden") || settings.app.startMinimized);

// 2. dans la fonction de création d'eframe (fil principal)
let (tray, tray_rx) = Tray::new(tray::TRAY_ICON_PNG, repaint)?;
let (hotkeys, hk_rx) = Hotkeys::new(repaint)?;
engine.hotkey_errors = hotkeys.apply(&settings["hotkeys"]).into_iter().map(Value::from).collect();
let watch = ingame::watch::start(&std::env::var("RLUI_GAME_EXE").unwrap_or("RocketLeague.exe".into()), repaint);
let mut overlay = ingame::Overlay::new();
if !dev && mode != Store {
    let _ = links::register(links::PROTOCOL_KEY, &exe, false);   // KeptOther tant que la v2 est installée
    let _ = Autostart::windows().set(settings.app.startWithWindows, &exe);
}
let updater = Arc::new(Updater::new(UpdaterOptions::new(Arc::new(HttpClient::new()), VERSION,
    Mode::detect(&exe, cfg!(debug_assertions)), local_appdata.join("RL-UI-v3").join("updates"),
    move |st| engine.with(|c| c.set_update_status(st.clone())))));
updater.start();
runtime.spawn(updater.clone().run(move || settings().app.autoUpdate != false));

// 3. à chaque image (ui / logic)
while let Ok(args) = primary.rx.try_recv() { show_window(); if let Some(l) = links::link_in(&args) { engine.open_market_theme(&links::theme_id(&l).unwrap()); } }
while let Ok(e) = tray_rx.try_recv() { match e { Open => show_window(), Quit => quit(), e => engine.action(e.action().unwrap(), &Map::new()) } }
while let Ok(a) = hk_rx.try_recv() { engine.action(a.action(), &Map::new()); }
tray.update(&TrayModel::from_state(&state, &settings));            // ne fait rien si rien n'a changé
let status = overlay.show(ctx, &IngameInput { state: &state, caster: caster.as_ref(), settings: &settings,
                                              game: watch.get(), mode: window_mode });   // page « En jeu »

// 4. réglages modifiés
hotkeys.apply(&settings["hotkeys"]);  Autostart::windows().set(..);  tray.retranslate() si la langue change

// 5. installer une mise à jour : arrêter le moteur (2 s max), hotkeys.clear(), updater.install(), quitter
```

Points d'attention pour `main.rs` :
- **`clear_color` transparent** : `fn clear_color(&self, _) -> [f32; 4] { [0.0; 4] }`. Eframe s'en sert pour toutes
  les fenêtres, l'overlay compris. La fenêtre principale peint son propre fond (panneau egui).
- **Fenêtre principale cachée** (zone de notification) : eframe ne fait plus de passe egui, donc plus d'appel
  à `show` et l'overlay se fermerait. Il faut envoyer `ViewportCommand::RequestPaintWhileHidden` (egui 0.38)
  ou garder une passe active. Sinon, l'overlay disparaît dès que la fenêtre est mise dans la zone de
  notification.
- **Réveils** : `watch::start` et `acquire_notify`, ainsi que `Tray`, `Hotkeys` et les changements du moteur,
  doivent appeler `ctx.request_repaint()` pour la fenêtre principale. L'overlay se repeint tout seul ensuite.
- **`window_mode`** : `rlui_core::rl_config::window_mode(documents_dir)`, relu au démarrage et quand le jeu
  apparaît (`watch.get().found` passe à vrai). En `Fullscreen`, ajouter la ligne de journal prévue par le plan.
- Le prototype actuel de `main.rs` (viewport + `place_overlay` dans le rappel) est à remplacer par `overlay.show`.
  `place_overlay` reste disponible pour ne rien casser d'ici là.

## 3. Ce que j'attends de `rlui-core` (fichiers de l'autre session)

1. **Action `toggle-ingame`** dans `engine/actions.rs` : bascule `ingame.enabled` (raccourci
   `hotkeys.ingame`, Stream Deck via `/api/action/toggle-ingame`). Elle n'existe pas encore.
2. **Événements caster pour l'application** : les `casterEvent` (but : buteur, passe, vitesse) ne partent que
   par le hub WebSocket. `main.rs` peut s'abonner avec `hub.add(tx, false, vec![])` + `subscribe_caster`, mais il
   serait alors compté dans `overlay_clients` du diagnostic. Le mieux serait un abonnement local non compté, ou
   un canal d'événements de l'`Engine`, puis `overlay.caster_event(ctx, &e, mph)`. Sans cela, le bandeau de but
   montre seulement l'équipe qui a marqué (il est déduit du score).
3. **`hotkey_errors`** existe déjà (`Vec<Value>`) : `main.rs` y met le résultat de `Hotkeys::apply`.
4. **État de l'overlay pour l'API** (facultatif) : un champ `ingame: { status: "shown"|<raison> }` dans l'état du
   tableau de bord, pour que la page « En jeu » et le diagnostic l'affichent (`IngameStatus::code()`).
5. **Clés i18n** pour les raisons de `HiddenReason` (page « En jeu ») : par exemple `ig.disabled`, `ig.noGame`,
   `ig.fullscreen`, `ig.minimized`, `ig.notFocused`, `ig.nothing`. Les codes sont fixés dans `HiddenReason::code()`.

## 4. Écarts avec la v2 et pourquoi

| v2 (Electron) | v3 | Pourquoi |
| --- | --- | --- |
| `requestSingleInstanceLock()` (verrou d'Electron) | mutex `Local\RL-UI-v3` + pipe nommé | la v2 installée doit pouvoir tourner en même temps (consigne) |
| ballon « RL-UI tourne toujours » (`displayBalloon`) | absent | `tray-icon` ne gère pas les bulles ; à faire avec `Shell_NotifyIcon` (NIF_INFO) ou une notification Windows si on le veut |
| mises à jour du menu regroupées sur 1 s | immédiates, mais seulement si le modèle change | la comparaison ne coûte rien, et le menu reste à jour |
| `setLoginItemSettings` écrit aussi `Explorer\StartupApproved\Run` | seulement la valeur `Run` | si l'utilisateur a désactivé l'entrée dans le Gestionnaire des tâches, cette clé reste prioritaire ; à lire en plus si besoin |
| `setAsDefaultProtocolClient('rlui')` écrase l'inscription | `register(.., replace)` garde celle d'un autre exe | consigne : ne pas écraser la v2 |
| portable : `api.github.com/…/releases/latest` (`tag_name`) | `latest.yml` pour tous les modes | une seule source, pas de limite de l'API GitHub ; même résultat (version de la dernière release) |
| `electron-updater` : progression du téléchargement | `percent` 0 puis 100 | le trait `Fetch` rend le corps d'un bloc ; un `Fetch` en flux serait à ajouter dans `rlui-core` |
| `electron-updater` : installation à la fermeture (`autoInstallOnAppQuit`) | seulement sur « Redémarrer pour installer » | lancer un installeur à chaque fermeture sans action de l'utilisateur est à décider avec `main.rs` |
| raccourcis `win`, `loss`, `undo` | + `ingame` (`toggle-ingame`) | demandé (nouvelle fonction v3) |
| accélérateurs : tout ce qu'accepte Electron | lettres, chiffres, F1-F24, pavé numérique, flèches, édition, ponctuation US, médias | tout ce que la page Réglages de la v2 peut enregistrer ; les caractères « shiftés » (`!`, `@`…) sont refusés et listés |
| compteur web : thèmes, compositions de l'éditeur | rendu natif unique (couleurs des réglages) | le plan : les thèmes OBS ne s'appliquent pas à l'overlay en jeu |
| compteur « boost » : `overlay.boostScale` | `ingame.scale` (+ `boostX/boostY` partagés) | l'échelle de l'overlay en jeu suit l'échelle d'interface du jeu ; le décalage du HUD est le même que pour OBS |
| overlay caster web : statfeed, tableau de fin de partie | non affichés en jeu | hors du brief (scorebug, série, boosts, joueur suivi, bandeau de but) ; à ajouter avec la même méthode si voulu |

## 5. Dépendances ajoutées (dans `crates/rlui-app/Cargo.toml` seulement)

| Dépendance | Rôle |
| --- | --- |
| `tray-icon = { version = "0.28", default-features = false }` | zone de notification (menu `muda` 0.22 inclus, réexporté) |
| `global-hotkey = "0.11"` | raccourcis globaux |
| `png = "0.18"` | décodage de l'icône (et PNG de l'exemple) ; déjà présent dans `Cargo.lock` |
| `sha2.workspace = true`, `base64.workspace = true` | empreinte SHA-512 de `latest.yml` (déjà dans le workspace) |
| `windows` : + `Win32_System_Pipes`, `Win32_System_IO`, `Win32_Security`, `Win32_System_RemoteDesktop` | pipe nommé, numéro de session |

`Cargo.lock` régénéré et commité (à régénérer à la fusion, comme prévu).

## 6. Tests (33, tous nouveaux)

| Module | Tests | Ce qui est couvert |
| --- | --- | --- |
| `desktop::reg` | 1 | lecture / écriture / suppression sous `HKCU\Software\RL-UI-v3-test\…` |
| `desktop::links` | 3 | règle du lien (casse, `/` final, 1-40 car., refus), arguments, inscription sans écraser + désinscription |
| `desktop::autostart` | 2 | format de la commande, reprise de l'entrée de la v2 sous une clé de test |
| `desktop::single_instance` | 3 | message JSON, réveil de la première instance (plusieurs fois), verrou rendu, verrous indépendants |
| `desktop::tray` | 3 | textes FR/EN identiques à la v2 (pause, sans parties), actions, icônes décodées / réduites |
| `desktop::hotkeys` | 3 | découpage des accélérateurs, réglages, enregistrement réel (Ctrl+Alt+Shift+F21-F23) avec refus d'un doublon |
| `desktop::updater` | 7 | `newer`, `latest.yml`, SHA-512, téléchargement → vérification → installation (faux `Fetch`, faux lanceur), empreinte fausse, désactivé, erreurs, portable / Store / dev |
| `ingame::layout` | 4 | échelle du HUD, panneau collé à la jauge (valeurs de `counter.js`), coins, HUD caster dans la zone (3 tailles) |
| `ingame::view` | 4 | couleurs, horloge, compteur (MMR 3 modes, série, OT, couleur d'équipe), HUD caster, bandeau de but |
| `ingame` | 3 | statut et raisons (dans l'ordre), compteur / caster / bornes, éclat V/D et but (score puis événement) |

Sûreté des tests :
- Registre : uniquement `HKCU\Software\RL-UI-v3-test`, supprimée à la fin (vérifié avec `reg query` après les tests).
- Aucun réseau : faux `Fetch`.
- Aucune fenêtre ni icône dans la zone de notification.
- Verrous et pipes de test : identifiants propres au processus de test.

## 7. Captures de l'overlay

Dans `docs/v3-captures-bureau/` (générées par `cargo run -p rlui-app --example ingame_demo -- … --shot <png>`) :

| Fichier | Réglages |
| --- | --- |
| `boost-1280x720.png` | disposition `boost`, zone 1280 × 720 |
| `boost-ot.png` | `boost`, 1600 × 900, prolongation (badge OVERTIME) |
| `horizontal-haut-gauche.png` | `horizontal`, `top-left`, 1600 × 900 |
| `horizontal-bas-gauche-x0.8.png` | `horizontal`, `bottom-left`, échelle 0,8, 1280 × 720 |
| `vertical-haut-droite-x1.2.png` | `vertical`, `top-right`, échelle 1,2, 1600 × 900 |
| `caster-but.png` | HUD caster (scorebug, série, boosts, joueur suivi, joueur démoli) + bandeau de but |

Méthode de capture :
- La démo place son « faux jeu » hors de l'écran, sans prendre le focus, et l'overlay se cale dessus.
- L'overlay se rend en image (`Overlay::screenshot`, transparence comprise), posée sur le même faux décor
  (arène + fausse jauge de boost à l'endroit attendu) : l'alignement du panneau « boost » se vérifie à l'œil.
- `Rocket League` a été vérifié absent (`tasklist`) avant chaque essai. Chaque démo a été lancée et fermée
  par son propre PID.

Incident : mes premiers essais capturaient l'écran réel. À 1600 × 900, la fenêtre de la démo est restée
derrière l'application que l'utilisateur avait au premier plan (un jeu), et l'overlay s'est affiché ~2 s
par-dessus, quatre fois. Ces captures montraient son écran : je les ai supprimées aussitôt, puis j'ai changé
de méthode (ci-dessus), qui n'affiche plus rien.

Problème trouvé et corrigé grâce aux captures : avec `ViewportBuilder::with_visible(false)`, winit croit la
fenêtre cachée et eframe ne la peint jamais, même après `SetWindowPos(SWP_SHOWWINDOW)`. La fenêtre naît
maintenant hors de l'écran (position constante), puis `place` la cale.

## 8. Non testé / à vérifier à l'étape suivante

- **Rocket League réel** : à vérifier avec le jeu en sans bordure, et le plein écran exclusif refusé :
  - alignement du panneau sur la vraie jauge ;
  - échelle d'interface du jeu ≠ 100 % ;
  - écran en 125 / 150 %.
- **Zone de notification, raccourcis, réveil de l'instance** dans la vraie boucle eframe : les tests couvrent la
  logique ; la création de l'icône n'est pas testée (elle afficherait une icône pendant les tests).
- **Mise à jour réelle** : aucun appel à GitHub. Le nom de l'installeur et ses arguments (`--updated /S
  --force-run`) supposent un installeur NSIS d'electron-builder. Si la v3 change d'installeur (MSI, Inno…),
  il suffit de changer `INSTALL_ARGS` et la règle `.exe` de `parse_latest`.
- **Consommation** : le mécanisme est en place (pas de repeinte sans changement). La mesure du « quasi 0 % CPU »
  est à faire dans le vrai binaire, fenêtre principale cachée (voir `RequestPaintWhileHidden`).
