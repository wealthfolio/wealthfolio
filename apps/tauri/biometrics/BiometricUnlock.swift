import Foundation
import LocalAuthentication

// Face ID and Touch ID for unlocking a profile. Called from Rust
// (`apps/tauri/src/biometrics.rs`), which decides what a passed check opens.
// The iOS app compiles this file in its Xcode target; `apps/tauri/build.rs`
// compiles it for macOS.

/// Returns 1 for Touch ID, 2 for Face ID, and 0 when the device has neither,
/// none is enrolled, or too many failed tries have locked it.
/// `public` keeps the symbols global in release builds.
@_cdecl("wf_biometry_available")
public func wfBiometryAvailable() -> Int32 {
  let context = LAContext()
  guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) else {
    return 0
  }
  switch context.biometryType {
  case .touchID: return 1
  case .faceID: return 2
  default: return 0
  }
}

private final class BiometryCheck: @unchecked Sendable {
  let done = DispatchSemaphore(value: 0)
  var passed = false
}

/// Shows the system's Face ID or Touch ID prompt with `reason` and returns 1
/// when it passes, 0 otherwise (failed, cancelled, unavailable). Waits for the
/// answer, so never call it on the main thread.
@_cdecl("wf_biometry_authenticate")
public func wfBiometryAuthenticate(_ reason: UnsafePointer<CChar>?) -> Int32 {
  guard let reason else { return 0 }
  let context = LAContext()
  // No "Enter Password" button: the fallback is the profile's own password,
  // which the app asks for, not the device's.
  context.localizedFallbackTitle = ""
  let check = BiometryCheck()
  context.evaluatePolicy(
    .deviceOwnerAuthenticationWithBiometrics, localizedReason: String(cString: reason)
  ) { passed, _ in
    check.passed = passed
    check.done.signal()
  }
  check.done.wait()
  return check.passed ? 1 : 0
}
