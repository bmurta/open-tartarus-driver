// `configui` subcommand: a local-only HTTP server (127.0.0.1 only, no
// external network exposure) serving a single-page key-remap editor. Reads
// the current config.toml (or built-in defaults if none exists) on every GET
// so the page always reflects what's actually on disk, and validates +
// overwrites config.toml wholesale on save. Usually a separate process
// invocation (`cargo run --release -- configui`), but `tray` mode also runs
// this same server on its own thread inside the main driver process (see
// run_tray_mode in main.rs) — the two are expected to run at the same time
// in that case. Either way, saving here never needs a restart to take
// effect: a running `tartarus_driver` picks up config.toml changes on its
// own within about a second (v1.0.6 hot-reload, main.rs's run_driver loop).

use crate::config::{ConfigPayload, DriverConfig};
use crate::device::Model;
use crate::vkname::{key_names_grouped, modifier_names};
use crate::{eprintln, println, NUM_KEYS};
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server};

const PORT: u16 = 7878;
const ASSET_HTML: &str = include_str!("../assets/configui.html");
// The app icon, served as the page's favicon (same design as the tray/.exe
// icon build.rs embeds): SVG for modern browsers, .ico as the fallback
// and for browsers that request /favicon.ico on their own.
const FAVICON_SVG: &str = include_str!("../assets/icon.svg");
const FAVICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");

// Body of GET /api/key-options — the two categories configui.html's key
// picker offers (v1.0.5). Split at the source (vkname::key_names_grouped())
// rather than the page inferring category from name shape, so the page's
// vocabulary can never drift from what the driver actually accepts.
// `modifiers` are the ones the 20 main keys can hold ("CTRL+1"), in the
// canonical order combo names use.
#[derive(Serialize)]
struct KeyOptions {
    basic: Vec<String>,
    media: Vec<String>,
    modifiers: Vec<String>,
}

// One row of GET /api/windows — the "Target Windows" panel's picker of
// currently open windows (targeting.rs).
#[derive(Serialize)]
struct OpenWindow {
    process: String,
    path: String,
    title: String,
}

fn open_windows() -> Vec<OpenWindow> {
    let mut list: Vec<OpenWindow> = crate::targeting::list_windows()
        .into_iter()
        .filter(|w| !w.title.is_empty() && !w.process.is_empty())
        .map(|w| OpenWindow { process: w.process, path: w.path, title: w.title })
        .collect();
    list.sort_by_key(|w| (w.process.to_lowercase(), w.title.to_lowercase()));
    list.dedup_by(|a, b| a.path == b.path && a.title == b.title);
    list
}

// What the page needs to know to show the right panels: how many key rows
// (key_count) and actuation rows (analog_key_count), and which of D-pad +
// wheel / thumbstick exist. With no device detected it shows the original
// 20-key layout.
#[derive(Serialize)]
struct DeviceInfo {
    model: Option<&'static str>,
    name: Option<&'static str>,
    has_analog: bool,
    key_count: usize,
    analog_key_count: usize,
    has_dpad_wheel: bool,
    has_thumbstick: bool,
}

// The model the running driver detected (tray mode, same process), else a
// fresh hidapi enumeration (standalone `configui`).
fn current_device_info() -> DeviceInfo {
    device_info(crate::device::active().or_else(crate::device::detect_now))
}

fn device_info(model: Option<crate::device::Model>) -> DeviceInfo {
    match model {
        Some(m) => DeviceInfo {
            model: Some(m.id()),
            name: Some(m.name()),
            has_analog: m.has_analog_keys(),
            key_count: m.key_count(),
            analog_key_count: m.analog_key_count(),
            has_dpad_wheel: m.has_dpad_and_wheel(),
            has_thumbstick: m.has_thumbstick(),
        },
        None => DeviceInfo {
            model: None,
            name: None,
            has_analog: false,
            key_count: 20,
            analog_key_count: 0,
            has_dpad_wheel: true,
            has_thumbstick: false,
        },
    }
}

