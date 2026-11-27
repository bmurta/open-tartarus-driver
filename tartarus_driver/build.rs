// interception-sys statically links an import table entry for
// `interception.dll` (the Interception driver's userland library, bundled
// inside the interception-sys crate as an import lib; the actual DLL file
// at runtime comes from the Interception kernel driver's own installer —
// see README.md "Known limitation / extra setup step" for install steps, NOT from this crate).
//
// Without delay-loading, Windows resolves ALL statically-linked DLL imports
// before this EXE's main() ever runs. If interception.dll is not present
// anywhere on the DLL search path (true on any machine where a human has
// not yet run the Interception installer, including this project's own
// dev/build machine), the OS loader would refuse to start the process at
// all — which would take down Phase 1/2/3 (analog keys, hysteresis,
// Hypershift) along with the D-pad/wheel/middle-click remap, even though
// only the latter actually depends on Interception. That violates this
// subsystem's fail-open design (see the module doc comment above
// run_interception_thread in src/dpad.rs): everything else must keep
// working when Interception is unavailable.
//
// /DELAYLOAD defers resolving interception.dll until the first actual call
// into it (inside run_interception_thread, on its own background thread),
// at which point our own Rust code — not the OS process loader — is what
// observes and reports the failure.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:interception.dll");
        println!("cargo:rustc-link-arg=delayimp.lib");
    }

    embed_windows_resources();
}

// Embeds the app icon and version info into the .exe (a no-op when not
// targeting Windows):
//   - ICON 1 (assets/icon.ico): shown by Explorer/Start Menu for the .exe and
//     its shortcuts, and loaded by tray.rs (MAKEINTRESOURCE(1)) for the tray
//     icon. configui serves the same art as its favicon.
//   - VERSIONINFO: "Tartarus Driver" + the Cargo.toml version. Windows uses
//     FileDescription as the display name in Task Manager > Startup apps
//     (autostart.rs) and in the file's Properties > Details.
// The .rc is generated into OUT_DIR rather than checked in so the version can
// never drift from Cargo.toml.
fn embed_windows_resources() {
    use std::path::PathBuf;
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    // Forward slashes: valid for rc.exe and no string-escape pitfalls.
    let icon = manifest_dir.join("assets").join("icon.ico").display().to_string().replace('\\', "/");
    let version = std::env::var("CARGO_PKG_VERSION").expect("set by cargo");
    let num = |key: &str| std::env::var(key).ok().and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
    let (major, minor, patch) = (num("CARGO_PKG_VERSION_MAJOR"), num("CARGO_PKG_VERSION_MINOR"), num("CARGO_PKG_VERSION_PATCH"));

    let rc = format!(
        r#"1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Tartarus Driver"
      VALUE "ProductName", "Tartarus Driver"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "InternalName", "tartarus_driver"
      VALUE "OriginalFilename", "tartarus_driver.exe"
      VALUE "LegalCopyright", "GPL-3.0-or-later"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let rc_path = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo")).join("app.rc");
    std::fs::write(&rc_path, rc).expect("failed to write the generated app.rc");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .expect("failed to compile the generated app.rc (icon + version info)");
}
