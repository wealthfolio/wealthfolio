import UIKit

/// The tab bar over the bottom edge of the web view. Web content can't be drawn over
/// it, so the web app hides it while something, such as a dialog, should be; it also
/// hides while the keyboard is up.
final class TabBarOverlay: NSObject, UITabBarDelegate {
  /// A tap on a tab, by its id.
  var onSelect: ((String) -> Void)?
  var onHeightChange: ((CGFloat) -> Void)?

  private let bar = SelfSizingTabBar()
  private var tabs: [TabArgs] = []
  private var selectedId: String?
  private var isHiddenByWeb = false
  private var isKeyboardShown = false

  init(host: UIView) {
    super.init()
    bar.delegate = self
    bar.isHidden = true
    bar.alpha = 0
    bar.onHeightChange = { [weak self] height in self?.onHeightChange?(height) }
    if #unavailable(iOS 26) {
      // Without a scroll view that it knows of, an older bar can be see-through.
      bar.scrollEdgeAppearance = bar.standardAppearance
    }
    bar.translatesAutoresizingMaskIntoConstraints = false
    host.addSubview(bar)
    NSLayoutConstraint.activate([
      bar.leadingAnchor.constraint(equalTo: host.leadingAnchor),
      bar.trailingAnchor.constraint(equalTo: host.trailingAnchor),
      bar.bottomAnchor.constraint(equalTo: host.bottomAnchor),
      bar.heightConstraint,
    ])

    let center = NotificationCenter.default
    center.addObserver(
      self, selector: #selector(keyboardWillShow),
      name: UIResponder.keyboardWillShowNotification, object: nil)
    center.addObserver(
      self, selector: #selector(keyboardWillHide),
      name: UIResponder.keyboardWillHideNotification, object: nil)
  }

  /// Shows these tabs. Returns the bar's height, home indicator included.
  func show(_ args: TabBarArgs) -> CGFloat {
    bar.semanticContentAttribute = args.rtl ? .forceRightToLeft : .forceLeftToRight
    bar.overrideUserInterfaceStyle = args.dark ? .dark : .light
    let tint = args.tint.flatMap(UIColor.init(hexRGBA:))
    bar.tintColor = tint
    if #available(iOS 26, *) {
      // One colour for every icon, as in the web bar: the selected tab has a pill.
      bar.unselectedItemTintColor = tint
    } else {
      bar.unselectedItemTintColor = tint?.withAlphaComponent(0.5)
    }

    tabs = args.tabs
    bar.setItems(args.tabs.enumerated().map(makeItem), animated: false)
    select(args.selectedId)
    updateVisibility(animated: false)
    bar.superview?.layoutIfNeeded()
    bar.updateHeight()
    return bar.heightConstraint.constant
  }

  func select(_ id: String?) {
    selectedId = id
    let index = tabs.firstIndex { $0.id == id }
    bar.selectedItem = index.flatMap { bar.items?[$0] }
  }

  func setHiddenByWeb(_ hidden: Bool) {
    isHiddenByWeb = hidden
    updateVisibility(animated: true)
  }

  /// Back to the start: no tabs, not shown.
  func reset() {
    tabs = []
    selectedId = nil
    isHiddenByWeb = false
    bar.setItems([], animated: false)
    updateVisibility(animated: false)
  }

  // MARK: UITabBarDelegate

  func tabBar(_ tabBar: UITabBar, didSelect item: UITabBarItem) {
    guard tabs.indices.contains(item.tag) else { return }
    let tab = tabs[item.tag]
    if tab.isAction {
      // UIKit finishes selecting the tapped item after this call.
      DispatchQueue.main.async { self.select(self.selectedId) }
    }
    onSelect?(tab.id)
  }

  // MARK: Private

  private func makeItem(index: Int, tab: TabArgs) -> UITabBarItem {
    let icon = tab.icon.flatMap(UIImage.init(base64PNG:)) ?? UIImage(systemName: "circle")
    let image = icon?.withRenderingMode(.alwaysTemplate)
    let item = UITabBarItem(title: nil, image: image, tag: index)
    item.accessibilityLabel = tab.title
    // iOS 27 loses the item's label once the tabs have been replaced twice, such as by a
    // rotation there and back. VoiceOver then reads the image's.
    image?.accessibilityLabel = tab.title
    item.accessibilityIdentifier = tab.id
    return item
  }

  private func updateVisibility(animated: Bool) {
    let isVisible = !tabs.isEmpty && !isHiddenByWeb && !isKeyboardShown
    if isVisible { bar.isHidden = false }
    let fade = { self.bar.alpha = isVisible ? 1 : 0 }
    // A later call may have shown the bar again while this one faded it out.
    let finish = { (_: Bool) in self.bar.isHidden = self.bar.alpha == 0 }
    guard animated else {
      fade()
      finish(true)
      return
    }
    UIView.animate(
      withDuration: 0.2, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction],
      animations: fade, completion: finish)
  }

  @objc private func keyboardWillShow(_ notification: Notification) {
    // A rotation can announce a keyboard without a height, and never its hiding.
    let frame = notification.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
    isKeyboardShown = (frame?.height ?? 0) > 0
    updateVisibility(animated: true)
  }

  @objc private func keyboardWillHide() {
    isKeyboardShown = false
    updateVisibility(animated: true)
  }
}

/// A tab bar that keeps the height UIKit wants for it, home indicator included, and
/// says when that changes, such as on rotation.
private final class SelfSizingTabBar: UITabBar {
  private(set) lazy var heightConstraint = heightAnchor.constraint(equalToConstant: 49)
  var onHeightChange: ((CGFloat) -> Void)?

  func updateHeight() {
    let width = bounds.width > 0 ? bounds.width : superview?.bounds.width ?? 0
    let height = sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
    guard abs(heightConstraint.constant - height) > 0.5 else { return }
    heightConstraint.constant = height
    onHeightChange?(height)
  }

  override func safeAreaInsetsDidChange() {
    super.safeAreaInsetsDidChange()
    updateHeight()
  }

  override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
    super.traitCollectionDidChange(previousTraitCollection)
    updateHeight()
  }
}
