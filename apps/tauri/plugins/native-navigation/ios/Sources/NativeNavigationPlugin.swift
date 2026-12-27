import SwiftRs
import Tauri
import UIKit
import WebKit

/// UIKit navigation over the web app: a tab bar, list sheets, and pull to refresh. The
/// commands below are called from `apps/frontend/src/adapters/tauri/native-navigation.ts`.
///
/// Events go to the channel that the web app opens with `listen`. Tauri's plugin
/// listeners would not do: commands that add and remove them run on another queue than
/// UIKit's events, on the same unguarded dictionary.
final class NativeNavigationPlugin: Plugin {
  private weak var webview: WKWebView?
  private var tabBar: TabBarOverlay?
  private weak var sheet: ListSheetController?
  private var pullToRefresh: PullToRefresh?
  /// The current page's, used on the main queue.
  private var events: Channel?
  private var pageLoads: NSKeyValueObservation?

  @objc public override func load(webview: WKWebView) {
    self.webview = webview
    // A reload, such as on locking the app or switching profiles, ends the web app
    // without a goodbye: what it had put on screen must not stay over the next page.
    pageLoads = webview.observe(\.isLoading, options: [.new]) { [weak self] _, change in
      guard change.newValue == true else { return }
      self?.tabBar?.reset()
      self?.sheet?.dismiss(animated: false)
      self?.pullToRefresh?.reset()
    }
  }

  /// Opens the channel for the events below. Once per page: Tauri keeps every channel
  /// that it is sent.
  @objc public func listen(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ListenArgs.self)
    DispatchQueue.main.async {
      self.events = args.onEvent
      invoke.resolve()
    }
  }

  // MARK: Tab bar

  /// Shows the tab bar with these tabs, and answers with its height, for the web app to
  /// keep its content clear of it.
  @objc public func setTabBar(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(TabBarArgs.self)
    DispatchQueue.main.async {
      guard let tabBar = self.makeTabBarIfNeeded() else {
        invoke.reject("There is no view to show the tab bar in")
        return
      }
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
      // Also before the bar has tabs, for it to stay hidden once it gets them.
      self.makeTabBarIfNeeded()?.setHiddenByWeb(args.hidden)
      invoke.resolve()
    }
  }

  /// What the views over the web app are added to.
  private var host: UIView? { manager.viewController?.view ?? webview?.superview }

  private func makeTabBarIfNeeded() -> TabBarOverlay? {
    if let tabBar { return tabBar }
    guard let host else { return nil }
    let tabBar = TabBarOverlay(host: host)
    tabBar.onSelect = { [weak self] id in self?.events?.sendEvent("tabSelected", ["id": id]) }
    tabBar.onHeightChange = { [weak self] height in
      self?.events?.sendEvent("tabBarHeightChanged", ["height": Double(height)])
    }
    self.tabBar = tabBar
    return tabBar
  }

  // MARK: Sheets

  @objc public func presentSheet(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(PresentSheetArgs.self)
    DispatchQueue.main.async {
      guard let presenter = self.manager.viewController, presenter.presentedViewController == nil
      else {
        invoke.reject("The sheet can't be presented now")
        return
      }
      let sheet = ListSheetController(args: args, events: self.events)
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

  // MARK: Pull to refresh

  /// Follows a touch that has just gone down on a page at its top. Answers whether it
  /// could: if not, the web app has to follow the touch itself.
  @objc public func followPull(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(FollowPullArgs.self)
    DispatchQueue.main.async {
      guard let webview = self.webview, let pullToRefresh = self.makePullToRefreshIfNeeded()
      else {
        invoke.resolve(["isFollowed": false])
        return
      }
      let point = CGPoint(x: args.x, y: args.y)
      let isFollowed = pullToRefresh.follow(touchAt: point, in: webview, args: args)
      invoke.resolve(["isFollowed": isFollowed])
    }
  }

  /// Takes the spinner away, once the refresh is done.
  @objc public func finishRefresh(_ invoke: Invoke) {
    DispatchQueue.main.async {
      self.pullToRefresh?.finish()
      invoke.resolve()
    }
  }

  private func makePullToRefreshIfNeeded() -> PullToRefresh? {
    if let pullToRefresh { return pullToRefresh }
    guard let host else { return nil }
    let pullToRefresh = PullToRefresh(host: host)
    pullToRefresh.onRefresh = { [weak self] in self?.events?.sendEvent("refreshRequested") }
    self.pullToRefresh = pullToRefresh
    return pullToRefresh
  }
}

@_cdecl("init_plugin_native_navigation")
func initPlugin() -> Plugin {
  return NativeNavigationPlugin()
}
