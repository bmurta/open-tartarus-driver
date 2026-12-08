# Changelog

**[English](#english)** | **[日本語](#japanese)**

---

<a name="english"></a>
## English

### Unreleased

- **Added**: **Razer Tartarus V2 Pro** (`PID 0x02EB`) support. Its protocol was reverse-engineered on a real V2 Pro with the new `tartarus_driver probe` command (a guided session that records everything the keypad sends; logs to `logs/probe.log`). The driver switches the keypad into analog mode (the same command as the Tartarus Pro's unlock, on the V2 Pro's own control interface) and reads its **27 analog keys** directly over HID — actuation points, per-key overrides and live calibration work as on the Pro (the V2 Pro's 16-bit depth is scaled to the same 0-255 range). The **Hypershift** button drives Hyper Shift; **Keymap Cycle** and **Profile Cycle** become ordinary remappable keys (`key28`/`key29`). The **thumbstick** gets a new `[thumbstick]` section / `configui` panel: `analog` (default — left alone as an Xbox controller stick) or `keys` (held direction keys like a D-pad, 8-way, plus a click key, with adjustable push threshold and extra rotation). In analog mode the keypad can report the stick as the controller's **left or right stick**, and **rotated** so pushing up reads as up (`stick` / `orientation`) — settings stored on the keypad itself (firmware 1.2+), found by recording Razer Synapse Web's USB traffic; the driver writes them only when they differ, and by default leaves them alone. Keys mode corrects for the keypad's orientation automatically. Interception is recommended on the V2 Pro (see the next entry). Keymaps now have 29 entries (`key21`–`key29` are only used by the V2 Pro); existing `config.toml` files load unchanged, and the Tartarus Pro and V2 behave exactly as before. Lighting and the layer indicator LED are sent the same way as on the other models but are not yet verified on the V2 Pro.
- **Added**: the `` ` `` key (left of `1`) as a key you can map to: `"GRAVE"` in `config.toml` (`` "`" `` works too), shown as `` ` (GRAVE) `` in `configui`'s key list. It also works in combos (`"CTRL+GRAVE"`).
- **Fixed**: on the Tartarus V2 Pro with firmware 1.2, every key also typed the keypad's own onboard key next to your remap — keys 09/14/15/16 moved your character like `W`/`A`/`S`/`D`, key08 typed `Q` as well as its remap, and so on (firmware 1.0 didn't do this). The driver now blocks every keystroke the V2 Pro types by itself through the Interception driver, so only your keymap reaches Windows; a real keyboard is never touched. Without Interception, or when it has no free keyboard slot for the keypad (after unplugging/replugging or a firmware update, until Windows restarts), a startup `WARNING` says the onboard keys will leak; everything else keeps working.
- **Added**: **key combos** for the 20 main keys. A key can now send a key held together with Ctrl, Shift and/or Alt — `key02 = "CTRL+1"`, `key03 = "ALT+1"`, `key04 = "CTRL+SHIFT+F5"` in `config.toml`, or the new modifier dropdown in front of each key in `configui`. The combo is held for as long as the keypad key is held, like on a keyboard (modifiers down, then the key; on release the key, then the modifiers). Two held keys sharing a modifier keep it down until both are released, and the same goes for Hyper Shift's modifier-key mode and keys mapped to `LCTRL`/`LSHIFT`/`LALT`. Works on both the Tartarus Pro and the V2; plain key names mean exactly what they did before, so existing `config.toml` files are unaffected. `tartarus_driver sendto <program> CTRL+1` tests whether a background window accepts combos. The D-pad, wheel, middle-click and Hyper Shift's modifier key still take a single key.
- **Fixed**: in the Hyper Shift fallback used when the Interception driver isn't installed, the driver's own injected Alt (from Hyper Shift's modifier-key mode, or now an `ALT+` combo) was caught by its own Alt hook and blocked/treated as the Hyper Response button. The driver now tags the keys it sends and the hook lets those through.
- **Added**: **Target windows** (`[targeting]` in `config.toml`, "Target Windows" panel in `configui`, "Target windows only" in the tray menu). When on, the keypad's keys go only to the listed windows — straight to them in the background if you're in another window, the normal way if you're in one of them, and as usual if none is open. Windows are matched by program (`Wow.exe`, or with a folder such as `_forever_\Wow.exe` to pick one World of Warcraft edition) and optionally by title text. `broadcast = true` sends every key to all matching windows (note Blizzard forbids input broadcasting in WoW). Off by default; with it off, every key is sent exactly as before. New `tartarus_driver sendto <program> <key>` command lists open windows and tests whether a program accepts background keys. Background delivery only works with programs that read keys from window messages (World of Warcraft does; most modern shooters don't) — see `USAGE.md` §6.5.
- **Added**: Razer Tartarus V2 (`PID 0x022B`) support alongside the Razer Tartarus Pro (`PID 0x0244`). Unlike the analog Tartarus Pro, the V2's 20 main keys (`key01`–`key20`) are digital and emit standard HID keyboard keystrokes (`1`–`5`, `Tab`/`Q`/`W`/`E`/`R`, `CapsLock`/`A`/`S`/`D`/`F`, `Shift`/`Z`/`X`/`C`, thumb `Space`), so the driver intercepts and remaps them through the Interception kernel driver — **Interception is required on the V2** (still optional on the Pro). Held keys send one key-down per physical press (no auto-repeat), matching the Pro. Both models share the exact same `config.toml` format and `configui` web page (`[keys.*]`, `[hypershift]`, `[dpad]`, `[wheel]`, `[middle_click]`, `[lighting]`, and `[layer_indicator]` all work identically); on the V2, `[actuation]` is ignored and `configui` hides the analog sensitivity / live calibration panel. The 3 side layer-indicator LEDs (`[layer_indicator]`) are confirmed present and working on the V2 (driven with transaction ID `0xFF`). Tartarus Pro behavior is completely unchanged.
- **Fixed**: lighting commands (effect, brightness, layer indicator LED) are now sent one at a time, waiting for the device to confirm each one. Previously they were sent back to back, and the device could silently drop one while still busy with the previous — found on a real Tartarus V2, where the layer indicator LED command was ignored whenever `[lighting]` was also configured. A command the device rejects now logs a real `WARNING` instead of a false success line.
- **Fixed**: holding the Hyper Response thumb button no longer acts like repeated presses. Windows auto-repeats the held button (it's an Alt key to Windows), and every repeat used to count as a new press — in `switch_style = "toggle"` mode, holding it for about a second cycled through the layers. Only real press/release edges count now (found during Tartarus V2 hardware testing; affects the Pro the same way).
- **Changed**: English is now the main language everywhere outside the docs' Japanese sections: the tray menu ("Open settings (configui)", "Version: vX.Y.Z", "Check for updates (GitHub)", "Quit"), all console/log messages, and the error messages `configui` shows when a save is rejected. `configui`'s Japanese page translation is still available from its language switcher.
- **Added**: an app icon — a dark keypad tile with a lit key and thumb pad. It's the tray icon (replacing Windows' generic application icon), the icon Explorer/Start Menu show for `tartarus_driver.exe` and its shortcuts, and `configui`'s browser-tab favicon. Source: `tartarus_driver/assets/icon.ico` / `icon.svg`, regenerated with `assets/make_icon.py`.
- **Added**: a **Start with Windows** switch in `configui`'s new Startup panel. It applies immediately, uses the per-user Windows sign-in startup list (no admin rights), shows up as "Tartarus Driver" in Task Manager → Startup apps, and reflects it if you switch it off there. The `.exe` now also carries version info ("Tartarus Driver" + version), which is the name Windows shows there and in the file's Properties.
- **Fixed**: in `tray` mode, `configui`'s settings page could go down until the next restart. Tray mode detaches from its console, but the process kept the old (closed) console handle numbers as its output handles. Windows reuses closed handle numbers, so a later log write could hit an unrelated handle, fail and crash the thread that wrote it (first seen when the page refused a request from another website). Output now goes to `NUL` in tray mode, logging can no longer crash a thread, and any crash is written to `logs/run.log`.
- **Fixed (docs)**: corrected the Tartarus V2 USB Product ID in `research.md` (`0x022B`, not `0x0217`).

### v1.0.7

- **Fixed**: mapping a key to `LSHIFT`/`RSHIFT`/`LCTRL`/`RCTRL`/`LALT`/`RALT` could be misread by games that read raw scan codes instead of virtual-key codes — confirmed on real hardware: `LSHIFT` arrived in Valorant as `RSHIFT`, and `RSHIFT` didn't register at all. These six keys now send the correct hardware scan code explicitly instead of relying on Windows' own (unreliable, for this specific left/right pair) translation. Every other key is unaffected.

### v1.0.6

- **Added**: `config.toml` hot-reload. A running `tartarus_driver` (normal or `tray` mode) now picks up changes saved via `configui` or made by hand within about a second — no restart needed. A missing or broken `config.toml` never resets you to hardcoded defaults; it keeps your last-known-good settings running and self-heals once the file is fixed. Verified on real hardware.
- **Changed**: the runtime log folder next to `tartarus_driver.exe` is now `logs\run.log` (was `tasks\run.log`) — same auto-created, auto-capped file, just a clearer name.
- **Added**: `configui`'s page now shows the running driver's version next to its title.
- **Added**: `research.md` — a write-up of the protocol reverse-engineering behind this driver (analog keys, the Synapse-free streaming handshake, RGB lighting, the still-unresolved profile-indicator LEDs) and the anti-cheat investigation from v1.0.5.1, for anyone curious how it works under the hood. Linked from README's "Documentation map"; not required reading to use the driver.

### v1.0.5.1

- **Documented**: anti-cheat-protected games may ignore this driver's input or refuse to launch while it's running (confirmed: Valorant/Vanguard works, Apex Legends/Easy Anti-Cheat does not, admin privileges don't change this) — added to README's "Known limitation" section and a new USAGE.md section, with an account-risk note. Docs-only patch release.
- **Documented (follow-up)**: no safe alternative was found either — switching to a virtual-controller-based output was tested and blocked the same as regular keyboard input, and hardware input adapters (Cronus Zen/Titan Two-class devices) aren't a safe substitute regardless of detection, since some publishers now ban that device class outright by policy (e.g. Apex Legends' Respawn, as of March 2026, permanently and without appeal). Added to the same README/USAGE sections.

### v1.0.5

- **Added**: Hyper Shift (the "Hyper Response" thumb button) is now fully configurable via `config.toml`'s new `[hypershift]` section (or `configui`'s new "Hyper Shift" panel). `mode` chooses between `"layer_switch"` (the button drives the analog keymap layers) or `"modifier_key"` (the button just sends a plain key, default Alt — no layer switching at all). When in `layer_switch` mode, `switch_style` chooses `"momentary"` (default, original behavior — held selects Layer1, released returns to Default) or `"toggle"` (every press advances one layer instead). `layer_count` (2 or 3, toggle mode only) adds a third layer, `[keys.layer2]`. The default config (`layer_switch` + `momentary`) behaves identically to every prior version.
- **Added**: 7 media/volume keys (Play/Pause, Stop, Next, Prev, Volume Up/Down/Mute) to the assignable key vocabulary, as their own "Media Control" category.
- **Changed**: `configui`'s key dropdowns are now a two-level picker — a small category selector ("Basic" / "Media Control") next to the key selector — instead of one long flat list, and the Analog Keys table gained a third "Layer2" column.
- **Changed**: `configui`'s "Hyper Shift" panel now sits above the Analog Keys table (it controls which of that table's columns are in play). Layer columns that aren't currently reachable given the selected mode/switch style/layer count (e.g. Layer2 while using momentary, or both Layer1/Layer2 in modifier-key mode) are shown hatched — still editable, just visually marked as inactive.
- **Fixed**: an already-held analog key would get force-released and immediately re-pressed under the new layer the instant Hyper Shift engaged (e.g. holding a key mapped to "1" on Default, then engaging Hyper Shift, would send "1" then immediately "6" if that key was "6" on Layer1) — both keys appeared in quick succession instead of a clean switch. The force-keyup-on-layer-change safety net now only fires on the transition back to Default (matching the original, hardware-verified momentary design), not on every transition.