// The real payload is at most a few hundred bytes (30ish short key names as
// JSON); 64 KiB is generous headroom while still bounding memory use no
// matter what a caller claims via Content-Length or how much it actually
// sends (see read_body_capped, which caps the READ itself, not just the
// declared length).
const MAX_BODY_BYTES: u64 = 64 * 1024;

// Local-only defense in depth against a malicious webpage abusing the
// browser to POST to this server (CSRF) or DNS-rebinding a hostname to
// 127.0.0.1 to bypass same-origin checks: this server has no auth (it's a
// single-user local tool), so these are the only checks standing between
// "some other tab in your browser" and an unwanted config.toml write. A
// non-browser client (curl, a script) sends neither header, which is
// deliberately still allowed — this is not trying to authenticate the
// caller, only to block the browser-CSRF shape of attack.
fn allowed_host_or_origin(value: &str) -> bool {
    let v = value.trim().trim_end_matches('/');
    v == format!("127.0.0.1:{PORT}")
        || v == format!("localhost:{PORT}")
        || v == format!("http://127.0.0.1:{PORT}")
        || v == format!("http://localhost:{PORT}")
}

fn find_header<'a>(request: &'a tiny_http::Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

// Rejects requests whose Host or Origin header (when present) names
// something other than this server's own address — see the module doc
// comment on allowed_host_or_origin.
fn request_origin_is_trusted(request: &tiny_http::Request) -> bool {
    if let Some(host) = find_header(request, "Host") && !allowed_host_or_origin(host) {
        return false;
    }
    if let Some(origin) = find_header(request, "Origin") && !allowed_host_or_origin(origin) {
        return false;
    }
    true
}

// Reads at most MAX_BODY_BYTES+1 bytes regardless of what Content-Length
// claims, so a lying or absent Content-Length can never cause unbounded
// allocation — the cap is enforced on the actual read, not the declared
// size. Returns Err if the body is (or claims to be) too large.
fn read_body_capped(request: &mut tiny_http::Request) -> Result<String, String> {
    let mut buf = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read request body: {e}"))?;
    if buf.len() as u64 > MAX_BODY_BYTES {
        return Err(format!("request body exceeds {MAX_BODY_BYTES} byte limit"));
    }
    String::from_utf8(buf).map_err(|e| format!("request body is not valid UTF-8: {e}"))
}

// Reads the request body via read_body_capped, or sends the 400 error
// response itself (consuming `request`, since tiny_http::Request::respond
// takes it by value) and returns Err(()). Shared by /api/config and
// /api/language's POST handlers, which otherwise duplicated this exact
// reject-and-respond block for a body that's too large or not valid UTF-8.
// Takes `request` by value and hands it back alongside the body on success
// so the caller can keep using it to send its own eventual response.
fn read_body_or_reject(mut request: tiny_http::Request) -> Result<(String, tiny_http::Request), ()> {
    match read_body_capped(&mut request) {
        Ok(b) => Ok((b, request)),
        Err(e) => {
            respond_ignore_error(
                request.respond(json_response(format!("{{\"ok\":false,\"error\":{e:?}}}"), 400)),
            );
            Err(())
        }
    }
}

// Shared invalid-JSON response for both POST handlers below (identical
// `{"ok":false,"error":"invalid JSON: ..."}` / 400 shape in each).
fn respond_invalid_json(request: tiny_http::Request, e: impl std::fmt::Display) -> std::io::Result<()> {
    request.respond(json_response(
        format!("{{\"ok\":false,\"error\":{:?}}}", format!("invalid JSON: {e}")),
        400,
    ))
}

