import Foundation
import WidgetKit

#if os(macOS)
  import Security
#endif

// Writes the widgets' snapshot into the App Group folder the widget extension
// reads. Called from Rust (`apps/tauri/src/widget.rs`). The iOS app compiles
// this file in its Xcode target; `apps/tauri/build.rs` compiles it for macOS.
// Keep the group id and file name in step with WealthfolioWidget.swift.
#if os(macOS)
  // Developer ID apps on macOS use a team-prefixed group.
  private let appGroupIdentifier = "DYDJ2RNL5H.com.teymz.wealthfolio"
#else
  private let appGroupIdentifier = "group.com.teymz.wealthfolio"
#endif
/// One file per app id, so a development build never overwrites the
/// installed app's widgets. Each widget reads its own app's file.
private let snapshotFileName =
  "\(Bundle.main.bundleIdentifier ?? "com.teymz.wealthfolio").widget-snapshot.json"

#if os(macOS)
  /// Development builds aren't signed for the group. Touching its folder
  /// anyway makes macOS ask the user, so they skip the widgets instead.
  private let hasWidgets: Bool = {
    guard let task = SecTaskCreateFromSelf(nil),
      let groups = SecTaskCopyValueForEntitlement(
        task, "com.apple.security.application-groups" as CFString, nil) as? [String]
    else { return false }
    return groups.contains(appGroupIdentifier)
  }()
#else
  /// An app built without the widget extension has no widgets to feed.
  private let hasWidgets: Bool = {
    guard let plugIns = Bundle.main.builtInPlugInsURL else { return false }
    return FileManager.default.fileExists(
      atPath: plugIns.appendingPathComponent("WealthfolioWidget.appex").path)
  }()
#endif

private func snapshotURL() -> URL? {
  FileManager.default
    .containerURL(forSecurityApplicationGroupIdentifier: appGroupIdentifier)?
    .appendingPathComponent(snapshotFileName)
}

/// Returns 1 when this build has widgets to feed; call it before the others.
/// `public` keeps the symbols global in release builds.
@_cdecl("wf_widget_available")
public func wfWidgetAvailable() -> Int32 {
  hasWidgets ? 1 : 0
}

private final class WidgetCheck: @unchecked Sendable {
  let done = DispatchSemaphore(value: 0)
  var result: Int32 = -1
}

/// Returns 1 when the user has added at least one of the widgets, 0 when none,
/// and -1 when the system doesn't say. Waits for the system's answer, so never
/// call it on the main thread.
@_cdecl("wf_widget_in_use")
public func wfWidgetInUse() -> Int32 {
  let check = WidgetCheck()
  WidgetCenter.shared.getCurrentConfigurations { widgets in
    if case .success(let widgets) = widgets { check.result = widgets.isEmpty ? 0 : 1 }
    check.done.signal()
  }
  guard check.done.wait(timeout: .now() + 5) == .success else { return -1 }
  return check.result
}

/// Returns 0 on success.
@_cdecl("wf_widget_write_snapshot")
public func wfWidgetWriteSnapshot(_ json: UnsafePointer<CChar>?) -> Int32 {
  guard let json, var url = snapshotURL() else { return 1 }
  let data = Data(bytes: json, count: strlen(json))
  do {
    #if os(iOS)
      // Readable once the phone has been unlocked after a restart, so the
      // lock-screen widget can draw; amounts there are still redacted while locked.
      try data.write(
        to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    #else
      try data.write(to: url, options: [.atomic])
    #endif
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try url.setResourceValues(values)
  } catch {
    return 1
  }
  WidgetCenter.shared.reloadAllTimelines()
  return 0
}

/// Returns 0 when the snapshot is gone, including when there was none.
@_cdecl("wf_widget_clear_snapshot")
public func wfWidgetClearSnapshot() -> Int32 {
  guard let url = snapshotURL() else { return 1 }
  if FileManager.default.fileExists(atPath: url.path) {
    do {
      try FileManager.default.removeItem(at: url)
    } catch {
      return 1
    }
  }
  WidgetCenter.shared.reloadAllTimelines()
  return 0
}
