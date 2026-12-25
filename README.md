# Zouwu 驺吾

> **English** | [简体中文](README.zh-CN.md)

A tiny mythical beast that lives in the corner of your desktop. Hover it and it unfolds a
ring of bubbles — QR scanner, clipboard history, whatever commands you wire onto it.
Idle cost is **0.3% of one core and ~17 MB RSS**, because there is no webview and no
GPU: just a layered Win32 window painted with a CPU rasterizer.

<p align="center">
  <img src="assets/screenshots/preview.gif" width="340" alt="Hovering the beast unfolds its bubble ring">
</p>

<p align="center">
  <img src="assets/screenshots/skins/1-procedural.png" width="104" alt="Zouwu drawn in code">
  <img src="assets/screenshots/skins/2-zouwu-ink.png" width="104" alt="Ink Zouwu">
  <img src="assets/screenshots/skins/3-zouwu-paper.png" width="104" alt="Origami Zouwu">
  <img src="assets/screenshots/skins/4-zouwu-paper-2.png" width="104" alt="Origami Zouwu 2">
</p>
<p align="center">
  <img src="assets/screenshots/skins/5-zouwu-rubick.png" width="104" alt="Archmage">
  <img src="assets/screenshots/skins/6-zouwu-juggernaut.png" width="104" alt="Juggernaut">
  <img src="assets/screenshots/skins/7-zouwu-shadowfiend.png" width="104" alt="Shadow Fiend">
</p>
<p align="center">
  <sub><b>Seven official skins</b> — code-drawn · ink · origami · origami 2 · archmage ·
  juggernaut · shadow fiend. Right-click the beast to switch; the current one is outlined.</sub>
</p>

<p align="center">
  <a href="https://github.com/magicyang876/zouwu/releases"><img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078D4"></a>
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.80%2B-dea584">
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue">
  <img alt="No webview" src="https://img.shields.io/badge/webview-none-success">
</p>

Zouwu (驺吾) is a beast from the *Classic of Mountains and Seas* (《山海经》): "a rare
creature, big as a tiger, five-colored, its tail longer than its body; ride it and you
travel a thousand li a day." This app borrows the shape, not the theology: a small
five-colored creature sitting on your desktop, one hover away from the things you do
a hundred times a day.

---

## Features

Everything below is implemented and wired in the current build — no placeholder bubbles
that only write a log line, that was a deliberate cull.

**The widget**

| | |
|---|---|
| Always-on-top layered window | Borderless, transparent, per-pixel alpha, not in the taskbar, click-through outside the beast |
| Blink & breathe | Idle animation on a deadline scheduler; **no frame is drawn when nothing moves** |
| Bubble ring | 150 ms hover (or a click) unfolds N bubbles with a spring curve, 24 ms stagger, slow orbital float |
| Drag & remember | Drag anywhere; position survives restarts; if the screen layout changes and the beast ends up off-screen, it walks back by itself |
| Tray + hotkey + single instance | `Alt+Space` summons it; closing the window only hides it; a second launch wakes the first one |

**Built-in actions**

- **QR scan** (`Ctrl+Alt+Q`) — grabs the whole virtual desktop (multi-monitor), scans it,
  shows every code found in its own window; click a row to copy.
- **Clipboard history** (`Ctrl+Alt+V`) — text only, persisted to disk, deduplicated,
  capped at 100 entries. Type to search (space = AND, IME-friendly), `↑`/`↓`/`PgUp`/`PgDn`/wheel
  to navigate, `Enter` to paste, `Delete` to remove.
- **Translate** (Windows, `Alt+D`) — reads the selection in a separate process via UI Automation
  and translates it immediately; if unavailable, it tries Ctrl+C. This overwrites the clipboard
  and does not restore its previous contents. Malformed clipboard text is rejected. Some editors copy
  the current line with no selection, and clipboard history may retain copied text. Copied text is
  translated automatically even when its owner cannot be verified; another app writing to the clipboard
  at the same time could cause its contents to be sent instead. Text containing Han characters defaults
  to English, other text to Chinese; Japanese and mixed text can be misclassified.
  Free MyMemory supports English ↔ Chinese, 500 bytes per request, or configure an OpenAI-compatible
  model, or select Bilibili Index-Translate (no API key; 9B streaming API, with the final translation shown when complete). The window uses the Windows interface font, scales with the display DPI, and closes with Esc.
  **The source text is sent immediately to the selected service**; do not select secrets.
