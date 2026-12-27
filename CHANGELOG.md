# Changelog

## Unreleased

- **New look, liquid glass**: translucent cards over a lime and violet glow, a pill menu at the top instead of the side menu, round buttons for Pause, Diagnostic, Settings and Help, and the game / account status at the bottom. In dark and in light.
- **Overlays in the same style**: the counter (every layout, Boost included), alerts, last matches, session recap and caster view are now dark translucent glass with a bright rim, in OBS and in game. The *Signature* theme carries the new look with new lime, coral and amber colors; the *Minimal* and *Contrast* themes keep theirs. If you never changed the win / loss / overtime colors, they follow; colors you picked are kept. In game, the OVERTIME badge goes below the counter when it sits at the top of the screen, instead of being cut off.
- **New home page**: session record in large, win rate, streak and overtimes as bars, MMR curve, activity by day and time over 30 days, last matches. The match in progress comes first while you play.
- **English interface**: menus and titles showed internal names (`h.nav.home`…) instead of their text when the app was in English.
- **In-game overlay**: no more thin frame around the screen and small close button in its top right corner. Its window no longer covers the screen to the last pixel. Windows and some graphics drivers took it for a fullscreen game, which could turn it black or make it flicker instead of being transparent. It also appears without a black flash, keeps the right size on a second screen with another scale, shows up when RL-UI is in the notification area, and comes on as soon as you switch the game to borderless.
- **Documents folder moved by OneDrive**: version 3 looked for the game's log and settings in `C:\Users\<you>\Documents` only. It now asks Windows where Documents really is, as version 2 did: your account, game mode and real MMR are read again on those PCs.
- **Your data is safer**: when `data.json` cannot be saved (disk full, file held by an antivirus…), RL-UI keeps trying and says so, instead of silently dropping the change. A data file that cannot be read is set aside instead of being overwritten, and no longer replaces the backup copy.
- **Diagnostic**: two new checks, *Overlay server* (tells you when the port was taken and the addresses in OBS no longer match) and *Your data*. If the overlay server cannot start, the app says so.
- **Diagnostic report**: your Windows user folder is hidden everywhere in the report, event log included.
- **OBS / Streamlabs actions close together** (overtime then win): OBS now goes back to the scene you were on before the first one, and stays where you are if you changed scene yourself. A source shown again is no longer hidden too early.
- **Twitch chat**: a network cut while RL-UI renews your login no longer unlinks your account. A connection that died silently (sleep, Wi-Fi change) is noticed and reopened.
- **Alerts overlay**: an alert that fails to display no longer blocks the next ones, and a custom sound that cannot be read falls back to the built-in one.
- **Themes**: updating or saving a theme never leaves it half written when the disk is full, and theme files are served faster.
- **Rocket League settings**: turning the Stats API on never rewrites a game file RL-UI could not read first.
- **MMR curve**: the peak and the lowest value are always the real ones, on long periods too.
- **Updates**: an installer already downloaded is reused, old ones are removed, and a failed check is retried after 10 minutes instead of 4 hours.
- **Home page**: hidden setup steps stay hidden after a restart, and a last match older than a day shows its date instead of a number of hours.
- **Overlay server**: an OBS source that stops responding is disconnected instead of using more and more memory.
- The Diagnostic page follows a language change right away, and no longer copies the whole match list on every redraw.

## 3.0.2