### v1.0.4

- **Added**: a language switcher (English/日本語) to the `configui` web page, top right. Switching it re-translates the page immediately and saves right away, independent of the main "Save" button. The choice is remembered across restarts, in `config.toml`'s new `[configui]` section (defaults to English).
- **Added**: an `emulate` subcommand — a hardware-free debug mode for trying out the hysteresis/keymap/Hypershift-layer logic from a terminal, with no Tartarus Pro, Interception, or Razer control device needed. See `USAGE.md` for the command list.
- **Documented**: added `configui` screenshots to `README.md`.

### v1.0.3

- **Added**: a non-affiliation/trademark disclaimer to `README.md` ("Razer" and "Tartarus" are trademarks of Razer Inc.; this project is not affiliated with, endorsed by, or supported by Razer Inc.).

### v1.0.2

- **Fixed**: `config.toml` and `tasks/run.log` paths were resolved at compile time via `CARGO_MANIFEST_DIR`, which baked in the build machine's absolute path. A GitHub Actions-built release exe shipped with the CI runner's path hardcoded, so `config.toml` could never be found on a user's machine regardless of where the exe was placed. Both paths are now resolved at runtime relative to the running exe.
- **Fixed**: logging performance. Every analog key press/release and every D-pad/wheel event was doing a synchronous, locked file write on the same thread responsible for forwarding that same input as fast as possible. Logging now goes through a background thread via a channel — it can never add latency to key presses, D-pad/wheel remapping, or Hypershift, no matter how fast you press. `tasks/run.log` is also capped at ~5 MiB (it truncates and keeps going) since `tray` mode is meant to run for days at a time.
- **Documented**: the kernel driver installing successfully (`install-interception.exe /install`) doesn't mean `interception.dll` itself can be found — that's a separate userland DLL this project deliberately doesn't bundle (a licensing choice). Added the missing manual copy step to README's "Known limitation" section, and noted the exact Interception version (v1.0.1) this project links against.
- **Added**: `tartarus_driver vX.Y.Z` is now printed (and logged) as the first line at every startup, so the running version is always confirmable.
- **Added**: `run-tray.bat` — a double-clickable launcher for `tray` mode, since double-clicking the exe itself starts normal (console) mode.
- **Added**: the tray icon's right-click menu now shows the running version and a "Check for updates" item that opens the public repo's Releases page (just a URL shortcut — no automatic check, no background network calls).
- **Documented**: a folder-layout diagram in `USAGE.md` showing exactly what belongs next to `tartarus_driver.exe` (`config.toml`, `tasks/run.log`, `interception.dll`, etc.).