// Responds after a `ConfigPayload::validate_and_save()` call: `{"ok":true}`
// (plus an optional one-line log, since /api/config logs a save
// confirmation but /api/language doesn't) on success, or the same
// `{"ok":false,"error":...}` / 400 shape (plus an `eprintln!` tagged with
// `error_log_label`) on failure. Shared by both POST handlers below, which
// otherwise duplicated this exact shape apart from their log wording.
fn respond_after_save(
    request: tiny_http::Request,
    result: Result<(), String>,
    success_log: Option<&str>,
    error_log_label: &str,
) -> std::io::Result<()> {
    match result {
        Ok(()) => {
            if let Some(msg) = success_log {
                println!("{msg}");
            }
            request.respond(json_response("{\"ok\":true}".to_string(), 200))
        }
        Err(msg) => {
            eprintln!("configui: {error_log_label}: {msg}");
            request.respond(json_response(format!("{{\"ok\":false,\"error\":{msg:?}}}"), 400))
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header name/value is always valid ASCII")
}

fn json_response(body: String, status: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
}

// ===========================================================================
// Live actuation calibration (GET/POST /api/calibration/*)
// ===========================================================================
//
// A live view of raw analog depth per key, to help pick sensible t_on/t_off
// values instead of guessing blindly. Runs as a dedicated thread, separate
// from — and possibly concurrent with — the main `tartarus_driver` process's
// own analog-read loop: Windows HID input reports are broadcast to every
// open reader, so a second handle opened here should see the same data
// without disturbing the first (unlike SendInput/writes, which would
// conflict, this is read-only). Only starts reading when the browser asks
// for it (POST .../start), not on every configui launch, since it's an
// active HID poll loop that has no reason to run otherwise.

static CALIBRATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static CALIBRATION_DEPTHS: Mutex<[u8; NUM_KEYS]> = Mutex::new([0u8; NUM_KEYS]);

// Safety net in case the browser tab is closed without clicking "stop":
// the thread gives up on its own after this long rather than polling HID
// forever in the background.
const CALIBRATION_MAX_DURATION: Duration = Duration::from_secs(10 * 60);

#[derive(Serialize)]
struct CalibrationLive {
    active: bool,
    depths: Vec<u8>,
}

// Body of POST /api/language — a lightweight sibling to /api/config so
// switching the page's display language doesn't require resubmitting (or
// re-validating) the entire keymap/lighting/etc. form, and doesn't clobber
// any of the user's still-unsaved edits in the browser: it reads the
// currently-saved config.toml fresh, overwrites just the language field, and
// writes it back through the same validated save path as the main form.
#[derive(Deserialize)]
struct LanguagePayload {
    language: String,
}

// POST /api/autostart body: the Startup panel's "Start with Windows" box.
#[derive(Deserialize)]
struct AutostartPayload {
    enabled: bool,
}

// Uses main.rs's shared analog_device_infos() filter, but never calls
// std::process::exit on failure — that's fine for the normal driver's
// fail-fast CLI startup, but this runs inside the long-lived configui web
// server, where "Tartarus not plugged in" must fail soft (log a warning,
// leave the server itself running) rather than take the whole page down.
fn try_open_analog_devices(api: &hidapi::HidApi) -> Vec<(i32, hidapi::HidDevice)> {
    crate::analog_device_infos(api)
        .iter()
        .filter_map(|info| {
            let device = info.open_device(api).ok()?;
            let _ = device.set_blocking_mode(false);
            Some((info.interface_number(), device))
        })
        .collect()
}

fn run_calibration_thread() {
    let start = Instant::now();

    let api = match hidapi::HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("[calibration] WARNING: hidapi init failed: {e}");
            CALIBRATION_ACTIVE.store(false, Ordering::SeqCst);
            return;
        }
    };

    if let Ok(mut depths) = CALIBRATION_DEPTHS.lock() {
        *depths = [0; NUM_KEYS];
    }
    match crate::device::active().or_else(|| crate::device::detect(&api)) {
        Some(Model::Pro) => calibrate_pro(&api, start),
        Some(Model::V2Pro) => calibrate_v2_pro(&api, start),
        _ => eprintln!("[calibration] WARNING: live calibration needs a Tartarus Pro or Tartarus V2 Pro."),
    }
    CALIBRATION_ACTIVE.store(false, Ordering::SeqCst);
    println!("[calibration] Stopped.");
}