- **In-game overlay: the caster view only when you spectate**. Version 3.0.1 showed it instead of your counter as soon as a match was running, free play included. Your counter now stays on screen whenever you play, and the caster view (scorebug, players' boost, followed player, goal banner) only replaces it when you watch a match you are not playing in.

## 3.0.1

- **In-game overlay on from the start**: version 3.0.0 left it off, even after updating from version 2, so it only showed up after a trip to the **In game** page. It is now turned on once for everyone, new installs and updates alike: your counter appears next to the boost gauge in your next match. Turn it off in the **In game** page or with `Ctrl+Alt+Shift+O`, and it stays off.

## 3.0.0

RL-UI 3 — rewritten in Rust, with an in-game overlay.

- **Native and light**: the whole app is rewritten in Rust, with a native interface instead of Electron. A 5 MB installer, or a single portable `RL-UI.exe` of 13.6 MB (version 2: a 104 MB installer, 324 MB on disk), about 90 MB of memory in one process (version 2: 320 to 400 MB in 3 or 4 processes), next to no CPU at rest.
- **In-game overlay**: your counter (next to the boost gauge, horizontal or vertical, in the corner and at the size you choose) and, when you spectate, the caster view (scorebug and series, every player's boost, followed player, goal banner) drawn on top of Rocket League on your own screen. Clicks go through it and the game keeps the focus. The game must be in borderless mode (*Settings → Video → Display mode*); in exclusive fullscreen RL-UI says so instead of touching the game. New **In game** page, `Ctrl+Alt+Shift+O` hotkey and `/api/action/toggle-ingame` for a Stream Deck.
- **Same data**: the matches, settings, themes and connections (OBS, Streamlabs, Twitch) of version 2 are picked up as they are, in the same folder (`%APPDATA%\RL-UI`). Version 2 updates itself to version 3, which replaces it in place: same folder, shortcuts, taskbar pin, start with Windows and entry in *Installed apps*. With the portable file, quit version 2 first: both use the same local port.
- **Unchanged**: OBS / Streamlabs overlays and their URLs, themes, theme editor and gallery, OBS / Streamlabs actions, Stream Deck URLs, hotkeys, text files, chat commands.
- **Updates**: installed, version 3 downloads new versions by itself (checked against their SHA-512 fingerprint) and installs them on *Restart to install*; the portable file tells you when one is out, with the link. The installer needs no administrator rights, and uninstalling keeps your data.

## 2.0.0

RL-UI V2 — stable release.

- **New identity**: one look for the whole app (turquoise and violet, Unbounded and Onest), light and dark themes following your system, a guided home page, a collapsible icon menu, help bubbles. Three new built-in themes: Signature, Minimal, Contrast.
- **Reliability**: every match now ends with a decision and its reason (counted, tracking paused, mode excluded, no winner, left early…). Coming back into a match you left corrects the result instead of counting it twice. New **Diagnostic** page: health check of each link (game, API, log, account, MMR, overlays), every match seen with the reason it was counted or not and a button to count it anyway, and a report to copy that holds no personal data.
- **Statistics**: the History tab becomes **Stats**. Overview of a period by game mode, MMR curve, streaks, win rate after a win or a loss, sessions compared with each other or with your average, a session summary as an image to share, CSV export.
- **Easier to set up**: **Add to OBS** on every overlay (one click once OBS is connected, or drag the button into OBS), a search box that finds any setting, settings sorted into three panes, a rebuilt Help page.
- **Theme editor**: create a theme with the mouse. Plates, texts, live values, images, last matches, win/loss bar; layers, alignment, undo/redo, preview in each match situation. A theme draws the counter and, if you want, the Boost counter (around the game's boost gauge), the alerts (one design, with elements shown per event: win, loss, overtime, streak, MVP), the recent matches, the session recap and the caster overlay (scorebug, players' boost, followed player with a photo or a default silhouette, goal banner, statfeed, final scoreboard). Themes made this way are data only: no CSS, no script (see docs/THEME-FORMAT.md).
- **Community gallery**: *Overlays → Gallery* lists the themes published on kydora.net/marketplace, with search, styles, favorites, likes, install counts, compatibility and a live preview. Every file is checked before it is installed. The **Share** button checks your theme and exports it for publishing; **Install in RL-UI** links on the website open the app on the theme (`rlui://`).

Not changed: the "Boost" counter keeps RL-UI's own look with every theme, unless the theme draws its own.

## 1.2.5

- **MMR estimate**: before RL-UI knows any real MMR value for you (for example when your party leader always starts the search), a match is now estimated at **±10** instead of ±12, closer to a real ranked match. Existing estimated matches are recalculated; real values don't change.

## 1.2.4

- **Themes for caster mode**: the caster overlay can use its own theme (Caster tab → Display → Look), or the same one as the other overlays.
- Built-in themes now style the caster overlay too: Neon (glowing outlines in the team colors), Gold & Black (square black plates, gold trim), and the Template shows a background image behind the scorebug, a tournament logo under it and an image behind the final scoreboard.
- New theme variables for the caster (`--round`, `--clock`, `--bug-shadow`) and free image slots; see docs/THEMES.md.

## 1.2.3

- **Twitch has its own tab** in the dashboard (connection, commands, cooldown).
- Chat commands are answered only in the channel of the connected Twitch account; the “Channel” field is gone.

## 1.2.2

- **New default alert sounds**, in a modern video game style: riser, impact and big synth chords. Shorter (1–2 s) and balanced with each other (the win streak sound is now clearly audible). Your own sounds and theme sounds still replace them.

## 1.2.1

- **New logo**: a TV-graphics plate with cut corners, upright “RL” and the two team colors, matching the new design (app icon, taskbar, Microsoft Store tiles).
- New GitHub banner.

## 1.2.0

- **New dashboard design**: a broadcast control-desk look (matte surfaces, readouts for numbers, status lights), a clearer settings page, Archivo font for the interface.
- **New stream overlays**: TV-style graphics (opaque plates with 45° cut corners, upright numbers, solid colors). Alerts are now a broadcast banner, with no more glows, rays, glitch or confetti. Built-in themes updated; new theme variables `--plate`, `--plate-line`, `--cut`.
- **Security**: passwords (OBS, Streamlabs) and the Twitch login are encrypted with Windows data protection, and websites open in your browser can no longer read RL-UI's live feed. See SECURITY.md.
- Switching tabs now starts at the top of the page.

## 1.1.2

- **MMR**: the real change after a match is now given to the right match. A match that ended more than 3 minutes before you queue again is always counted in the new value; only the one that just ended can still be missing (server delay).
- When your MMR moved much more than your tracked matches explain (matches played without RL-UI), RL-UI no longer puts the whole difference on one match: those matches keep their estimate (≈).
- Your existing history is recalculated with these rules on first launch.

## 1.1.1

- **Caster mode — statfeed**: plays (demolitions, saves, epic saves, hat tricks…) now show **one at a time** in the bottom-left corner, instead of piling up and disappearing together.
- Demolitions and saves are also detected from the players' stats when the game doesn't send its own statfeed.
- Checked against a real recorded Rocket League match.

## 1.1.0

- **Automatic updates**: the installed version downloads new versions in the background and offers “Restart to install” (the portable version shows a download link).
- **Twitch chat commands**: `!wl`, `!mmr`, `!last`, `!streak`, `!ot` and your own commands, answered in your chat with live stats. Login with a code on twitch.tv/activate, no bot to install.
- **Caster mode**: team logos and player photos (scorebug, spectated player card, final scoreboard).
- **Guided setup** on first launch: language, Rocket League connection, overlays in OBS, look (reopen it from Help).
- **Microsoft Store** package (signed by Microsoft once published), privacy policy.
- Installer in English and French.

## 1.0.0 — first public release

- **Automatic tracking** of wins, losses, overtimes, early leaves and forfeits through Rocket League's official Stats API (no mods, EAC-compatible).
- **Real MMR** read from the game log, with an instant estimate at the end of the match corrected automatically (+x in green, −x in red).
- **Overlays** for OBS and Streamlabs: counter (horizontal, vertical or next to the boost gauge), animated alerts with sounds (victory, defeat, overtime, OT won / lost, win streaks), recent matches, session recap.
- **Automatic actions** in OBS Studio or Streamlabs Desktop (show a source, switch scene).
- **Themes**: Classic, Neon, Gold & Black and a template with images; live customization (images, font, colors, sounds), install and share as .zip (see docs/THEMES.md).
- **Caster mode**: broadcast overlay for casting as a spectator (scorebug, Bo1 to Bo7 series counted automatically, every player's boost, spectated player, goal banner, statfeed, end-of-match scoreboard) with its own tab.
- **Languages**: app and overlays in English by default, French available (Settings → Language · Langue).
- **Stream Deck** URLs, global hotkeys, text files, full history.

## Betas (before 1.0.0)

- 0.3 beta: vertical and “Boost” layouts, Streamlabs actions, preparation for distribution.
- 0.2 beta: real MMR.
- 0.1 beta: first internal version (codename “Overtime Tracker”).