- **Program launcher** (`Ctrl+Alt+Space`, or tray → *Launcher…*) — a Flow-Launcher-ish search
  box over the Start Menu: every `.lnk` under both Start Menu roots, ranked by name match then
  path. Type to filter (space = AND), `↑`/`↓` to pick, `Enter` to start it. Rescanned on every
  open, so a just-installed app shows up immediately. Add `[launcher] dirs` to search extra
  folders (portable tools, your own shortcut stash) on top of the Start Menu.
- **Launcher custom commands** — `[[launcher.commands]]` in `config.toml` binds a keyword to a
  script: typing it runs the script and shows its output as the *first* row above the normal
  matches; `Enter` copies that text and closes. `pw` → a fresh password, `date` → today's date,
  whatever `cmd /C` can print.
- **Custom command bubbles** — add a bubble that runs any program/command; per-bubble global
  hotkeys; reorder and disable items independently.

**Desktop quality of life**

- **Eye care** — an amber overlay immediately painted across the whole virtual desktop; click-through, never
  steals focus, re-raised whenever a new top-most window appears.
- **Alt-drag windows** — hold `Alt` and drag any window; `Alt`+double-click toggles maximize;
  `Alt`+wheel up maximizes, down restores. Can be switched off.
- **Change the OS font** — tray → *System font…* rewrites Windows' own menu, message-box,
  status-bar and desktop-icon fonts (title bars are deliberately left alone), with an optional
  admin-only global substitution for apps that hard-code `Segoe UI`. It snapshots before every
  write, restores in one click and exports a `.reg`.

**Looks and language**

- Themes as TOML overlays (built-in warm and night), skins as directories of PNG layers,
  `.zwskin` single-file skin packages with strict validation, import/export from the tray.
- Seven official skins shipped: the procedural one, 水墨驺吾 (ink-wash, a round head
  splashed in pale ink with one Big Dipper star on its brow), 折纸驺吾 (one folded sheet — pure flat
  facets, no gradients), 折纸驺吾 2 (a sitting folded cat: pointed ears, cream muzzle, two
  front paws, curled tail), 大魔导 (a floating robed mage: hooded head with glowing slit
  eyes, horns curving up from the temples, jewelled browband, staff with a gem, a few shards
  hovering around him) and 剑圣 (a masked swordsman: an ivory mask down to two ember-lit eye
  slits, horns sweeping out from the temples, crimson coat with a gold obi, a katana slanting
  across the body, embers drifting around him), and 影魔 (a near-black demon: bone horns
  curving up, a soul-green crack down the chest and two angry slit eyes, a bone ribcage, tattered
  membranes on the shoulders, soul-fire licking up along the flanks, the lower body tapering
  into three tongues of smoke). **Right-click the pet** for a quick skin list;
  the current one is outlined.
- Chinese / English with Fluent, switchable at runtime; `language = "auto"` follows the system.
- UI text can follow **the Windows UI font** (Settings → Appearance). Off by default: an
  English system hands back a face with no Chinese glyphs, so it stays opt-in — when it is on,
  the panel names the resolved font and warns if that font cannot render Chinese.

### Not there yet

Screenshot & annotation, OCR, color picker, pomodoro, scriptable plugins and
auto-update are **planned, not shipped**. The launcher only sees the Start Menu (no portable
`.exe`, no UWP), and the ring only ever contains features that actually work.

---

## Bitwarden launcher

Install the official Bitwarden CLI (`bw`), then add this to `%APPDATA%\zouwu\config.toml`:

```toml
[launcher.bitwarden]
enabled = true
keyword = "bw"
executable = "bw" # or an absolute path to bw.exe
```

Exit the running Zouwu first (it is single-instance), then in PowerShell run `bw login` once,
`$env:BW_SESSION = bw unlock --raw`, and launch the installed `zouwu.exe` from that same shell.
Type `bw github` in the launcher, select a login and press Enter to copy its password.
The session stays in memory, is not written to configuration, and is not passed to other launched apps.
If the session expires or the CLI vault is locked, unlock again and restart Zouwu. The CLI session
is separate from the browser or desktop app. Results may reveal account names and usernames.

