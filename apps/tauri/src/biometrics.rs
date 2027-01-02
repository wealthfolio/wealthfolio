//! Face ID and Touch ID (iOS and macOS), through Apple's LocalAuthentication.
//! Other platforms have none.
//!
//! The check runs here, in native code, so the WebView cannot claim it
//! passed. A pass proves only that the device's owner is present;
//! `profiles.rs` decides what it opens.

/// The biometric check this device offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Biometry {
    TouchId,
    FaceId,
}

/// `None` when the device has no biometrics, none is enrolled, or too many
/// failed tries have locked them.
pub fn available() -> Option<Biometry> {
    match platform::available() {
        1 => Some(Biometry::TouchId),
        2 => Some(Biometry::FaceId),
        _ => None,
    }
}

pub use platform::authenticate;

/// The Swift side is `biometrics/BiometricUnlock.swift`: compiled into the iOS
/// app target, and into the macOS app by `build.rs`.
#[cfg(any(target_os = "ios", target_os = "macos"))]
#[allow(
    unsafe_code,
    reason = "the biometric check is a C ABI exported by Swift"
)]
mod platform {
    use std::ffi::{c_char, CString};

    extern "C" {
        fn wf_biometry_available() -> i32;
        fn wf_biometry_authenticate(reason: *const c_char) -> i32;
    }

    /// 1 for Touch ID, 2 for Face ID, 0 for neither.
    pub fn available() -> i32 {
        // SAFETY: takes no arguments and only asks LocalAuthentication.
        unsafe { wf_biometry_available() }
    }

    /// Shows the system prompt with `reason` and waits for the answer, so
    /// never call it on the main thread. False unless the check passed.
    pub fn authenticate(reason: &str) -> bool {
        // LocalAuthentication raises an exception for an empty reason.
        if reason.is_empty() {
            return false;
        }
        let Ok(reason) = CString::new(reason) else {
            return false;
        };
        // SAFETY: `reason` is a NUL-terminated string that outlives the call;
        // Swift copies it before returning.
        unsafe { wf_biometry_authenticate(reason.as_ptr()) == 1 }
    }
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
mod platform {
    pub fn available() -> i32 {
        0
    }

    pub fn authenticate(_reason: &str) -> bool {
        false
    }
}