### v1.0.1

Initial public release.

---

<a name="japanese"></a>
## 日本語

### Unreleased

- **追加**: **Razer Tartarus V2 Pro**(`PID 0x02EB`)をサポート。プロトコルは新しい `tartarus_driver probe` コマンド(キーパッドが送るすべてを記録する対話式セッション、`logs/probe.log` に記録)で実機のV2 Proから解析した。ドライバはキーパッドをアナログモードに切り替え(Tartarus Proのアンロックと同じコマンドを、V2 Pro自身の制御インターフェースに送る)、**アナログキー27個**をHIDから直接読み取る — アクチュエーションポイント、キーごとの個別設定、ライブキャリブレーションはProと同様に使える(V2 Proの16ビット深度は同じ0〜255の範囲に変換)。**Hypershift**ボタンはハイパーシフトを操作し、**キーマップ切替**・**プロファイル切替**ボタンは普通のリマップ可能なキー(`key28`/`key29`)になる。**サムスティック**には新しい `[thumbstick]` セクション / `configui` パネルを追加: `analog`(既定 — Xbox コントローラーのスティックのまま)または `keys`(十字キーのように方向キーを押し続ける、8方向、押し込みキー付き、倒し量と追加の回転を調整可能)。アナログモードでは、キーパッドがスティックをコントローラーの**左または右スティック**として、また上に倒すと上になる**回転**の向きで報告するよう設定できる(`stick` / `orientation`)— キーパッド本体に保存される設定(ファームウェア1.2以降)で、Razer Synapse Web のUSB通信を記録して解析した。ドライバは値が違うときだけ書き込み、既定では変更しない。キーモードはキーパッドの向きを自動で補正する。V2 ProでもInterceptionの導入を推奨(次の項目を参照)。キーマップは29項目になった(`key21`〜`key29` はV2 Proのみで使用)。既存の `config.toml` はそのまま読み込め、Tartarus Pro・V2 の動作は従来どおり。ライティングとレイヤーインジケータLEDは他機種と同じ方法で送るが、V2 Proでは未検証。
- **追加**: `1`の左の`` ` ``キーを割り当て先に追加: `config.toml`では`"GRAVE"`(`` "`" ``でも可)、`configui`のキー一覧では`` ` (GRAVE) ``と表示。コンボにも使える(`"CTRL+GRAVE"`)。
- **修正**: ファームウェア1.2のTartarus V2 Proで、各キーがリマップに加えてキーパッド自身のオンボードキーも入力していた — キー09/14/15/16が`W`/`A`/`S`/`D`としてキャラクターを動かし、キー08はリマップと一緒に`Q`も入力する、など(ファームウェア1.0では起きなかった)。V2 Proが自分で入力するキーをすべてInterceptionドライバでブロックするようにしたので、Windowsに届くのは自分のキーマップだけになる。実キーボードには一切触れない。Interceptionが無い場合や、キーパッド用のキーボード枠が空いていない場合(抜き差しやファームウェア更新の後、Windowsを再起動するまで)は、オンボードキーが漏れる旨の`WARNING`を起動時に出す。それ以外は動作する。
- **追加**: 20個のメインキーで**キーの組み合わせ(コンボ)**を送れるようになった。Ctrl/Shift/Altを押したままキーを押す動作を1つのキーに割り当てられる — `config.toml`では`key02 = "CTRL+1"`、`key03 = "ALT+1"`、`key04 = "CTRL+SHIFT+F5"`のように書き、`configui`では各キーの前の新しい修飾キー選択から選ぶ。キーパッドのキーを押している間はコンボも押されたまま(キーボードと同じく、修飾キー→キーの順に押し、離すときはキー→修飾キーの順)。同じ修飾キーを使う2つのキーを同時に押している場合、両方を離すまで修飾キーは押されたままになる(ハイパーシフトの修飾キーモードや、`LCTRL`/`LSHIFT`/`LALT`を割り当てたキーも同様)。Tartarus Pro・V2の両方で動作。従来のキー名の意味は変わらないので、既存の`config.toml`には影響しない。`tartarus_driver sendto <プログラム> CTRL+1`で、バックグラウンドのウィンドウがコンボを受け付けるか試せる。十字キー・ホイール・中クリック・ハイパーシフトの修飾キーは引き続き単一のキーのみ。
- **修正**: Interceptionドライバ未導入時に使うハイパーシフトの代替方式で、ドライバ自身が送ったAlt(ハイパーシフトの修飾キーモード、または今回の`ALT+`コンボ)を自分のAltフックが捕まえ、ブロック/Hyper Responseボタンとして扱っていた。ドライバが送るキーに目印を付け、フックはそれを通すようにした。
- **追加**: **送信先ウィンドウ**機能(`config.toml`の`[targeting]`、`configui`の「送信先ウィンドウ」パネル、トレイメニューの「Target windows only」)。オンにすると、キーパッドの入力は指定したウィンドウだけに送られる — 別のウィンドウを操作中ならバックグラウンドの指定ウィンドウへ直接、指定ウィンドウを操作中なら通常の方法で、どれも開いていなければいつも通り。ウィンドウはプログラム名(`Wow.exe`、またはWorld of Warcraftのエディションを区別するための`_forever_\Wow.exe`のようなフォルダ付き指定)と、任意でタイトルの文字で判定する。`broadcast = true`で一致するすべてのウィンドウに全キーを送る(BlizzardはWoWでのインプット・ブロードキャストを禁止している点に注意)。既定はオフで、オフの間はすべてのキーが従来と全く同じ方法で送られる。新コマンド`tartarus_driver sendto <プログラム> <キー>`で、開いているウィンドウの一覧表示と、プログラムがバックグラウンドのキーを受け付けるかのテストができる。バックグラウンド送信が効くのはウィンドウメッセージからキーを読むプログラムだけ(World of Warcraftは対応、最近のFPSの多くは非対応) — `USAGE.md` 6.5章を参照。
- **追加**: Razer Tartarus Pro(`PID 0x0244`)に加えて、Razer Tartarus V2(`PID 0x022B`)をサポート。アナログスイッチ搭載のProと異なり、V2の20個のメインキー(`key01`〜`key20`)は通常のHIDキーボード入力(`1`〜`5`、`Tab`/`Q`/`W`/`E`/`R`、`CapsLock`/`A`/`S`/`D`/`F`、`Shift`/`Z`/`X`/`C`、サムキー=`Space`)を送出するデジタルキーであるため、カーネルドライバInterception経由で捕捉・リマップを行う(**V2ではInterceptionの導入が必須**、Proでは従来通り任意)。長押し時はProと同様に物理押下1回につきKeyDownを1回だけ送信する(オートリピートなし)。設定ファイル(`config.toml`)の形式およびブラウザ設定画面(`configui`)は両モデル共通で、`[keys.*]`・`[hypershift]`・`[dpad]`・`[wheel]`・`[middle_click]`・`[lighting]`・`[layer_indicator]`がすべて同じように動作する。V2接続時は`[actuation]`が無視され、`configui`の感度設定・ライブキャリブレーションパネルは非表示になる。また、側面の3つのレイヤーインジケータLED(`[layer_indicator]`)がV2実機で存在・動作することを確認し、トランザクションID `0xFF`で駆動に対応した。Tartarus Proでの挙動は一切変更なし。
- **修正**: ライティング系コマンド(エフェクト・明るさ・レイヤーインジケータLED)を、デバイスの応答を1件ずつ確認しながら送信するようにした。従来は連続で送りっぱなしにしていたため、デバイスが前のコマンドを処理中だと次のコマンドが黙って捨てられることがあった(Tartarus V2実機で発見: `[lighting]`も設定していると、レイヤーインジケータLEDのコマンドが無視されていた)。デバイスに拒否されたコマンドは、誤った成功ログではなく正しく`WARNING`として記録されるようになった。
- **修正**: Hyper Responseサムボタンを押しっぱなしにしたとき、連打扱いされなくなった。Windowsは押しっぱなしのボタン(Windowsから見るとAltキー)をオートリピートするが、従来はそのリピートを毎回新しい押下として扱っていたため、`switch_style = "toggle"`では1秒ほど押し続けるだけでレイヤーが次々切り替わっていた。現在は実際の押下/解放のみを扱う(Tartarus V2の実機テスト中に発見。Proでも同様に発生していた)。
- **変更**: ドキュメントの日本語セクション以外は、英語を主言語に統一した: タスクトレイのメニュー(「Open settings (configui)」「Version: vX.Y.Z」「Check for updates (GitHub)」「Quit」)、コンソール/ログの全メッセージ、`configui`で保存が拒否されたときのエラーメッセージ。`configui`画面の日本語表示は、引き続き言語切り替えから選べる。
- **追加**: アプリアイコン(ダークなキーパッドのタイルに、点灯したキーとサムパッドを配したデザイン)。タスクトレイのアイコン(従来のWindows標準アプリアイコンを置き換え)、Explorer/スタートメニューでの`tartarus_driver.exe`およびショートカットのアイコン、`configui`のブラウザタブのファビコンとして使われる。元データは`tartarus_driver/assets/icon.ico` / `icon.svg`で、`assets/make_icon.py`で再生成できる。
- **追加**: `configui`に新設したスタートアップパネルに「**Windows起動時に自動で開始する**」スイッチを追加。即座に反映され、ユーザーごとのWindowsサインイン時スタートアップ一覧を使う(管理者権限不要)。タスクマネージャー → スタートアップ アプリに「Tartarus Driver」として表示され、そちらでオフにした場合も設定画面に反映される。あわせて`.exe`にバージョン情報(「Tartarus Driver」+バージョン)を埋め込んだ(Windowsが上記一覧やファイルのプロパティで表示する名前)。
- **修正**: `tray`モードで、`configui`の設定画面が次回再起動まで落ちてしまうことがあった。trayモードではコンソールから切り離されるが、プロセスは閉じられた古いコンソールハンドルの番号を出力先として保持したままだった。Windowsは閉じたハンドル番号を再利用するため、後のログ出力が無関係なハンドルに書き込まれて失敗し、書き込んだスレッドごとクラッシュしていた(設定画面が他サイトからのリクエストを拒否した際に初めて発生)。現在はtrayモードの出力先を`NUL`にし、ログ出力でスレッドが落ちることはなくなり、万一のクラッシュも`logs/run.log`に記録される。
- **ドキュメント修正**: `research.md`に記載されていたTartarus V2のUSB Product IDの誤記を修正(`0x0217`ではなく、正しくは`0x022B`)。