fn calibration_running(start: Instant) -> bool {
    CALIBRATION_ACTIVE.load(Ordering::SeqCst) && start.elapsed() < CALIBRATION_MAX_DURATION
}

fn calibrate_pro(api: &hidapi::HidApi, start: Instant) {
    // Best-effort device-mode-3 unlock, in case the main driver isn't
    // already running and nothing else has sent it this session. Harmless
    // to resend if it has (idempotent, confirmed on real hardware).
    // Explicitly the Pro (not "whatever is detected"): the caller already
    // established a Pro is present, and this exact unlock must never be
    // sent to a Tartarus V2 (see device.rs).
    if let Some(ctrl) = crate::open_razer_control_device(api, Model::Pro) {
        let cmd = crate::build_razer_cmd(0x01, 0x00, 0x04, &[0x03, 0x00]);
        let _ = ctrl.send_feature_report(&cmd);
    }

    let devices = try_open_analog_devices(api);
    if devices.is_empty() {
        eprintln!("[calibration] WARNING: the Tartarus Pro's analog stream interface could not be opened.");
        return;
    }

    println!("[calibration] Started — press keys on the Tartarus Pro to see live depth values.");
    let mut buf = [0u8; 64];
    while calibration_running(start) {
        for (_interface, device) in &devices {
            if let Ok(len) = device.read(&mut buf)
                && len > crate::PRO_KEYS
                && buf[0] == crate::ANALOG_REPORT_ID
                && let Ok(mut depths) = CALIBRATION_DEPTHS.lock()
            {
                depths[..crate::PRO_KEYS].copy_from_slice(&buf[1..1 + crate::PRO_KEYS]);
            }
        }
        std::thread::sleep(Duration::from_micros(500));
    }
}

fn calibrate_v2_pro(api: &hidapi::HidApi, start: Instant) {
    // With the driver running in this process (tray mode) the keypad is
    // already streaming. Standalone `configui` turns streaming on itself and
    // back off afterwards, so the keypad doesn't stay mute.
    let standalone = crate::device::active().is_none();
    let ctrl = crate::open_razer_control_device(api, Model::V2Pro);
    if standalone && let Some(ctrl) = &ctrl {
        crate::set_device_mode(ctrl, Model::V2Pro, 0x03);
    }

    let devices = crate::v2pro::open_key_collections(api);
    if devices.is_empty() {
        eprintln!("[calibration] WARNING: the Tartarus V2 Pro's key interface could not be opened.");
    } else {
        println!("[calibration] Started — press keys on the Tartarus V2 Pro to see live depth values.");
        let mut buf = [0u8; 64];
        while calibration_running(start) {
            for device in &devices {
                while let Ok(n) = device.read(&mut buf)
                    && n > 0
                {
                    if let Some(analog) = crate::v2pro::calibration_depths(&buf[..n])
                        && let Ok(mut depths) = CALIBRATION_DEPTHS.lock()
                    {
                        depths[..analog.len()].copy_from_slice(&analog);
                    }
                }
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }

    if standalone && let Some(ctrl) = &ctrl {
        crate::set_device_mode(ctrl, Model::V2Pro, 0x00);
    }
}

pub fn run_configui_server() {
    let server = match Server::http(("127.0.0.1", PORT)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "configui: could not start the local server on 127.0.0.1:{PORT}: {e} \
                 (another process may already be using this port)"
            );
            return;
        }
    };
    println!("configui: open http://127.0.0.1:{PORT}/ in your browser (Ctrl+C to stop)");

    for request in server.incoming_requests() {
        handle_request(request);
    }
}

