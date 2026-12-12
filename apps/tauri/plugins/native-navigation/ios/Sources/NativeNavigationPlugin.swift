import SwiftRs
import Tauri
import UIKit
import WebKit

/// UIKit navigation over the web app: a tab bar and list sheets. The commands below are
/// called from `apps/frontend/src/adapters/tauri/native-navigation.ts`, which also
/// listens to the events.
final class NativeNavigationPlugin: Plugin {
  private weak var webview: WKWebView?
  private var tabBar: TabBarOverlay?
  private weak var sheet: ListSheetController?
  private var pageLoads: NSKeyValueObservation?

  @objc public override func load(webview: WKWebView) {
    self.webview = webview
    // A reload, such as on locking the app or switching profiles, ends the web app
    // without a goodbye: what it had put on screen must not stay over the next page.
    pageLoads = webview.observe(\.isLoading, options: [.new]) { [weak self] _, change in
      guard change.newValue == true else { return }
      self?.tabBar?.reset()
      self?.sheet?.dismiss(animated: false)
    }
  }

  // MARK: Tab bar

  /// Shows the tab bar with these tabs, and answers with its height, for the web app to
  /// keep its content clear of it. Events: `tabSelected` {id} and
  /// `tabBarHeightChanged` {height}.
  @objc public func setTabBar(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(TabBarArgs.self)
    DispatchQueue.main.async {
      guard let tabBar = self.tabBar ?? self.makeTabBar() else {
        invoke.reject("There is no view to show the tab bar in")
        return
      }
      self.tabBar = tabBar
      invoke.resolve(["height": Double(tabBar.show(args))])
    }
  }

  /// Marks the current route's tab, or none.
  @objc public func selectTab(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SelectTabArgs.self)
    DispatchQueue.main.async {
      self.tabBar?.select(args.id)
      invoke.resolve()
    }
  }

  @objc public func setTabBarHidden(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SetTabBarHiddenArgs.self)
    DispatchQueue.main.async {
      self.tabBar?.setHiddenByWeb(args.hidden)
      invoke.resolve()
    }
  }

  private func makeTabBar() -> TabBarOverlay? {
    guard let host = manager.viewController?.view ?? webview?.superview else { return nil }
    let tabBar = TabBarOverlay(host: host)
    tabBar.onSelect = { [weak self] id in
      self?.trigger("tabSelected", data: ["id": id] as JSObject)
    }
    tabBar.onHeightChange = { [weak self] height in
      self?.trigger("tabBarHeightChanged", data: ["height": Double(height)] as JSObject)
    }
    return tabBar
  }

  // MARK: Sheets

  /// Presents a list sheet. Its events carry its `sheetId`: `sheetRowSelected` {id},
  /// `sheetSearchChanged` {text} and `sheetDismissed`.
  @objc public func presentSheet(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(PresentSheetArgs.self)
    DispatchQueue.main.async {
      guard let presenter = self.manager.viewController, presenter.presentedViewController == nil
      else {
        invoke.reject("The sheet can't be presented now")
        return
      }
      let sheet = ListSheetController(args: args) { [weak self] event in
        self?.send(event, of: args.sheetId)
      }
      self.sheet = sheet
      presenter.present(sheet, animated: true)
      invoke.resolve()
    }
  }

  /// Replaces the rows of a sheet, if it is still shown.
  @objc public func updateSheet(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(UpdateSheetArgs.self)
    DispatchQueue.main.async {
      self.sheet(withId: args.sheetId)?.update(args.content)
      invoke.resolve()
    }
  }

  /// Closes a sheet, if it is still shown.
  @objc public func dismissSheet(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(DismissSheetArgs.self)
    DispatchQueue.main.async {
      if let sheet = self.sheet(withId: args.sheetId), !sheet.isBeingDismissed {
        sheet.dismiss(animated: true)
      }
      invoke.resolve()
    }
  }

  private func sheet(withId id: String) -> ListSheetController? {
    sheet?.sheetId == id ? sheet : nil
  }

  private func send(_ event: ListSheetController.Event, of sheetId: String) {
    switch event {
    case .rowSelected(let id):
      trigger("sheetRowSelected", data: ["sheetId": sheetId, "id": id] as JSObject)
    case .searchChanged(let text):
      trigger("sheetSearchChanged", data: ["sheetId": sheetId, "text": text] as JSObject)
    case .dismissed:
      trigger("sheetDismissed", data: ["sheetId": sheetId] as JSObject)
    }
  }
}

@_cdecl("init_plugin_native_navigation")
func initPlugin() -> Plugin {
  return NativeNavigationPlugin()
}