### v1.0.7

- **修正**: `LSHIFT`/`RSHIFT`/`LCTRL`/`RCTRL`/`LALT`/`RALT`を割り当てたキーが、仮想キーコードではなく生のスキャンコードを見るタイプのゲームで誤認識されることがあった問題を修正。実機で確認済み: `LSHIFT`を送るとValorant側では`RSHIFT`として認識され、`RSHIFT`は全く認識されなかった。この6キーだけ、Windows側の変換に頼らず正しいハードウェアスキャンコードを明示的に送信するように変更。それ以外のキーへの影響はない。

### v1.0.6

- **追加**: `config.toml`のホットリロード。動作中の`tartarus_driver`(通常起動/`tray`モードとも)は、`configui`での保存や手動編集による変更を約1秒以内に自動で反映する(再起動不要)。`config.toml`が見つからない・壊れている場合でもハードコードされた既定値には戻らず、直前の正常な設定のまま動作を継続し、ファイルが修正され次第自動的に復帰する。実機検証済み。
- **変更**: `tartarus_driver.exe`の隣に作られる実行時ログのフォルダ名を`tasks\run.log`から`logs\run.log`に変更(中身・自動生成・自動キャップの挙動はそのまま、名前だけ分かりやすく)。
- **追加**: `configui`のページにも、動作中のドライバのバージョンをタイトル横に表示するようにした。
- **追加**: `research.md` — 本ドライバのプロトコルリバースエンジニアリング記録(アナログキー・Synapse不要のストリーミング有効化ハンドシェイク・RGBライティング・未解決のプロファイルインジケータLED)と、v1.0.5.1のアンチチート調査をまとめたドキュメント。内部の仕組みに興味がある方向け。READMEの「ドキュメント構成」からリンク、使うだけなら読む必要はない。