fn handle_request(request: tiny_http::Request) {
    if !request_origin_is_trusted(&request) {
        eprintln!(
            "configui: rejected a request from an untrusted Host/Origin \
             (Host={:?}, Origin={:?})",
            find_header(&request, "Host"),
            find_header(&request, "Origin")
        );
        respond_ignore_error(
            request.respond(Response::from_string("Forbidden: untrusted Host/Origin").with_status_code(403)),
        );
        return;
    }

    let method = request.method().clone();
    let url = request.url().to_string();

    let result = match (method, url.as_str()) {
        (Method::Get, "/") => request.respond(
            Response::from_string(ASSET_HTML)
                .with_header(header("Content-Type", "text/html; charset=utf-8")),
        ),
        (Method::Get, "/favicon.svg") => request.respond(
            Response::from_string(FAVICON_SVG).with_header(header("Content-Type", "image/svg+xml")),
        ),
        (Method::Get, "/favicon.ico") => request.respond(
            Response::from_data(FAVICON_ICO).with_header(header("Content-Type", "image/x-icon")),
        ),
        (Method::Get, "/api/device") => {
            let info = current_device_info();
            let json = serde_json::to_string(&info)
                .unwrap_or_else(|_| "{\"model\":null,\"name\":null,\"has_analog\":false}".to_string());
            request.respond(json_response(json, 200))
        }
        (Method::Get, "/api/key-options") => {
            let (basic, media) = key_names_grouped();
            let json = serde_json::to_string(&KeyOptions { basic, media, modifiers: modifier_names() })
                .unwrap_or_else(|_| "{\"basic\":[],\"media\":[],\"modifiers\":[]}".to_string());
            request.respond(json_response(json, 200))
        }
        (Method::Post, "/api/calibration/start") => {
            if !current_device_info().has_analog {
                eprintln!("[calibration] WARNING: live calibration needs a Tartarus Pro or Tartarus V2 Pro.");
                request.respond(json_response(
                    "{\"ok\":false,\"error\":\"live calibration needs a Tartarus Pro or Tartarus V2 Pro\"}"
                        .to_string(),
                    400,
                ))
            } else {
                if CALIBRATION_ACTIVE.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                    std::thread::spawn(run_calibration_thread);
                }
                request.respond(json_response("{\"ok\":true}".to_string(), 200))
            }
        }
        (Method::Post, "/api/calibration/stop") => {
            CALIBRATION_ACTIVE.store(false, Ordering::SeqCst);
            request.respond(json_response("{\"ok\":true}".to_string(), 200))
        }
        (Method::Get, "/api/calibration/live") => {
            let depths = CALIBRATION_DEPTHS.lock().map(|d| d.to_vec()).unwrap_or_else(|_| vec![0; NUM_KEYS]);
            let live = CalibrationLive { active: CALIBRATION_ACTIVE.load(Ordering::SeqCst), depths };
            let json = serde_json::to_string(&live).unwrap_or_else(|_| "{\"active\":false,\"depths\":[]}".to_string());
            request.respond(json_response(json, 200))
        }
        // Window titles can be personal (chats, documents), but this server
        // only listens on 127.0.0.1 and every request has already passed
        // request_origin_is_trusted, so no other website can read them.
        (Method::Get, "/api/windows") => {
            let json = serde_json::to_string(&open_windows()).unwrap_or_else(|_| "[]".to_string());
            request.respond(json_response(json, 200))
        }
        (Method::Get, "/api/version") => {
            request.respond(json_response(format!("{{\"version\":{:?}}}", crate::VERSION), 200))
        }
        (Method::Get, "/api/config") => {
            let cfg: DriverConfig = crate::config::load();
            let payload = ConfigPayload::from_driver_config(&cfg);
            match serde_json::to_string(&payload) {
                Ok(json) => request.respond(json_response(json, 200)),
                Err(e) => request.respond(json_response(format!("{{\"error\":{:?}}}", e.to_string()), 500)),
            }
        }
        (Method::Post, "/api/config") => {
            let Ok((body, request)) = read_body_or_reject(request) else { return };
            match serde_json::from_str::<ConfigPayload>(&body) {
                Ok(payload) => respond_after_save(
                    request,
                    payload.validate_and_save(),
                    Some(
                        "configui: config.toml updated. A running tartarus_driver picks up the new settings \
                         automatically within about a second.",
                    ),
                    "save error",
                ),
                Err(e) => respond_invalid_json(request, e),
            }
        }
        (Method::Post, "/api/language") => {
            let Ok((body, request)) = read_body_or_reject(request) else { return };
            match serde_json::from_str::<LanguagePayload>(&body) {
                Ok(lang) => {
                    let cfg: DriverConfig = crate::config::load();
                    let mut payload = ConfigPayload::from_driver_config(&cfg);
                    payload.language = lang.language;
                    respond_after_save(request, payload.validate_and_save(), None, "language setting save error")
                }
                Err(e) => respond_invalid_json(request, e),
            }
        }
        // "Start with Windows" (Startup panel). Applied immediately — it lives
        // in the registry, not config.toml, so it is independent of Save. Like
        // every POST here, it only gets this far past request_origin_is_trusted,
        // so another website can't toggle it via the user's browser.
        (Method::Get, "/api/autostart") => {
            let json = serde_json::to_string(&crate::autostart::status())
                .unwrap_or_else(|e| serde_json::json!({ "error": e.to_string() }).to_string());
            request.respond(json_response(json, 200))
        }
        (Method::Post, "/api/autostart") => {
            let Ok((body, request)) = read_body_or_reject(request) else { return };
            match serde_json::from_str::<AutostartPayload>(&body) {
                Ok(payload) => match crate::autostart::set(payload.enabled) {
                    Ok(()) => {
                        let status = crate::autostart::status();
                        println!(
                            "configui: Start with Windows turned {} ({}).",
                            if payload.enabled { "on" } else { "off" },
                            status.this_command
                        );
                        request.respond(json_response(
                            serde_json::json!({ "ok": true, "status": status }).to_string(),
                            200,
                        ))
                    }
                    Err(e) => {
                        eprintln!("configui: Start with Windows change failed: {e}");
                        request.respond(json_response(serde_json::json!({ "ok": false, "error": e }).to_string(), 400))
                    }
                },
                Err(e) => respond_invalid_json(request, e),
            }
        }
        _ => request.respond(Response::from_string("Not Found").with_status_code(404)),
    };
    respond_ignore_error(result);
}

