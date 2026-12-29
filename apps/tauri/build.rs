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

/// Runs `xcrun` with `args` and returns its output.
fn xcrun(args: &[&str]) -> String {
    let output = Command::new("xcrun")
        .args(args)
        .stderr(Stdio::inherit())
        .output()
        .expect("the macOS app needs Xcode or its command line tools");
    assert!(output.status.success(), "xcrun {args:?} failed");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Compiles the Swift files in `dir` into the static library `name` for the
/// macOS target being built, and links it in with the Swift runtime.
fn link_swift_library(name: &str, module: &str, dir: &str) {
    println!("cargo:rerun-if-changed={dir}");
    // A switch of Xcode or SDK changes what the library is built against.
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    println!("cargo:rerun-if-env-changed=SDKROOT");
    let mut sources: Vec<String> = fs::read_dir(dir)
        .expect("the Swift sources are in the repository")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "swift")
        })
        .map(|path| path.display().to_string())
        .collect();
    sources.sort();

    let sdk = xcrun(&["--sdk", "macosx", "--show-sdk-path"]);
    let swiftc = PathBuf::from(xcrun(&["--sdk", "macosx", "--find", "swiftc"]));
    let out_dir = env::var("OUT_DIR").expect("Cargo sets OUT_DIR");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    // macOS 12 is the app's minimum (tauri.conf.json).
    let target = format!("{arch}-apple-macosx12.0");
    let library = format!("{out_dir}/lib{name}.a");
    let mut args = vec![
        "--sdk",
        "macosx",
        "swiftc",
        "-emit-library",
        "-static",
        "-parse-as-library",
        "-swift-version",
        "5",
        "-O",
        "-module-name",
        module,
        "-target",
        &target,
        "-sdk",
        &sdk,
        "-o",
        &library,
    ];
    args.extend(sources.iter().map(String::as_str));
    xcrun(&args);

    println!("cargo:rustc-link-search=native={out_dir}");
    println!("cargo:rustc-link-lib=static={name}");
    // The Swift runtime, and its support libraries for older macOS versions.
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    if let Some(toolchain) = swiftc.parent().and_then(|bin| bin.parent()) {
        println!(
            "cargo:rustc-link-search=native={}",
            toolchain.join("lib/swift/macosx").display()
        );
    }
    // The toolchain's copy of the Swift concurrency library is found by run
    // path, so the app needs the system's Swift runtime directory on it.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

/// The first macOS SDK whose FoundationModels the bridge supports. With an
/// older SDK the bridge builds but reports the model as unsupported, so the
/// app never offers Apple Intelligence.
const APPLE_INTELLIGENCE_MIN_SDK: u32 = 27;

/// Apple Intelligence's Swift bridge, for Apple silicon Macs only.
fn link_apple_intelligence_bridge() {
    let version = xcrun(&["--sdk", "macosx", "--show-sdk-version"]);
    let major = version
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok());
    if major.is_none_or(|major| major < APPLE_INTELLIGENCE_MIN_SDK) {
        println!(
            "cargo:warning=macOS SDK {version} is older than {APPLE_INTELLIGENCE_MIN_SDK}: Apple Intelligence will be unavailable in this build."
        );
    }
    link_swift_library(
        "apple_intelligence",
        "AppleIntelligence",
        "apple-intelligence/Sources/AppleIntelligence",
    );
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

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64")
    {
        link_apple_intelligence_bridge();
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