### v1.0.5.1

- **ドキュメント追加**: アンチチート導入済みのゲームでは本ドライバの入力が無視される、またはゲーム自体が起動しないことがある旨を明記(実機確認: Valorant/Vanguardは動作するが、Apex Legends/Easy Anti-Cheatは動作せず、管理者権限でも変わらない)。README「既知の制約」節とUSAGE.mdの新設セクションに、アカウント停止リスクの注意とあわせて追記。ドキュメントのみのパッチリリース。
- **ドキュメント追加(続報)**: 安全な代替策も見つからなかった — 仮想コントローラー方式の出力もテストしたが通常のキーボード入力と同様にブロックされ、ハードウェア入力アダプタ(Cronus Zen/Titan Two等)も検知の有無にかかわらず安全な代替にはならない(一部パブリッシャーはこの種のデバイスを検知有無を問わずポリシーとして禁止しており、例えばApex LegendsはRespawnが2026年3月より恒久・異議申し立て不可でBANすると明言)。同じREADME/USAGEの節に追記。

### v1.0.5

- **追加**: ハイパーシフト(「Hyper Response」サムボタン)の動作を`config.toml`の新セクション`[hypershift]`(または`configui`の新しい「ハイパーシフト」パネル)から設定できるようにした。`mode`で`"layer_switch"`(ボタンがアナログキーのレイヤーを切り替える)か`"modifier_key"`(ボタンは単に既定Altなどのキーを送るだけで、レイアウト切替は一切行わない)を選べる。`layer_switch`モードでは、さらに`switch_style`で`"momentary"`(既定・従来通りの挙動 — 押している間はLayer1、離すと通常レイヤーに戻る)か`"toggle"`(押すたびに1レイヤーずつ進む)を選べる。`layer_count`(2または3、トグル時のみ)で第3レイヤー`[keys.layer2]`も使えるようになる。既定設定(`layer_switch`+`momentary`)は従来バージョンと完全に同一の挙動。
- **追加**: 割り当て可能なキーの語彙に、メディア/音量キー7種(再生/一時停止・停止・次へ・前へ・音量上げ/下げ/ミュート)を「メディア操作」カテゴリとして追加。
- **変更**: `configui`のキー選択が、1つの長いフラットな一覧から、「基本」/「メディア操作」のカテゴリ選択+実際のキー選択という2段構成のピッカーに変更。アナログキー表にも「Layer2」列を追加。
- **変更**: `configui`の「ハイパーシフト」パネルを「アナログキー」表より上に配置(この表のどの列が使われるかを制御するパネルのため)。選択中のモード/切替方式/レイヤー数では到達できないレイヤー列(例: モーメンタリ時のLayer2、修飾キーモード時のLayer1・Layer2両方)は、グレー+斜線ハッチング表示になる(編集は引き続き可能、見た目だけ非アクティブを示す)。
- **修正**: 既に押している最中のアナログキーが、Hyper Shiftが作動した瞬間に強制解放されて新しいレイヤーの割り当てで即座に再押下されてしまい(例: Default側で"1"に割り当てたキーを押しっぱなしのままHyper Shiftを作動させると、"1"の直後に"6"(Layer1側の割り当て)も送信されてしまう)、切り替わりのはずが両方のキーが立て続けに入力される不具合を修正。レイヤー変化時の強制KeyUp安全策は、通常レイヤーへ戻る遷移でのみ発火するよう戻した(元のモーメンタリ設計と同じ挙動)。

