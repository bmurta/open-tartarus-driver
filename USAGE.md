# Usage

**[English](#english)** | **[日本語](#japanese)**

---

<a name="english"></a>
## English

### 1. Prerequisites

- Razer Synapse must **not be running** (on both Tartarus Pro and Tartarus V2). Right-click its tray icon and quit (its background services can stay running, that's fine). If Synapse is running at the same time, it independently injects its own key bindings for the same input, causing double input.
- The [Interception](https://github.com/oblitum/Interception) driver (one-time setup — see "Known limitation / extra setup step" in `README.md`):
  - **Tartarus V2**: **REQUIRED**. Without Interception installed (and `interception.dll` placed next to `tartarus_driver.exe`), the driver still starts and lighting works, but it logs a warning and the V2's keys simply type their onboard defaults instead of your remaps.
  - **Tartarus Pro**: optional, but required to use D-pad/wheel/middle-click remapping and device-aware Hypershift (without it, the analog keys and Hypershift still work, though a real keyboard's Alt+Tab is blocked while running).
  - **Tartarus V2 Pro**: recommended. On firmware 1.2 the keypad also types its onboard keys next to your remaps (section 1.3); Interception blocks them. Without it everything else works.

### 1.2 Tartarus V2 notes

The driver supports both **Razer Tartarus Pro** (`PID 0x0244`) and **Razer Tartarus V2** (`PID 0x022B`) with the same executable, `config.toml` format, and `configui` page. At startup it auto-detects the connected device (logging `"Detected Razer Tartarus V2"` when a V2 is found).

The Tartarus V2 shares the exact same physical layout as the Pro (keys 01–19, thumb key 20, Hyperesponse thumb button, 8-way D-pad, scroll wheel), with the following hardware and driver differences:

- **Digital keys (no analog depth)**: The V2 uses digital mecha-membrane switches rather than analog optical switches. With Synapse closed, the V2 acts as a standard HID keyboard with onboard default bindings:
  - `key01`–`key05` = `1` `2` `3` `4` `5`
  - `key06`–`key10` = `Tab` `Q` `W` `E` `R`
  - `key11`–`key15` = `CapsLock` `A` `S` `D` `F`
  - `key16`–`key19` = `Shift` `Z` `X` `C`
  - `key20` (thumb key) = `Space`, Hyperesponse = `Alt`, D-pad = arrow keys
- **Interception is required for key remapping**: The driver remaps all 20 keys (across 3 layers with Hyper Shift), the D-pad, scroll wheel, and middle-click by intercepting them with the Interception kernel driver, suppressing the original onboard keystroke and sending the configured one (leaving any real keyboard or mouse untouched). Without Interception, the driver still runs (lighting works, and it logs a warning about Interception), but pressing keys on the V2 just types the onboard defaults above.
- **No auto-repeat when held**: Held keys on the V2 send a single key-down per physical press with no OS key-repeat flood, matching the Pro's behavior.
- **No sensitivity / actuation settings**: Because the V2 has no analog depth, actuation thresholds and live calibration do not apply — `configui` hides the sensitivity/calibration panel when a V2 is detected, and `[actuation]` in `config.toml` is ignored.
- **Lighting and layer indicator LEDs**: Main RGB lighting effects work the same as on the Pro. In addition, the side layer/keymap indicator LEDs are confirmed present and functional on the V2 (whereas they never lit on the Pro).
- **Synapse and anti-cheat**: Just like on the Pro, Synapse's GUI must be fully closed before running the driver, and the same anti-cheat caveats (section 7) apply equally.

### 1.3 Tartarus V2 Pro notes

The **Razer Tartarus V2 Pro** (`PID 0x02EB`, 2026) is a different design from the other two: **27 analog keys**, a **thumbstick** instead of the D-pad, **no scroll wheel**, and 3 thumb buttons (**Hypershift**, **Keymap Cycle**, **Profile Cycle**). Its protocol was worked out with the driver's own `probe` command on a real V2 Pro (firmware v1.0); the driver logs `"Detected Razer Tartarus V2 Pro"` when it finds one.

- **Analog keys, like the Pro**: at startup the driver switches the keypad into analog mode, reads each key's press depth and turns it into keystrokes with your actuation points (section 4 and the live calibration work the same way). When the driver quits, the keypad goes back to its normal mode.
- **Interception blocks the onboard keys**: keys, thumb buttons and thumbstick are all read directly over HID, but on firmware **1.2** the keypad keeps typing its onboard keymap while the driver runs (`` ` `` `1`–`5` / `Tab` `Q` `W` `E` `R` `T` / `CapsLock` `A` `S` `D` `F` `G` / `Shift` `Z` `X` `C` `V` / `Ctrl` `B` `I` `Space` — so keys 09/14/15/16 act as `W`/`A`/`S`/`D` on top of your remap). The driver blocks those keystrokes through Interception (`Tartarus V2 Pro typed scancode=... — blocked` in `logs/run.log`, once per key); a real keyboard is never touched. Without Interception, everything else still works.
- **Keys**: `key01`–`key27` are the 27 keys, numbered as printed on the keycaps. `key28` is the **Keymap Cycle** button and `key29` the **Profile Cycle** button — while the driver runs they don't switch onboard keymaps/profiles, they're ordinary keys (with layers and combos). The **Hypershift** button drives Hyper Shift (section 6).
- **Thumbstick** (`configui`'s Thumbstick panel, `[thumbstick]` in `config.toml`): **Analog** (default) leaves its input alone — to Windows and games it's an Xbox controller stick. **Keys** makes it hold keys like the old D-pad (default `W`/`S`/`A`/`D`, a diagonal holds two, and clicking the stick in sends `SPACE`), with an adjustable push threshold. In Keys mode, games that read controllers still see the stick as well.
  - **Left or right stick, and orientation** (Analog mode): out of the box the keypad reports the thumbstick as the controller's **right** stick, mounted turned (pushing it up reads as *right*). With firmware **1.2 or newer** (installed through Razer Synapse) the keypad itself can report it as the **left** stick — what most games move your character with — and **rotated**, so pushing up reads as up. Pick **Controller stick** and **Orientation** in the Thumbstick panel (`stick = "left"`, `orientation = "rotated"`); the driver writes them to the keypad's active onboard profile at startup and whenever you save, only when they differ, and they stay on the keypad after the driver quits (Razer Synapse / Synapse Web show and change the same settings). The default, *Keep the keypad's setting*, never writes anything. On older firmware these two settings are ignored (logged once).
  - Keys mode corrects for the keypad's orientation by itself, so pushing up presses the up key either way; **Extra rotation** (`rotate`) turns the directions further if you hold the keypad another way.
- **Not verified yet**: lighting effects and the layer indicator LED (the commands are sent the same way as on the other models; a failure is logged in `logs/run.log`), and the keycap numbering (taken from one press-every-key-in-order run — if a key acts as a different number, tell us).

### 1.5 Folder layout

Everything is resolved relative to wherever `tartarus_driver.exe` itself is — put it in any folder, and the rest lives alongside it:

```
your-folder\
├── tartarus_driver.exe    ← the driver
├── run-tray.bat           ← double-click for tray mode
├── interception.dll       ← copy this in yourself (see "Known limitation" in README.md); required for V2, optional for Pro
├── config.toml            ← optional; created by configui, or copy config.example.toml and edit it
├── config.example.toml
└── logs\
    └── run.log            ← created automatically the first time you run it
```

`config.toml` and `logs\run.log` don't need to exist beforehand — the driver creates/updates them on its own. `interception.dll` is the only one you have to place manually.

### 2. Running the driver

If you downloaded the pre-built exe from Releases, run it directly:

```powershell
.\tartarus_driver.exe          # no args: runs indefinitely until Ctrl+C (normal usage)
.\tartarus_driver.exe 30       # a number: runs that many seconds then exits (for testing)
.\tartarus_driver.exe tray     # no console window, runs from a system tray icon instead
```

Building from source instead, run the equivalent via cargo:

```powershell
cd tartarus_driver
cargo run --release
cargo run --release -- 30
cargo run --release -- tray
```

- The first line printed (and logged) at startup is always `tartarus_driver vX.Y.Z`, so you can confirm which version you're running (e.g. against the Releases page) without checking the exe's properties.
- On startup, it auto-detects whether a Tartarus Pro or Tartarus V2 is connected (on the Pro, it also sends the init command needed to stream analog data without Synapse).
- While running, pressing keys logs to stdout (and only to `logs/run.log` in `tray` mode). The actual disk write happens on its own background thread — logging never adds latency to key presses, D-pad/wheel remapping, or Hypershift, no matter how fast you press. `run.log` is also capped at ~5 MiB (it truncates and keeps going rather than growing forever), since `tray` mode is meant to be left running for days.
- With no arguments, it runs until Ctrl+C or the console window is closed. Unless force-killed (e.g. via Task Manager), any held key is automatically released on shutdown.
- **Double-clicking the exe from Explorer runs normal mode (no args)**, so a console window stays open — this is expected. To get `tray` mode instead, either run `tartarus_driver.exe tray` from a terminal, or double-click **`run-tray.bat`** (included in the release zip), which does the same thing.

#### System tray mode (`tray`)

```powershell
.\tartarus_driver.exe tray
```

- Detaches the console window at startup (when possible), so it can run in the background.
- Also starts configui's web server automatically (no need to launch `configui` separately).
- Right-click the tray icon for a menu: "Open settings (configui)", a grayed-out "Version: vX.Y.Z" line, "Check for updates (GitHub)", and "Quit". "Open settings" opens the browser where you can edit and save key assignments (applied automatically within about a second, same as normal mode — no restart needed). "Check for updates" just opens the public repo's Releases page in your browser — there's no automatic update check (no background network calls by design). "Quit" performs the same safe shutdown as Ctrl+C (releasing any held key, etc.) before exiting.
- **Start with Windows**: tick the box in the settings page's **Startup** panel to have the driver start in the tray every time you sign in (untick to stop). It applies immediately (no Save needed), needs no admin rights, and also shows up as "Tartarus Driver" in Task Manager → Startup apps, where you can switch it off too — the settings page notices that. It registers the copy of `tartarus_driver.exe` you are running, so after moving the folder, untick and tick it again.
- No console output — check `logs/run.log` instead.

#### Debug emulator (`emulate`), no hardware required

```powershell
.\tartarus_driver.exe emulate
```

Loads `config.toml` exactly like normal mode, but never touches HID, Interception, or the Razer control device — no Tartarus Pro or V2 needed at all. Useful for trying out a keymap/actuation change, or just poking at the hysteresis/Hypershift logic, when the device isn't at hand.

Type commands and press Enter:

| Command | Effect |
|---|---|
| `5` | tap key 5: DOWN then UP |
| `5 down` / `5 up` | hold / release key 5 |
| `5 140` | set key 5's raw depth directly to 140 (0-255) — handy for testing an exact `t_on`/`t_off` threshold |
| `hyper` | tap the Hyper Response button: press then release |
| `hyper down` / `hyper up` | hold / release the Hyper Response button |
| `help` | show the command list again |
| `quit` | exit (also releases any key still held) |

It sends real `SendInput` keystrokes just like normal mode, so whatever window has focus will actually receive them — keep focus on a scratch window (Notepad, etc.) while trying it out, not something you don't want to type into.

### 3. Changing key assignments

Key assignments live in `config.toml` (repo root). If it doesn't exist, the driver falls back to the built-in placeholder keymap (same content as `config.example.toml`).

Two ways to edit it:

#### Using the browser config UI (`configui`) — recommended

```powershell
cd tartarus_driver
cargo run --release -- configui
```

Open the URL shown in the console (`http://127.0.0.1:7878/`) in your browser. You'll see pickers for the 20 keys (Default/Layer1/Layer2 each), a "Hyper Shift" panel (mode/switch style/layer count/modifier key), the D-pad, the wheel, and middle-click — pick the keys you want and click "Save". Each key picker has a small category dropdown next to it ("Basic" or "Media Control") to narrow the list before picking the actual key. The 20 keys also have a modifier dropdown in front (`—`, `Ctrl+`, `Shift+`, `Alt+`, `Ctrl+Shift+`, ...) for sending a key combo — see "Key combos" below.

The page itself has a language switcher (top right, English/日本語). Switching it re-translates the page immediately and is saved right away (independent of the "Save" button below) — it's remembered the next time you open `configui`, in `config.toml`'s `[configui]` section. Defaults to English.

**Notes**:
- `configui` is not the driver itself — it's only a config editor. It never reads HID data or sends keystrokes.
- Saving overwrites `config.toml` wholesale. If `tartarus_driver` is already running, it picks up the change automatically within about a second — no restart needed.
- It's easiest to close the config page (Ctrl+C) before running the normal driver (running both at once is harmless — `configui` just waits as a web server — but keeping them separate avoids confusion).

#### Editing `config.toml` directly

Copy `config.example.toml` to `config.toml` and edit the values. Valid key names (case-insensitive):

- Single digits: `"0"`–`"9"`
- Single letters: `"A"`–`"Z"`
- Function keys: `"F1"`–`"F24"`
- D-pad directions: `"LEFT"` / `"UP"` / `"RIGHT"` / `"DOWN"`
- Others: `"SPACE"` `"ENTER"` `"TAB"` `"ESCAPE"` `"GRAVE"` (the `` ` `` key left of `1`; `` "`" `` works too) `"BACKSPACE"` `"LSHIFT"` `"RSHIFT"` `"LCTRL"` `"RCTRL"` `"LALT"` `"RALT"` `"HOME"` `"END"` `"PAGEUP"` `"PAGEDOWN"` `"INSERT"` `"DELETE"`

An unrecognized key name falls back to the built-in default for that one key, with a warning in `logs/run.log` (the driver never crashes over this).

#### Key combos (Ctrl/Shift/Alt + key)

Any of the main keys (in any layer) can send a key combo: put one or more modifiers in front of the key name, joined by `+`:

```toml
[keys.default]
key02 = "CTRL+1"
key03 = "ALT+1"
key04 = "CTRL+SHIFT+F5"
```

- Modifiers are `CTRL`, `SHIFT` and `ALT` (any order, case-insensitive; `configui` saves them as `CTRL+SHIFT+ALT+key`). The left-hand Ctrl/Shift/Alt keys are sent.
- The combo is **held** while you hold the keypad key, exactly like pressing it on a keyboard: modifiers go down, then the key; on release the key goes up, then the modifiers. So holding a combo key and pressing another key meanwhile gives that key the modifier too (hold `CTRL+1`, press a key mapped to `3` → Ctrl+3).
- Two keys that share a modifier can be held together: releasing one keeps the modifier down for the other. Hyper Shift's modifier-key mode and keys mapped to `LCTRL`/`LSHIFT`/`LALT` share it the same way.
- Combos are only for the main keys (`key01`…) — the D-pad, wheel, middle-click, thumbstick and Hyper Shift's modifier key take a single key. Media keys can't have modifiers in `configui`.
- With **Target windows** (§6.5), a combo sent to a *background* window only works if that program reads modifiers from its window messages. Test it first: `tartarus_driver sendto Wow.exe CTRL+1`.

### 4. Adjusting sensitivity (actuation point) — Tartarus Pro only

> **Tartarus Pro only**: The Tartarus V2 uses digital switches with no analog depth. When a V2 is detected, `configui` hides the sensitivity and live calibration panel, and the `[actuation]` section in `config.toml` is ignored.

Use configui's "Sensitivity" panel, or `config.toml`'s `[actuation]` section, to change the depth at which a key registers as ON (`t_on`) and OFF (`t_off`) — raw 0-255 values, default `t_on=100`/`t_off=80`. `t_off` must be less than `t_on`; a combination that violates this falls back to the built-in defaults for both. This has no effect on responsiveness (it's just a threshold — the cost of the comparison itself doesn't change).

### 5. Changing lighting (LED)

Configure via configui's "Lighting (LED)" panel, or `config.toml`'s `[lighting]` section.

```toml
[lighting]
effect = "static"       # none (don't change) | off | static | breathing | spectrum | wave | reactive
color = "FF6A00"         # RRGGBB hex, used by static/breathing/reactive
brightness = 255         # 0-255
wave_direction = "left"  # left | right, used by wave
reactive_speed = 2       # 1-4, used by reactive
```

With `effect = "none"` (the default, same as omitting the section), the driver never sends any lighting command, leaving the device's current state untouched (whatever effect was last set is stored on the device itself). Any other value gets (re-)sent once every time the driver starts (no effect on responsiveness — it's sent once or twice at startup, unrelated to the key-input main loop). Lighting effects work identically on both the Tartarus Pro and Tartarus V2.

**Hardware verification status (2026-07-21)**: `off`/`static`/`spectrum` visually confirmed. `breathing`/`wave`/`reactive` use the same command shape so likely work, but aren't individually confirmed yet. If it doesn't light up as expected, check for a `Lighting: ...` line in `logs/run.log`, and whether `WARNING: failed to send lighting ...` appears. Per-key individual color control is not implemented.

### 6. Hyper Shift (the "Hyper Response" thumb button)

**New in v1.0.5**: what the "Hyper Response" thumb button (next to the D-pad, labeled "D" in Razer's manual) does is now configurable via `config.toml`'s `[hypershift]` section (or `configui`'s "Hyper Shift" panel):

| `mode` | Effect |
|---|---|
| `"layer_switch"` (default) | The button switches which of `[keys.default]`/`[keys.layer1]`/`[keys.layer2]` is active — see `switch_style` below for exactly how |
| `"modifier_key"` | Layer switching is disabled entirely; the button just sends `modifier_key` (default `LALT`) on press/release, like any other key |

When `mode = "layer_switch"`, `switch_style` controls the trigger behavior:

| `switch_style` | Effect |
|---|---|
| `"momentary"` (default, original v1.0.0-v1.0.4 behavior) | Held selects Layer1, released returns to Default. Always exactly 2 layers — `layer_count` is ignored |
| `"toggle"` | Every press advances one layer, wrapping around (`layer_count = 2`: Default ↔ Layer1; `layer_count = 3`: Default → Layer1 → Layer2 → Default → …). Release does nothing |

While a non-Default layer is active, Alt itself is never sent to the OS (the button physically sends an Alt keycode, which the driver deliberately intercepts to detect the press/release — regardless of `mode`/`switch_style`).

**Fixed 2026-07-21**: this Alt detection used to be implemented with a `WH_KEYBOARD_LL` hook that couldn't tell which keyboard an Alt press came from, so a real keyboard's Alt (Alt+Tab, Alt+F4, etc.) also stopped reaching the OS while the driver ran. It's now unified with the same Interception-based device-aware handling used for the D-pad — **only the Tartarus's own Alt (Hyper Response) is affected; a real keyboard's Alt+Tab etc. is untouched** (confirmed on real hardware).

**Known limitation (only when Interception isn't installed)**: if the Interception driver isn't available, the driver automatically falls back to the old `WH_KEYBOARD_LL` hook on the Pro (on the V2, Interception is required for key remapping as well). In that case device discrimination isn't possible, so the "real keyboard's Alt gets blocked too" limitation returns (look for `falling back to the hook-based Hypershift detection` in the startup log). If there's no reason not to, installing Interception (see `README.md`) is recommended.

### 6.5 Target windows (send keys only to specific windows, even in the background)

Turn this on in `configui`'s **Target Windows** panel (or `config.toml`'s `[targeting]` section) to make the keypad type only into chosen windows — for example, keep controlling World of Warcraft with the Tartarus while you read a guide in your browser. Your real keyboard is never affected. While it's on:

| Situation | Where each Tartarus key goes |
|---|---|
| None of the listed windows is open | The focused window, as usual (as if this were off) |
| A listed window is the one you're in | That window, the normal way (`SendInput`) |
| A listed window is open but you're in another window | Straight to the listed window in the background; the window you're in gets nothing |

- **Program** is the file name (`Wow.exe`), compared case-insensitively. To tell apart programs with the same file name, add the folder: every World of Warcraft edition runs a `Wow.exe` titled "World of Warcraft", so use `_retail_\Wow.exe` or `_forever_\Wow.exe` (or the full path) to target just one. **Window title contains** optionally narrows it further. Pick from **Add an open window…** to fill a row in automatically.
- **Broadcast** off (default): each key goes to one window — the focused target if you're in one, otherwise the target you used most recently. Broadcast on: every matching window gets every key.
- **Tray menu → "Target windows only"** switches it on/off without opening the settings page (greyed out until at least one window is listed).
- Media/volume keys always work system-wide, regardless of this setting.

**Limitations** (how Windows works, not something this driver can change): a background window only reacts if the program reads keys from its window messages — World of Warcraft does, but most modern shooters (Raw Input/DirectInput) ignore keys while unfocused. Shift/Ctrl/Alt combinations may not register in a background window. A program running as administrator only receives keys if Tartarus Driver also runs as administrator (`logs/run.log` says so). Anti-cheat (section 7) applies here too.

**Try a program first** — this sends one key to a program's windows after a 3-second pause, so you can click into another window first:

```powershell
.\tartarus_driver.exe sendto                      # list open windows (program, title, full path)
.\tartarus_driver.exe sendto Wow.exe 1            # tap "1" in every Wow.exe window
.\tartarus_driver.exe sendto _forever_\Wow.exe 1  # just the WoW Forever edition
```

> **Broadcast and World of Warcraft**: Blizzard's rules forbid software that copies one keypress to several game clients ("input broadcasting"), with warnings, suspensions or permanent bans as the penalty — this covers every Blizzard WoW edition. Sending keys to a single background WoW window is not broadcasting, but whether Blizzard is fine with it is your call.

### 7. Anti-cheat-protected games

Some games ignore this driver's input entirely, or refuse to launch while it's running — **confirmed on real hardware**: Valorant (Riot Vanguard) works fine, Apex Legends (Easy Anti-Cheat) does not accept any input from this driver. Administrator privileges don't change this. The cause is intentional anti-cheat behavior, not a bug in this driver: `SendInput` (how this driver, and virtually every remapping/macro tool, sends keystrokes) carries an OS-level "synthetic input" signal that some anti-cheat engines specifically detect and discard; third-party kernel drivers like Interception have also been reported to trigger some engines' launch-block checks. There is no reliable workaround for an EAC-protected title — this is deliberate anti-cheat design (see README's "Known limitation" section for more detail, including an account-risk note). Don't reach for a hardware adapter or virtual-controller-based workaround instead — that's not a safe substitute either, and for some titles it's a bannable-by-policy device regardless of whether it's technically detected (e.g. Apex Legends' Respawn explicitly bans Cronus Zen/Titan Two-class adapters as of March 2026, permanently and without appeal). If a specific game doesn't respond to this driver, this is almost certainly why — it's not worth spending time debugging further.

### 8. Troubleshooting

| Symptom | Check |
|---|---|
| Analog keys do nothing (Pro) | Confirm Synapse's GUI is really closed (`Get-Process \| Where ProcessName -match 'Razer\|Synapse'` should show no GUI-looking process). Unplugging/replugging the device can also help |
| V2 keys type `1`/`2`/`3`/`Tab`/`Q`… instead of my remaps | Interception is not installed or `interception.dll` is missing next to `tartarus_driver.exe`; check `logs/run.log` for a `WARNING` mentioning Interception, and follow the setup steps in `README.md`'s "Known limitation / extra setup step" |
| V2 Pro keys do my remap **and** something else (keys 09/14/15/16 move like `W`/`A`/`S`/`D`) | The keypad's onboard keymap leaking through (firmware 1.2). Check `logs/run.log` for a `WARNING` mentioning Interception: either it isn't installed, or it has no free keyboard slot for the keypad (happens after unplugging/replugging or a firmware update — restart Windows) |
| Keys work in Notepad/most apps but not in one specific game | Likely that game's anti-cheat blocking synthetic input — see section 7 above. Not fixable from this driver's side |
| D-pad/wheel still act as native arrow keys/scroll too (double input) | Check the startup log for `WARNING: interception.dll could not be loaded` or `Interception::new() returned None`. The former usually means the kernel driver is installed but `interception.dll` itself wasn't copied next to `tartarus_driver.exe` (step 4 in README's "Known limitation") — this is easy to miss since the kernel driver install alone doesn't produce any error, just this fallback |
| Saved in `configui` but nothing changed | Wait ~1s — the running driver picks up `config.toml` changes automatically. Check `logs/run.log` for `config.toml reloaded` (or a `WARNING: ... keeping the previous settings` if the file has a syntax error) |
| No tray icon in `tray` mode | Check `logs/run.log` for `[tray] WARNING: ...` (window class registration / window creation / icon add failure). Right after an Explorer restart, try relaunching `tray` |
| Some keys in `config.toml` stay at their default | Check `logs/run.log` for `WARNING: config.toml [...] is not a recognized key name`. See section 3 above for valid key names |
| A real keyboard/mouse started behaving oddly | Interception/the hook only ever targets the Tartarus Pro, V2 or V2 Pro's hardware ID (VID `0x1532` / PID `0x0244`, `0x022B` or `0x02EB`) — fail-open by design. If this still happens, it's a bug; please save `logs/run.log` for investigation |
| Lighting was configured but nothing changes | Check `logs/run.log` for a `Lighting: effect set to "..."` line (if missing, `[lighting]`'s `effect` is still `"none"`, or the config wasn't loaded). A `WARNING: failed to send lighting ...` means the HID write itself failed |

---

<a name="japanese"></a>
## 日本語

### 1. 前提条件

- Razer Synapseは**起動していないこと**(Tartarus Pro / Tartarus V2共通)。タスクトレイのアイコンを右クリックして終了しておく(バックグラウンドサービス自体は残っていて問題ない)。同時に動いていると、Synapse自身も同じ入力に対して独自のキー割り当てを注入するため、二重入力になる。
- [Interception](https://github.com/oblitum/Interception)ドライバのセットアップ(初回のみ。手順は`README.md`の「既知の制約 / セットアップ追加手順」を参照):
  - **Tartarus V2**: **必須**。Interceptionがインストールされていない(または`interception.dll`が`tartarus_driver.exe`の隣に置かれていない)場合、ドライバ自体は起動しライティングも動くが、ログに警告が出力され、V2のキーを押してもリマップされず本体の初期割り当てがそのまま入力される。
  - **Tartarus Pro**: 任意。ただし十字キー・ホイール・ホイールクリックのリマップと、デバイス判別付きのHypershiftを使うには必要(未インストールでもアナログキーとHypershift自体は動くが、動作中は実キーボードのAlt+Tabがブロックされる)。
  - **Tartarus V2 Pro**: 推奨。ファームウェア1.2では、キーパッドがリマップとは別にオンボードのキーも入力してしまう(1.3節)。Interceptionがそれをブロックする。無くてもそれ以外は動作する。

### 1.2 Tartarus V2 についての補足

本ドライバは、同じ実行ファイル・同じ`config.toml`形式・同じ`configui`画面で **Razer Tartarus Pro** (`PID 0x0244`) と **Razer Tartarus V2** (`PID 0x022B`) の両方に対応する。起動時に接続されている機種を自動検出し、V2が見つかった場合はログに `"Detected Razer Tartarus V2"` と記録される。

Tartarus V2はProと全く同じ物理配列(キー01〜19、サムキー20、Hyperesponseサムボタン、8方向D-pad、スクロールホイール)を持つが、ハードウェア仕様およびドライバの動作に以下の違いがある:

- **デジタルキー(アナログ深度なし)**: V2はアナログ光学スイッチではなく、デジタルのメカメンブレンスイッチを採用している。Synapseを終了した状態では、V2は通常のHIDキーボードとして振る舞い、オンボードの既定キーを送出する:
  - `key01`〜`key05` = `1` `2` `3` `4` `5`
  - `key06`〜`key10` = `Tab` `Q` `W` `E` `R`
  - `key11`〜`key15` = `CapsLock` `A` `S` `D` `F`
  - `key16`〜`key19` = `Shift` `Z` `X` `C`
  - `key20`(サムキー) = `Space`、Hyperesponse = `Alt`、D-pad = 矢印キー
- **キーリマップにはInterceptionが必須**: ドライバはInterceptionカーネルドライバでこれらを捕捉し、元のオンボードキー入力を抑止した上で設定されたキーを送出することで、全20キー(3レイヤー・ハイパーシフト対応)・D-pad・ホイール・中クリックをリマップする(同時に接続された実キーボードやマウスには影響しない)。Interceptionが無い場合でもドライバは起動しライティングは動作する(Interceptionに関する警告がログに出る)が、V2のキーを押すと上記のオンボード既定キーがそのまま入力される。
- **長押し時のオートリピート抑止**: V2でキーを押しっぱなしにした場合も、OSのキーリピートによる連打にはならず、Proと同じく1回の押下につき1回のキーダウンのみが送信される。
- **感度(アクチュエーションポイント)設定なし**: V2にはアナログ深度が存在しないため、感度設定やライブキャリブレーションは対象外となる。V2検出時は`configui`の感度/キャリブレーションパネルが非表示になり、`config.toml`の`[actuation]`セクションは無視される。
- **ライティングとレイヤーインジケータLED**: メインのRGBライティングエフェクトはProと同様に動作する。さらに、側面のレイヤー(キーマップ)インジケータLEDはV2実機で存在・点灯が確認されている(Proでは点灯しなかった部分)。
- **Synapseとアンチチート**: Proと同様、起動前にSynapseのGUIを完全終了しておく必要があり、アンチチートに関する制約(7節)も同様に適用される。

### 1.3 Tartarus V2 Pro についての補足

**Razer Tartarus V2 Pro**(`PID 0x02EB`、2026年)は他の2機種とは別設計: **アナログキー27個**、十字キーの代わりに**サムスティック**、**スクロールホイールなし**、親指ボタン3つ(**Hypershift**・**キーマップ切替**・**プロファイル切替**)。プロトコルは実機のV2 Pro(ファームウェア v1.0)でドライバ自身の `probe` コマンドを使って解析した。検出時には `"Detected Razer Tartarus V2 Pro"` とログに出る。

- **Proと同じアナログキー**: 起動時にキーパッドをアナログモードに切り替え、各キーの押し込み深度を読み取って、設定したアクチュエーションポイントでキー入力に変換する(4章とライブキャリブレーションも同様に使える)。ドライバ終了時には通常モードに戻る。
- **オンボードキーはInterceptionでブロック**: キー・親指ボタン・サムスティックはすべてHID経由で直接読み取るが、ファームウェア**1.2**ではドライバ動作中もキーパッドがオンボードキーマップを入力し続ける(`` ` `` `1`〜`5` / `Tab` `Q` `W` `E` `R` `T` / `CapsLock` `A` `S` `D` `F` `G` / `Shift` `Z` `X` `C` `V` / `Ctrl` `B` `I` `Space` — つまりキー09/14/15/16はリマップに加えて`W`/`A`/`S`/`D`としても動く)。ドライバはこの入力をInterceptionでブロックする(`logs/run.log`にキーごとに1回`Tartarus V2 Pro typed scancode=... — blocked`と出る)。実キーボードには一切触れない。Interceptionが無くてもそれ以外は動作する。
- **キー**: `key01`〜`key27` が27個のキー(キーキャップの番号どおり)。`key28` は**キーマップ切替**ボタン、`key29` は**プロファイル切替**ボタン。ドライバ動作中はオンボードのキーマップ/プロファイルを切り替えず、普通のキーとして使える(レイヤー・コンボ対応)。**Hypershift**ボタンはハイパーシフト(6章)を操作する。
- **サムスティック**(`configui`の「サムスティック」パネル、`config.toml`の`[thumbstick]`): **アナログ**(既定)は入力に手を加えない — Windowsやゲームからは Xbox コントローラーのスティック。**キー**にすると旧十字キーのようにキーを押し続ける(既定は `W`/`S`/`A`/`D`、斜めなら2つ、押し込みで `SPACE`)。反応する倒し量は調整可能。キーモードでも、コントローラーを読むゲームにはスティックがそのまま見える。
  - **左右のスティックと向き**(アナログモード): 出荷時のキーパッドはサムスティックをコントローラーの**右**スティックとして報告し、取り付けの向きのまま(上に倒すと「右」)。ファームウェア**1.2以降**(Razer Synapse でインストール)なら、キーパッド自体が**左**スティック(多くのゲームのキャラクター移動)として、**回転**(上に倒すと上)で報告できる。サムスティックパネルの**コントローラーのスティック**と**向き**で選ぶ(`stick = "left"`、`orientation = "rotated"`)。ドライバは起動時と保存時に、値が違うときだけキーパッドのアクティブなオンボードプロファイルに書き込み、ドライバ終了後もキーパッドに残る(Razer Synapse / Synapse Web でも同じ設定を確認・変更できる)。既定の「キーパッドの設定のまま」は何も書き込まない。古いファームウェアではこの2つは無視される(ログに1回記録)。
  - キーモードはキーパッドの向きを自動で補正するので、どちらの向きでも上に倒せば上のキーになる。キーパッドを別の向きで持つ場合は**追加の回転**(`rotate`)で方向をさらに回せる。
- **未検証**: ライティング効果とレイヤーインジケータLED(他機種と同じ方法でコマンドを送る。失敗は `logs/run.log` に記録される)、キーキャップの番号付け(全キーを順に押した1回の記録に基づく — 番号がずれているキーがあれば知らせてほしい)。

### 1.5 フォルダ構成

すべてのファイルは`tartarus_driver.exe`自身の場所を基準に解決される。どこのフォルダに置いてもよく、必要なものは全部その隣に並ぶ:

```
好きなフォルダ\
├── tartarus_driver.exe    ← 本体
├── run-tray.bat           ← ダブルクリックでtrayモード起動
├── interception.dll       ← 手動でコピーする(README.mdの「既知の制約」参照)。V2では必須、Proでは任意
├── config.toml            ← 任意。configuiで作成するか、config.example.tomlをコピーして編集
├── config.example.toml
└── logs\
    └── run.log            ← 初回起動時に自動作成
```

`config.toml`と`logs\run.log`は事前に用意しなくてよい(ドライバが自動で作成・更新する)。手動で用意が必要なのは`interception.dll`だけ。

### 2. ドライバを起動する

Releasesからビルド済みexeをダウンロードした場合は、直接実行する:

```powershell
.\tartarus_driver.exe          # 引数なし: Ctrl+Cを押すまで無期限に動く(通常の使い方)
.\tartarus_driver.exe 30       # 数字を渡すとその秒数だけ動いて自動終了(テスト用)
.\tartarus_driver.exe tray     # コンソール窓を出さず、タスクトレイアイコンで動かす
```

ソースからビルドする場合は、cargo経由で同等のコマンドを実行する:

```powershell
cd tartarus_driver
cargo run --release
cargo run --release -- 30
cargo run --release -- tray
```

- 起動時に最初に表示・記録される行は必ず`tartarus_driver vX.Y.Z`なので、exeのプロパティを確認しなくても、今動いているバージョンをReleasesページと照合できる。
- 起動時にTartarus ProとTartarus V2のどちらが接続されているかを自動判別する(Proの場合は、Synapseなしでアナログデータを流すための初期化コマンドも自動送信する)。
- 実行中はキーを押すとログが標準出力(`tray`モードでは`logs/run.log`のみ)に出る。実際のディスク書き込みは専用のバックグラウンドスレッドで行われるため、どれだけ速くキーを押しても、キー入力・十字キー/ホイールのリマップ・Hypershiftの反応速度にログ処理が影響することはない。`run.log`自体も約5MiBで頭出しして書き続ける仕組み(無限に肥大化しない)なので、`tray`モードで何日も動かし続けても問題ない。
- 引数なしの場合はCtrl+Cを押すか、コンソール窓を閉じるまで動き続ける。強制終了(タスクマネージャーでの「タスクの終了」など)でない限り、終了時に押しっぱなしのキーがあれば自動的に離す処理が入る。
- **エクスプローラーからexeをダブルクリックすると、引数なしの通常モードで起動する**ため、コンソール窓が出たままになるのは正常な動作。`tray`モードにしたい場合は、ターミナルから`tartarus_driver.exe tray`を実行するか、リリースzipに同梱されている**`run-tray.bat`**をダブルクリックする(同じ動作をする)。

#### タスクトレイモード (`tray`)

```powershell
.\tartarus_driver.exe tray
```

- 起動時にコンソール窓を自動的に切り離す(可能な場合)ので、バックグラウンドで動かせる。
- 同時に`configui`のWebサーバーも自動で起動している(別途`configui`を起動する必要はない)。
- タスクトレイのアイコンを右クリックすると「Open settings (configui)」「Version: vX.Y.Z」(グレー表示、クリック不可)「Check for updates (GitHub)」「Quit」のメニューが出る(メニューは英語表記)。「Open settings」でブラウザが開き、そのままキー割り当てを編集・保存できる(通常起動時と同様、約1秒以内に自動反映される。再起動不要)。「Check for updates」は公開リポジトリのReleasesページをブラウザで開くだけで、自動での更新チェックは行わない(バックグラウンドでの通信は一切しない設計)。「Quit」を選ぶと、Ctrl+Cと同じ安全な終了処理(押しっぱなしキーの解放など)を行ってから終了する。
- **Windows起動時の自動開始**: 設定画面の**スタートアップ**パネルのチェックを入れると、サインインのたびにタスクトレイで自動起動する(外すと停止)。変更は即座に反映され(保存ボタン不要)、管理者権限も不要。タスクマネージャー → スタートアップ アプリにも「Tartarus Driver」として表示され、そちらからもオフにできる(設定画面はその状態も反映する)。登録されるのは今動いている`tartarus_driver.exe`なので、フォルダを移動した場合はチェックを外して入れ直すこと。
- ログはコンソールに出ないため`logs/run.log`を確認する。

#### デバッグ用エミュレータ (`emulate`)、実機不要

```powershell
.\tartarus_driver.exe emulate
```

通常モードと同じく`config.toml`を読み込むが、HID・Interception・Razerコントロールデバイスには一切触れない — Tartarus ProやV2が手元になくても動く。キーマップ/感度設定を変えて試したいときや、ヒステリシス・Hypershiftのロジックだけ触って確認したいときに使う。

コマンドを入力してEnter:

| コマンド | 効果 |
|---|---|
| `5` | key5をタップ(DOWN→UP) |
| `5 down` / `5 up` | key5を押しっぱなし/離す |
| `5 140` | key5の生の深度を直接140(0-255)に設定 — `t_on`/`t_off`のしきい値ちょうどをテストしたいときに便利 |
| `hyper` | Hyper Responseボタンをタップ(押して離す) |
| `hyper down` / `hyper up` | Hyper Responseボタンを押しっぱなし/離す |
| `help` | コマンド一覧を再表示 |
| `quit` | 終了(押しっぱなしのキーがあれば解放してから終了) |

通常モードと同じく本物の`SendInput`キー入力を送るため、その時フォーカスされているウィンドウに実際にキーが入力される。試す間はメモ帳など、打ち込まれても困らないウィンドウにフォーカスを置いておくこと。

### 3. キー割り当てを変える

`config.toml`(リポジトリルート)にキー割り当てが書かれている。存在しない場合はビルトインのプレースホルダーキーマップ(`config.example.toml`と同じ内容)にフォールバックする。

編集方法は2つ:

#### ブラウザ設定画面(`configui`)を使う — 推奨

```powershell
cd tartarus_driver
cargo run --release -- configui
```

コンソールに表示されるURL(`http://127.0.0.1:7878/`)をブラウザで開く。20個のキー(通常レイヤー・Layer1・Layer2それぞれ)、「ハイパーシフト」パネル(モード・切替方式・レイヤー数・修飾キー)、十字キー、ホイール、ホイールクリックのピッカーが並んでいるので、割り当てたいキーを選んで「保存」を押す。各キーピッカーには「基本」「メディア操作」のカテゴリ選択が付いており、先にカテゴリを絞ってから実際のキーを選べる。20個のキーには、キーの組み合わせ(コンボ)を送るための修飾キー選択(`—`・`Ctrl+`・`Shift+`・`Alt+`・`Ctrl+Shift+`…)も先頭に付いている(下の「キーの組み合わせ」参照)。

ページ右上に言語切り替え(English/日本語)がある。切り替えるとその場でページ全体が翻訳され、即座に保存される(下の「保存」ボタンとは独立)。次回`configui`を開いたときも覚えている(`config.toml`の`[configui]`セクションに記録)。既定は英語。

**注意点**:
- `configui`はドライバ本体ではない。設定画面を出すだけで、HID読み取りやキー送信は一切行わない。
- 保存すると`config.toml`を丸ごと書き換える。`tartarus_driver`が既に動いている場合、約1秒以内に自動で変更を反映する(再起動は不要)。
- 設定画面は終了(Ctrl+C)してから、通常起動のドライバを動かす、という順番が分かりやすい(同時に動かしても害はないが、`configui`側は単にWebサーバーとして待機するだけ)。

#### `config.toml`を直接編集する

`config.example.toml`をコピーして`config.toml`にリネームし、値を書き換えてもよい。使える値(キー名)は以下のいずれか(大文字小文字は区別しない):

- 数字1文字: `"0"`〜`"9"`
- アルファベット1文字: `"A"`〜`"Z"`
- ファンクションキー: `"F1"`〜`"F24"`
- 十字キー用: `"LEFT"` / `"UP"` / `"RIGHT"` / `"DOWN"`
- その他: `"SPACE"` `"ENTER"` `"TAB"` `"ESCAPE"` `"GRAVE"`(`1`の左の`` ` ``キー。`` "`" ``でも可) `"BACKSPACE"` `"LSHIFT"` `"RSHIFT"` `"LCTRL"` `"RCTRL"` `"LALT"` `"RALT"` `"HOME"` `"END"` `"PAGEUP"` `"PAGEDOWN"` `"INSERT"` `"DELETE"`

存在しないキー名を書いた場合、そのキーだけビルトインの既定値にフォールバックし、`logs/run.log`に警告が出る(ドライバが落ちることはない)。

#### キーの組み合わせ(Ctrl/Shift/Alt + キー)

メインキー(どのレイヤーでも)には、キー名の前に修飾キーを`+`でつないで書くと、キーの組み合わせ(コンボ)を割り当てられる:

```toml
[keys.default]
key02 = "CTRL+1"
key03 = "ALT+1"
key04 = "CTRL+SHIFT+F5"
```

- 修飾キーは`CTRL`・`SHIFT`・`ALT`(順番自由、大文字小文字は区別しない。`configui`は`CTRL+SHIFT+ALT+キー`の順で保存する)。送信されるのは左側のCtrl/Shift/Alt。
- キーパッドのキーを押している間、コンボは**押されたまま**になる。キーボードで押すのと同じで、修飾キー→キーの順に押し、離すときはキー→修飾キーの順に離す。そのため、コンボのキーを押したまま別のキーを押すと、そのキーにも修飾キーが掛かる(`CTRL+1`を押したまま`3`のキーを押す → Ctrl+3)。
- 同じ修飾キーを使う2つのキーは同時に押せる。片方を離しても、もう片方のために修飾キーは押されたまま。ハイパーシフトの修飾キーモードや、`LCTRL`/`LSHIFT`/`LALT`を割り当てたキーも同じように共有する。
- コンボはメインキー(`key01`…)のみ。十字キー・ホイール・中クリック・サムスティック・ハイパーシフトの修飾キーは単一のキーのみ。`configui`ではメディアキーに修飾キーを付けられない。
- **送信先ウィンドウ**(§6.5)で*バックグラウンド*のウィンドウに送るコンボは、そのプログラムがウィンドウメッセージから修飾キーを読む場合のみ効く。まず`tartarus_driver sendto Wow.exe CTRL+1`で試すこと。

### 4. 感度(アクチュエーションポイント)を変える — Tartarus Proのみ

> **Tartarus Pro専用**: Tartarus V2はデジタルスイッチでありアナログ深度を持たないため、V2検出時は`configui`の感度・ライブキャリブレーションパネルは非表示となり、`config.toml`の`[actuation]`セクションは無視される。

`configui`の「感度」パネル、または`config.toml`の`[actuation]`セクションで、キーがONと判定される深さ(`t_on`)とOFFと判定される深さ(`t_off`)を変更できる(0-255の生値、既定は`t_on=100`/`t_off=80`)。`t_off`は`t_on`より小さい値にする必要があり、この制約に違反する組み合わせは両方ともビルトインの既定値にフォールバックする。反応速度には影響しない(この設定は「どのくらい押し込んだら反応するか」のしきい値であり、判定処理自体の負荷は変わらない)。

### 5. ライティング(LED)を変える

`configui`の「ライティング (LED)」パネル、または`config.toml`の`[lighting]`セクションで設定する。

```toml
[lighting]
effect = "static"       # none(変更しない) | off | static | breathing | spectrum | wave | reactive
color = "FF6A00"         # RRGGBB 16進数、static/breathing/reactiveで使用
brightness = 255         # 0-255
wave_direction = "left"  # left | right、waveで使用
reactive_speed = 2       # 1-4、reactiveで使用
```

`effect = "none"`(既定・セクション省略時も同じ)の場合、ドライバはライティングコマンドを一切送信せず、デバイス側の現在の状態(前回設定した効果は本体に保存されている)をそのまま維持する。それ以外を指定すると、ドライバ起動時に毎回そのコマンドを送信する(反応速度への影響なし — 起動時に1〜2回送るだけで、キー入力のメインループとは無関係)。ライティングエフェクトはTartarus ProとTartarus V2のどちらでも同様に動作する。

**実機検証状況(2026-07-21)**: `off`/`static`/`spectrum`は目視確認済み。`breathing`/`wave`/`reactive`は同じコマンド形状のため動作する可能性が高いが未個別確認。期待通りに光らない場合は`logs/run.log`の`Lighting: ...`行、および`WARNING: failed to send lighting ...`が出ていないか確認。per-key単位で1キーずつ違う色を指定する機能は未実装。

### 6. ハイパーシフト(「Hyper Response」ボタン)

**v1.0.5で新規**: 本体左上の「Hyper Response」ボタン(D-padの隣、Razer公式の名称は"D")の動作は、`config.toml`の`[hypershift]`セクション(または`configui`の「ハイパーシフト」パネル)で設定できるようになった:

| `mode` | 動作 |
|---|---|
| `"layer_switch"`(既定) | このボタンで`[keys.default]`/`[keys.layer1]`/`[keys.layer2]`のどれが有効かを切り替える — 詳細は下の`switch_style`を参照 |
| `"modifier_key"` | レイアウト切替は一切行わず、ボタンの押下/解放時に`modifier_key`(既定`LALT`)をそのまま送信する、通常のキーと同じ動作になる |

`mode = "layer_switch"`のとき、`switch_style`で切替方式を選べる:

| `switch_style` | 動作 |
|---|---|
| `"momentary"`(既定・v1.0.0〜v1.0.4までと同じ挙動) | 押している間はLayer1、離すと通常レイヤーに戻る。常に2レイアウトのみ — `layer_count`は無視される |
| `"toggle"` | 押すたびに1レイヤーずつ進み、末尾で先頭に戻る(`layer_count = 2`: 通常⇔Layer1、`layer_count = 3`: 通常→Layer1→Layer2→通常→…)。離す動作は何もしない |

通常レイヤー以外が有効な間、Alt自体はOSに送られない(元のボタンがAltキーコードを送る仕様のため、押下/解放の検知には使うが`mode`/`switch_style`によらず意図的にブロックしている)。

**2026-07-21修正**: 以前はこのAlt検知がソースデバイスを判別しない`WH_KEYBOARD_LL`フックで実装されていたため、`tartarus_driver`が動いている間は実キーボードのAlt(Alt+Tab、Alt+F4等)も一緒にOSに届かなくなる問題があった。現在はD-pad同様Interception経由のデバイス判別処理に統一されており、**Tartarus本体のAlt(Hyper Response)だけが対象になる。実キーボードのAlt+Tab等は影響を受けない**(実機確認済み)。

**既知の制約(Interception未インストール時のみ)**: Interceptionドライバが利用できない場合に限り、Proでは旧`WH_KEYBOARD_LL`フックへ自動的にフォールバックする(V2ではキーリマップ自体にもInterceptionが必須)。この場合はデバイス判別ができないため、上記の「実キーボードのAltも道連れでブロックされる」制約が復活する(起動時ログに`falling back to the hook-based Hypershift detection`と出ていれば該当)。Interceptionを未インストールのままにする理由がなければ、`README.md`の手順でインストールしておくことを推奨。

### 6.5 送信先ウィンドウ(特定のウィンドウだけにキーを送る・バックグラウンドでも)

`configui`の**送信先ウィンドウ**パネル(または`config.toml`の`[targeting]`セクション)でオンにすると、キーパッドの入力が指定したウィンドウだけに送られる — 例えば、ブラウザで攻略サイトを読みながらTartarusでWorld of Warcraftを操作し続けられる。本物のキーボードには一切影響しない。オンの間は:

| 状況 | Tartarusの各キーの送り先 |
|---|---|
| 指定ウィンドウがどれも開いていない | いつも通り操作中のウィンドウ(オフと同じ) |
| 操作中のウィンドウが指定ウィンドウ | そのウィンドウに通常の方法(`SendInput`)で |
| 指定ウィンドウは開いているが、別のウィンドウを操作中 | バックグラウンドの指定ウィンドウへ直接。操作中のウィンドウには届かない |

- **プログラム**はファイル名(`Wow.exe`、大文字小文字は区別しない)。同じファイル名のプログラムを区別するにはフォルダを付ける: World of Warcraftはどのエディションも「World of Warcraft」というタイトルの`Wow.exe`なので、一方だけを対象にするには`_retail_\Wow.exe`や`_forever_\Wow.exe`(またはフルパス)を指定する。**ウィンドウタイトルに含む文字**で任意にさらに絞り込める。**開いているウィンドウを追加…**から選ぶと行が自動で入力される。
- **ブロードキャスト**オフ(既定): 各キーは1つのウィンドウへ — 操作中のウィンドウが送信先ならそこ、そうでなければ最後に使った送信先。オン: 一致するすべてのウィンドウに全キーを送る。
- **トレイメニュー →「Target windows only」**で設定画面を開かずにオン/オフできる(ウィンドウが1つも登録されていない間はグレー表示)。
- メディア/音量キーはこの設定に関係なく常にシステム全体に効く。

**制約**(Windowsの仕組みによるもので、本ドライバでは変えられない): バックグラウンドのウィンドウが反応するのは、ウィンドウメッセージからキーを読むプログラムだけ — World of Warcraftは対応しているが、最近のFPSの多く(Raw Input/DirectInput)は非アクティブ中のキーを無視する。Shift/Ctrl/Altとの組み合わせはバックグラウンドのウィンドウでは効かない場合がある。管理者として実行中のプログラムには、Tartarus Driverも管理者として実行しないと送れない(`logs/run.log`に表示される)。アンチチート(7章)もここに当てはまる。

**まずプログラムで試す** — 3秒待ってから(その間に別のウィンドウをクリックしておく)、プログラムのウィンドウにキーを1回送る:

```powershell
.\tartarus_driver.exe sendto                      # 開いているウィンドウ一覧(プログラム・タイトル・フルパス)
.\tartarus_driver.exe sendto Wow.exe 1            # すべてのWow.exeウィンドウに「1」を送る
.\tartarus_driver.exe sendto _forever_\Wow.exe 1  # WoW Foreverエディションだけ
```

> **ブロードキャストとWorld of Warcraft**: Blizzardの規約では、1回のキー入力を複数のゲームクライアントに複製するソフト(インプット・ブロードキャスト)が禁止されており、警告・アカウント停止・永久BANの対象になる — BlizzardのすべてのWoWエディションが対象。バックグラウンドの1つのWoWウィンドウに送るのはブロードキャストではないが、Blizzardがそれを認めるかどうかは自己判断で。

### 7. アンチチート導入済みのゲームについて

一部のゲームでは本ドライバの入力が全く効かない、またはドライバを動かしたままだとゲーム自体が起動しないことがある — **実機で確認済み**: Valorant(Riot Vanguard)は問題なく動作するが、Apex Legends(Easy Anti-Cheat)は本ドライバからの入力を一切受け付けない。管理者権限にしても変わらない。これは本ドライバの不具合ではなく、意図的なアンチチートの仕様: `SendInput`(本ドライバ、および事実上全てのリマップ/マクロツールが使うキー送信の仕組み)にはOSレベルで「合成された入力」であることを示す情報が付随しており、一部のアンチチートエンジンはこれを検知して意図的に無視する。Interceptionのようなサードパーティ製カーネルドライバ自体が、一部のエンジンの起動ブロック判定のトリガーになったという報告もある。EAC保護下のタイトルに対する確実な回避策は無い(意図的なアンチチート設計のため。詳細とアカウントリスクについての注意はREADME.mdの「既知の制約」参照)。ハードウェア変換アダプタや仮想コントローラー方式への切り替えも安全な代替にはならない — 技術的に検知されるかどうかとは別に、一部のタイトルでは検知有無を問わずポリシーとしてこの種のデバイスを禁止している(例: Apex LegendsはRespawnが2026年3月よりCronus Zen/Titan Two系アダプタを恒久・異議申し立て不可のBAN対象と明言)。特定のゲームだけ本ドライバに反応しない場合、ほぼ確実にこれが原因であり、それ以上デバッグしても解決しない。

### 8. トラブルシューティング

| 症状 | 確認すること |
|---|---|
| アナログキーが何も反応しない(Pro) | Synapseのタスクトレイアイコンが本当に閉じているか確認(`Get-Process \| Where ProcessName -match 'Razer\|Synapse'`でGUIプロセスが出ないこと)。デバイスの抜き差しも有効な場合がある |
| V2のキーがリマップされず`1`/`2`/`3`/`Tab`/`Q`…のまま入力される | Interceptionがインストールされていないか、`interception.dll`が`tartarus_driver.exe`の隣に置かれていない。`logs/run.log`にInterceptionに関する`WARNING`が出ていないか確認し、`README.md`の「既知の制約 / セットアップ追加手順」に従ってセットアップする |
| V2 Proのキーがリマップ**以外の動作もする**(キー09/14/15/16が`W`/`A`/`S`/`D`のように移動する) | キーパッドのオンボードキーマップが漏れている(ファームウェア1.2)。`logs/run.log`にInterceptionに関する`WARNING`が出ていないか確認: 未インストールか、キーパッド用のキーボード枠が空いていない(抜き差しやファームウェア更新の後に起きる — Windowsを再起動する) |
| メモ帳など大抵のアプリでは動くが特定のゲームだけ反応しない | そのゲームのアンチチートが合成入力をブロックしている可能性が高い — 上記7を参照。本ドライバ側での解決策は無い |
| 十字キー/ホイールが元の矢印キー・スクロールとしても動いてしまう(二重入力) | 起動時ログに`WARNING: interception.dll could not be loaded`または`Interception::new() returned None`と出ていないか確認。前者は多くの場合、カーネルドライバは入っているが`interception.dll`自体が`tartarus_driver.exe`と同じフォルダにコピーされていない状態(README「既知の制約」の手順4)。カーネルドライバのインストールだけではエラーが出ないため見落としやすい |
| `configui`で保存したのに反映されない | 約1秒待つ — 動作中のドライバは`config.toml`の変更を自動で拾う。`logs/run.log`に`config.toml reloaded`(構文エラーがある場合は`WARNING: ... keeping the previous settings`)が出ているか確認 |
| `tray`モードでタスクトレイにアイコンが出ない | `logs/run.log`に`[tray] WARNING: ...`が出ていないか確認(ウィンドウクラス登録・ウィンドウ作成・アイコン追加のいずれかの失敗)。Explorerの再起動直後などは再度`tray`を起動し直す |
| `config.toml`の一部のキーだけ既定値のままになる | `logs/run.log`に`WARNING: config.toml [...] は認識できないキー名です`が出ていないか確認。使えるキー名の一覧は本ファイルの3節を参照 |
| 実キーボード/実マウスの動きが変になった | Interception/フックはTartarus Pro・V2・V2 Pro(VID `0x1532` / PID `0x0244`・`0x022B`・`0x02EB`)のハードウェアID一致だけを対象にしている(fail-open設計)。それでも問題が起きた場合はバグなので、`logs/run.log`を保存して調査する |
| ライティングを設定したのに光り方が変わらない | `logs/run.log`に`Lighting: effect set to "..."`が出ているか確認(出ていなければ`[lighting]`の`effect`が`"none"`のまま、または設定が読み込まれていない)。`WARNING: failed to send lighting ...`が出ていればHID書き込み自体が失敗している |