Zouwu excludes its private copies from its own clipboard history. On Windows it marks them as excluded
from Windows clipboard history and cloud sync. Third-party clipboard managers may ignore this marker;
Wayland has no equivalent universal marker. Passwords remain in the system clipboard until replaced.

## Install

Download `zouwu-<version>-win64.zip` from [Releases](https://github.com/magicyang876/zouwu/releases)
(~1.9 MB) and unzip. Double-click `zouwu.exe` — that's it.

```powershell
# Optional: start-menu entry + "Apps & features" uninstall entry
.\zouwu.exe --install

# Uninstall (keeps your config)
.\zouwu.exe --uninstall

# Uninstall and wipe config / skins / logs
.\zouwu.exe --uninstall --purge
```

There is no MSI, no installer wizard and no admin prompt — the portable zip and the
`--install` flag cover everything an installer would do, and one less installer is one
less binary to sign.

**Requires** Windows 10/11 x64. There is **no code signature**, so SmartScreen may say
"unknown publisher" — check the SHA-256 printed next to the release.

Your data:

```
%APPDATA%\zouwu\config.toml      settings (saved and applied on write, no restart)
%APPDATA%\zouwu\skins\           skins (imported .zwskin files unpack here)
%APPDATA%\zouwu\themes\          custom color themes
%APPDATA%\zouwu\history.toml     clipboard history
%APPDATA%\zouwu\logs\zouwu.log   log (rotating, 2 MB x 3) — look here first
```

---

## Build from source

The project is pinned to `stable-x86_64-pc-windows-gnu` (see `rust-toolchain.toml`) and
uses `rust-lld`, so it builds without a Visual Studio installation. MSVC works too — the
only difference is how the icon resource gets linked.

```bash
cargo run --release -p zouwu-app        # run the widget
cargo test --workspace                  # 271 unit tests, zero external fixtures
cargo fmt --all --check
```

Handy while iterating (no desktop needed — these render offscreen to PNG):

```bash
cargo run -p zouwu-ui --example offscreen        # collapsed / expanded / hi-DPI frames
cargo run -p zouwu-ui --example settings_shot    # all settings pages, 1x and 2x
cargo run --release -p zouwu-ui --example bench  # per-frame cost model
ZOUWU_PERF=1 cargo run --release -p zouwu-app    # report actual FPS every 60 frames
```

Ship it as a zip — the exe alone is the whole distribution:

```bash
cargo build --release -p zouwu-app        # -> target/release/zouwu.exe
```

---

## Configuration

Everything lives in `%APPDATA%\zouwu\config.toml` and hot-reloads on save — a broken file is
reported and skipped, never applied. Roughly:

```toml
schema_version = 9

[general]
language = "auto"          # "zh-CN" | "en-US" | "auto"
hotkey = "Alt+Space"
start_on_boot = false

[appearance]
theme = "zouwu-warm"
skin = "zouwu-ink"
os_font = false            # true = use the Windows UI font

[eye_care]
enabled = false
strength = 35              # 0..100

[alt_drag]
enabled = true

[clipboard]
enabled = true
limit = 100

# Model translation. The key is read from the named environment variable, never from
# this file; leave api_key_env = "" for a local model that needs no Authorization.
# service sets the initial dropdown choice; bilibili uses its built-in endpoint and no key.
[translation]
enabled = true
hotkey = "Alt+D"
service = "mymemory"       # "mymemory" | "model" | "bilibili"
endpoint = "https://api.openai.com/v1/chat/completions"
model = ""                # required when service = "model"
api_key_env = "OPENAI_API_KEY"

[launcher]
enabled = true
hotkey = "Ctrl+Alt+Space" # no UI row for this one; edit it here
dirs = ["D:\\Tools"]        # extra folders to pick .lnk shortcuts from (recursive, 6 deep)

# One entry = one keyword. Typing it runs the command; its stdout becomes the first row
# (Enter copies it). Matching is on the whole first word, case-insensitive.
# The command goes through `cmd /C`, so no `|`, `"`, `$` or `%` — put anything fancier in
# a .cmd/.ps1 file and point `command` at it (a file path is spawned directly).
[[launcher.commands]]
keyword = "pw"
command = "powershell -NoProfile -Command [Convert]::ToBase64String([guid]::NewGuid().ToByteArray()).Substring(0,16)"
[[launcher.commands]]
keyword = "date"
command = "powershell -NoProfile -Command Get-Date -Format yyyy-MM-dd"

[interaction]
hover_delay_ms = 150
collapse_delay_ms = 250
expand_on_summon = false

[ring]
radius = 112.0             # distance from the beast to the bubble centers
bubble_radius = 24.0
max_per_ring = 8
orbit_start_deg = -90.0

# One entry = one bubble, in ring order.
[[ring.items]]
id = "builtin.qrcode"
enabled = true
hotkey = "Ctrl+Alt+Q"

[[ring.items]]
id = "custom.1"
enabled = true
hotkey = "Ctrl+Alt+E"
label = "Editor"
command = "notepad.exe"
```

For model translation, provide the full chat completions URL (HTTPS unless local). Set the
named key environment variable before starting Zouwu; restart the single running instance after
changing environment variables. Translation configuration changes apply to newly opened windows.
The dark card-style translation window groups source, service, target and result, and enables copying when a result is available.

Most of this also has a UI: the settings panel is a second real window (five pages:
General / Interaction / Appearance / Skins / About) with **no save button** — changes apply
and are written immediately.

---

## How it works

```
crates/zouwu-core      domain: geometry, spring animation, ring layout, config schema,
                       themes, skins, i18n, clipboard model, QR glue
crates/zouwu-platform  Win32: layered window, tray, global hotkeys, clipboard, autostart,
                       GDI text, single instance, Alt-drag hook, install, rotating log
crates/zouwu-ui        rasterization (tiny-skia), scene painting, settings panel,
                       clipboard / QR / skin-picker windows
crates/zouwu-app       assembly, main loop, CLI (--install / --uninstall / --version)
crates/iconres         build-time COFF resource object so the exe carries its icon
```

Four decisions explain most of the codebase:

1. **No webview, no GPU.** A transparent, click-through, non-activating window with
   per-pixel alpha is exactly what `UpdateLayeredWindow` + a CPU rasterizer does well, and
   what a webview does badly. Release exe: ~7 MB, no runtime to install.
2. **Event-driven frames.** Rendering is scheduled by deadline with an adaptive frame rate:
   20 fps when breathing, 60 fps while you interact, **0 frames when idle**.
   Measured idle: 0.31% of one core, 3.4–5 fps, ~17.7 MB RSS — and 0 ms of CPU in the 15 s
   after hiding to the tray.
3. **The system font stack, not a font library.** Parsing CJK fonts in-process cost 879 MB
   RSS; GDI text brings it to 23 MB.
4. **Poll the cursor instead of trusting hit-testing.** Layered windows do not reliably
   receive mouse messages, so input is sampled on a 16 ms (inside) / 100 ms (outside) beat.

Each of those started as a wrong assumption. The author keeps 61 decision records alongside
the code (context, decision, cost, and what was measured afterwards) — that log stays private.
What is public is [`docs/architecture.md`](docs/architecture.md): the layer diagram, the life of
a frame, the skin format, the performance numbers. Start there if you would rather have the map
than the history. Release notes are in [`CHANGELOG.md`](CHANGELOG.md).

---

## Contributing

Issues and PRs are welcome. Before sending a patch:

```bash
cargo test --workspace && cargo fmt --all --check
```

If the change alters behavior, explain the *why* in the commit message or PR description —
the reasoning is what future readers need, and "why" ages better than "what". Windows-only
code belongs in `zouwu-platform` behind a trait; `zouwu-core` and `zouwu-ui` must stay
platform-neutral so a macOS/Linux port stays possible.

## Follow along

The author also writes about other things on WeChat — notes, tools, small experiments.
Nothing to do with this repository. Scan if you read Chinese:

<p align="center">
  <img src="assets/wechat.png" width="220" alt="WeChat official account QR code">
</p>

## License

Code is dual-licensed under either of [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at your option. Artwork and skins under `assets/` are
CC BY 4.0 unless noted otherwise. The QR code in `assets/wechat.png` points at the author's
WeChat account and is not part of the licensed artwork.