### v1.0.4

- **追加**: `configui`のWebページ右上に言語切り替え(English/日本語)を追加。切り替えるとその場でページ全体が翻訳され、下の「保存」ボタンとは独立して即座に保存される。選択した言語は`config.toml`の新セクション`[configui]`に記録され、次回起動時も覚えている(既定は英語)。
- **追加**: `emulate`サブコマンド — Tartarus Pro本体・Interception・Razerコントロールデバイスを一切使わず、ターミナルからヒステリシス判定・キーマップ・Hypershiftレイヤー切替のロジックを試せるデバッグ用モード。コマンド一覧は`USAGE.md`参照。
- **ドキュメント追加**: `README.md`に`configui`のスクリーンショットを追加。

### v1.0.3

- **追加**: `README.md`にRazer社との無関係・商標に関する免責事項を追加(「Razer」「Tartarus」はRazer社の商標であり、本プロジェクトはRazer社とは無関係・非公認・非支援であることを明記)。

### v1.0.2

- **修正**: `config.toml`と`tasks/run.log`のパスが、コンパイル時に`CARGO_MANIFEST_DIR`で解決されており、ビルドしたマシンの絶対パスが埋め込まれていた。GitHub Actionsでビルドしたリリース版exeにはCIランナーのパスが固定されてしまい、ユーザーのPCではどこに置いても`config.toml`が見つからなかった。両方とも、実行中のexeの場所を基準に、実行時に解決するよう変更。
- **修正**: ログ出力の性能問題。アナログキーの押下/解放、十字キー・ホイールのイベントのたびに、その入力をできるだけ速く転送する処理を担当している同じスレッド上で、同期的なロック付きファイル書き込みが発生していた。ログ出力はチャネル経由のバックグラウンドスレッド方式に変更し、どれだけ速くキーを押しても、キー入力・十字キー/ホイールのリマップ・Hypershiftの反応速度に影響しなくなった。`tasks/run.log`自体も約5MiBで頭出しして書き続ける方式にし(`tray`モードで何日も動かし続けても肥大化しない)。
- **ドキュメント修正**: カーネルドライバのインストール(`install-interception.exe /install`)が成功しても、`interception.dll`自体が見つかるとは限らない。これはライセンス上の理由でこのプロジェクトが同梱していない別のユーザーランドDLLのため。README「既知の制約」に手動コピー手順を追記し、使用しているInterceptionのバージョン(v1.0.1)も明記。
- **追加**: 起動のたびに、最初の行として`tartarus_driver vX.Y.Z`を出力・ログ記録するようにした。動いているバージョンをいつでも確認できる。
- **追加**: `run-tray.bat` — trayモードをダブルクリックで起動するランチャー。exe自体をダブルクリックすると通常(コンソール)モードで起動するため。
- **追加**: タスクトレイの右クリックメニューに、動いているバージョンの表示と、公開リポジトリのReleasesページを開くだけの「アップデートを確認」項目を追加(自動チェックやバックグラウンド通信は一切なし)。
- **ドキュメント追加**: `tartarus_driver.exe`の隣に何が必要か(`config.toml`、`tasks/run.log`、`interception.dll`など)を示すフォルダ構成図を`USAGE.md`に追加。

### v1.0.1

初回公開リリース。
