use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
};

fn read_connect_api_url_from_dotenv() -> Option<String> {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").ok()?;
    let dotenv_path = PathBuf::from(manifest_dir).join("../../.env");

    // Cargo treats a missing rerun-if-changed path as always stale.
    if dotenv_path.exists() {
        println!("cargo:rerun-if-changed={}", dotenv_path.display());
    }

    let content = fs::read_to_string(dotenv_path).ok()?;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some(value) = line.strip_prefix("CONNECT_API_URL=") else {
            continue;
        };

        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value)
            .trim();

        if !value.is_empty() {
            return Some(value.to_string());
        }
    }

    None
}

fn read_env_value_from_dotenv(key: &str) -> Option<String> {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").ok()?;
    let dotenv_path = PathBuf::from(manifest_dir).join("../../.env");

    // Cargo treats a missing rerun-if-changed path as always stale.
    if dotenv_path.exists() {
        println!("cargo:rerun-if-changed={}", dotenv_path.display());
    }

    let content = fs::read_to_string(dotenv_path).ok()?;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let line = line.strip_prefix("export ").unwrap_or(line);
        let prefix = format!("{}=", key);
        let Some(value) = line.strip_prefix(&prefix) else {
            continue;
        };

        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value)
            .trim();

        if !value.is_empty() {
            return Some(value.to_string());
        }
    }

    None
}

/// The macOS app has no Xcode target, so compile the widgets' Swift bridge here
/// and link it in, for the architecture being built. The Face ID and Touch ID
/// check (src/biometrics.rs) is compiled into the same library.
fn link_macos_widget_bridge() {
    const SOURCES: [&str; 2] = [
        "widgets/WidgetSnapshotBridge.swift",
        "biometrics/BiometricUnlock.swift",
    ];
    for source in SOURCES {
        println!("cargo:rerun-if-changed={source}");
    }

    let xcrun = |args: &[&str]| {
        let output = Command::new("xcrun")
            .args(args)
            .stderr(Stdio::inherit())
            .output()
            .expect("the macOS app needs Xcode or its command line tools");
        assert!(output.status.success(), "xcrun {args:?} failed");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };
    let sdk = xcrun(&["--sdk", "macosx", "--show-sdk-path"]);
    let swiftc = PathBuf::from(xcrun(&["--sdk", "macosx", "--find", "swiftc"]));
    let out_dir = env::var("OUT_DIR").expect("Cargo sets OUT_DIR");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    // macOS 12 is the app's minimum (tauri.conf.json).
    let target = format!("{arch}-apple-macosx12.0");
    let library = format!("{out_dir}/libwidget_bridge.a");
    xcrun(&[
        "--sdk",
        "macosx",
        "swiftc",
        "-emit-library",
        "-static",
        "-parse-as-library",
        "-O",
        "-module-name",
        "WidgetBridge",
        "-target",
        &target,
        "-sdk",
        &sdk,
        SOURCES[0],
        SOURCES[1],
        "-o",
        &library,
    ]);

    println!("cargo:rustc-link-search=native={out_dir}");
    println!("cargo:rustc-link-lib=static=widget_bridge");
    // The Swift runtime, and its support libraries for older macOS versions.
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    if let Some(toolchain) = swiftc.parent().and_then(|bin| bin.parent()) {
        println!(
            "cargo:rustc-link-search=native={}",
            toolchain.join("lib/swift/macosx").display()
        );
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=CONNECT_API_URL");
    println!("cargo:rerun-if-env-changed=CONNECT_AUTH_URL");
    println!("cargo:rerun-if-env-changed=CONNECT_AUTH_PUBLISHABLE_KEY");

    let connect_api_url = env::var("CONNECT_API_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(read_connect_api_url_from_dotenv);

    // Unset is the normal case: the app falls back to the production API.
    if let Some(val) = connect_api_url {
        println!("cargo:rustc-env=CONNECT_API_URL={}", val);
        println!("cargo:warning=CONNECT_API_URL is set: {}", val);
    }

    let connect_auth_url = env::var("CONNECT_AUTH_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| read_env_value_from_dotenv("CONNECT_AUTH_URL"));
    if let Some(val) = connect_auth_url {
        println!("cargo:rustc-env=CONNECT_AUTH_URL={}", val);
    } else {
        println!("cargo:warning=CONNECT_AUTH_URL is NOT set");
    }

    let connect_auth_publishable_key = env::var("CONNECT_AUTH_PUBLISHABLE_KEY")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| read_env_value_from_dotenv("CONNECT_AUTH_PUBLISHABLE_KEY"));
    if let Some(val) = connect_auth_publishable_key {
        println!("cargo:rustc-env=CONNECT_AUTH_PUBLISHABLE_KEY={}", val);
    } else {
        println!("cargo:warning=CONNECT_AUTH_PUBLISHABLE_KEY is NOT set");
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        // The widget bridge (src/widget.rs) and the biometric check
        // (src/biometrics.rs) call Swift functions that live in the app
        // target. The app links the staticlib, where Swift provides them; the
        // cdylib is never shipped, so let its link leave them open.
        for symbol in [
            "_wf_widget_available",
            "_wf_widget_in_use",
            "_wf_widget_write_snapshot",
            "_wf_widget_clear_snapshot",
            "_wf_biometry_available",
            "_wf_biometry_authenticate",
        ] {
            println!("cargo:rustc-cdylib-link-arg=-Wl,-U,{symbol}");
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        link_macos_widget_bridge();
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // Tauri embeds its default manifest only in application binaries. Link the
        // same manifest into unit-test executables too, which need Common Controls v6.
        // See https://github.com/tauri-apps/tauri/issues/13419.
        let manifest = PathBuf::from(
            env::var_os("CARGO_MANIFEST_DIR")
                .expect("Cargo sets CARGO_MANIFEST_DIR for build scripts"),
        )
        .join("windows-app-manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
        tauri_build::try_build(
            tauri_build::Attributes::new()
                .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest()),
        )
        .expect("failed to run tauri-build");
    } else {
        tauri_build::build()
    }
}