// The HTTP client disconnecting mid-response is not something this local
// single-user tool needs to handle specially; log and move on to the next
// request rather than crashing the server loop.
fn respond_ignore_error(result: std::io::Result<()>) {
    if let Err(e) = result {
        eprintln!("configui: failed to send a response (client disconnected?): {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_info_serializes_expected_json_for_every_model_and_none() {
        assert_eq!(
            serde_json::to_string(&device_info(Some(Model::Pro))).unwrap(),
            r#"{"model":"pro","name":"Tartarus Pro","has_analog":true,"key_count":20,"analog_key_count":20,"has_dpad_wheel":true,"has_thumbstick":false}"#
        );
        assert_eq!(
            serde_json::to_string(&device_info(Some(Model::V2))).unwrap(),
            r#"{"model":"v2","name":"Tartarus V2","has_analog":false,"key_count":20,"analog_key_count":0,"has_dpad_wheel":true,"has_thumbstick":false}"#
        );
        assert_eq!(
            serde_json::to_string(&device_info(Some(Model::V2Pro))).unwrap(),
            r#"{"model":"v2pro","name":"Tartarus V2 Pro","has_analog":true,"key_count":29,"analog_key_count":27,"has_dpad_wheel":false,"has_thumbstick":true}"#
        );
        assert_eq!(
            serde_json::to_string(&device_info(None)).unwrap(),
            r#"{"model":null,"name":null,"has_analog":false,"key_count":20,"analog_key_count":0,"has_dpad_wheel":true,"has_thumbstick":false}"#
        );
    }
}
