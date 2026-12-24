import UIKit
import WebKit

/// Pull to refresh for the web app's pages. The page bounces as any WebKit scroll view
/// does; this follows the finger, and shows a spinner over the page.
///
/// It only reads the scroll view. A UIRefreshControl would hold the page down while it
/// spins, but WebKit moves the page back as soon as its content changes, which is what a
/// refresh does.
final class PullToRefresh: NSObject {
  /// How far the page has to be pulled down, in points. The finger travels about twice
  /// as far, as the page resists.
  private static let threshold: CGFloat = 90
  /// Below this the pull may just be the end of a scroll.
  private static let deadZone: CGFloat = 20
  /// A refresh can take no time: the spinner must not be a flash.
  private static let minimumDuration: TimeInterval = 0.6

  /// The user let go of a page that was pulled far enough.
  var onRefresh: (() -> Void)?

  private let host: UIView
  private let spinner = RefreshSpinner()
  private let feedback = UIImpactFeedbackGenerator(style: .light)
  private var pan: UIPanGestureRecognizer?
  private weak var scrollView: UIScrollView?
  private var start = CGPoint.zero
  private var isArmed = false
  private var refreshStart: Date?

  init(host: UIView) {
    self.host = host
    super.init()
  }

  /// Follows the touch that has just gone down at `point` in the web view, on a page that
  /// is at its top. False if no scroll view is there to follow.
  func follow(touchAt point: CGPoint, in webview: WKWebView, args: FollowPullArgs) -> Bool {
    // One refresh at a time.
    if refreshStart != nil { return true }
    stopFollowing()
    guard let scrollView = pageScrollView(at: point, in: webview) else { return false }
    self.scrollView = scrollView
    start = webview.convert(point, to: host)
    pan = scrollView.panGestureRecognizer
    pan?.addTarget(self, action: #selector(panChanged))

    spinner.overrideUserInterfaceStyle = args.dark ? .dark : .light
    spinner.accessibilityLabel = args.label
    spinner.place(in: host, top: max(CGFloat(args.top), host.safeAreaInsets.top))
    return true
  }

  /// Ends the refresh.
  func finish() {
    guard let refreshStart else { return }
    let remaining = Self.minimumDuration + refreshStart.timeIntervalSinceNow
    DispatchQueue.main.asyncAfter(deadline: .now() + max(0, remaining)) {
      // Unless a page load has ended it, and another has begun.
      guard self.refreshStart == refreshStart else { return }
      self.refreshStart = nil
      self.spinner.hide()
    }
  }

  /// Back to the start, for another page load.
  func reset() {
    stopFollowing()
    refreshStart = nil
    spinner.hide()
  }

  // MARK: Private

  /// The scroll view of the page at `point`: WebKit gives each scrolling element its own.
  /// Smaller ones in the page, and those that scroll sideways, are passed over.
  private func pageScrollView(at point: CGPoint, in webview: WKWebView) -> UIScrollView? {
    // In landscape the pages keep clear of the sides of the screen.
    let bounds = webview.bounds.inset(by: webview.safeAreaInsets)
    var view = webview.hitTest(point, with: nil)
    while let current = view, current !== webview.scrollView {
      if let scrollView = current as? UIScrollView,
        scrollView.isScrollEnabled,
        scrollView.bounds.width >= bounds.width - 1,
        scrollView.bounds.height >= bounds.height / 2,
        scrollView.contentSize.width <= scrollView.bounds.width + 1
      {
        return scrollView
      }
      view = current.superview
    }
    return nil
  }

  @objc private func panChanged(_ pan: UIPanGestureRecognizer) {
    switch pan.state {
    case .began where (scrollView?.contentOffset.y ?? 0) > 0:
      // Another touch, further down the page: the one to follow was only a tap.
      stopFollowing()
    case .began, .changed:
      updatePull()
    case .ended:
      updatePull()
      let refreshes = isArmed
      stopFollowing(hidesSpinner: !refreshes)
      if refreshes { refresh() }
    default:
      stopFollowing()
    }
  }

  private func updatePull() {
    guard let scrollView, let pan else { return }
    let distance = -scrollView.contentOffset.y
    // A swipe that is more than a little sideways is meant for something else. (The pan's
    // own translation leaves the sideways part out.)
    let finger = pan.location(in: host)
    let isVertical = finger.y - start.y > 2 * abs(finger.x - start.x)
    let pull = isVertical ? max(0, distance - Self.deadZone) : 0
    let progress = min(1, pull / (Self.threshold - Self.deadZone))
    if progress > 0, spinner.isHidden { feedback.prepare() }
    if progress == 1, !isArmed { feedback.impactOccurred() }
    isArmed = progress == 1
    spinner.show(progress: progress)
  }

  private func refresh() {
    refreshStart = Date()
    spinner.spin()
    onRefresh?()
  }

  private func stopFollowing(hidesSpinner: Bool = true) {
    pan?.removeTarget(self, action: nil)
    pan = nil
    scrollView = nil
    isArmed = false
    if hidesSpinner { spinner.hide() }
  }
}

/// A spinner in a small disc, which grows and turns with the pull. Touches go through it.
private final class RefreshSpinner: UIVisualEffectView {
  private static let diameter: CGFloat = 40
  private let indicator = UIActivityIndicatorView(style: .medium)
  private var topConstraint: NSLayoutConstraint?

  init() {
    if #available(iOS 26, *) {
      super.init(effect: UIGlassEffect(style: .regular))
    } else {
      super.init(effect: UIBlurEffect(style: .systemThickMaterial))
    }
    isHidden = true
    isUserInteractionEnabled = false
    isAccessibilityElement = true
    clipsToBounds = true
    layer.cornerRadius = Self.diameter / 2
    indicator.hidesWhenStopped = false
    indicator.translatesAutoresizingMaskIntoConstraints = false
    translatesAutoresizingMaskIntoConstraints = false
    contentView.addSubview(indicator)
    NSLayoutConstraint.activate([
      widthAnchor.constraint(equalToConstant: Self.diameter),
      heightAnchor.constraint(equalToConstant: Self.diameter),
      indicator.centerXAnchor.constraint(equalTo: contentView.centerXAnchor),
      indicator.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
    ])
  }

  required init?(coder: NSCoder) { nil }

  /// Puts the spinner in the space that a pull opens below `top`.
  func place(in host: UIView, top: CGFloat) {
    if superview !== host {
      host.addSubview(self)
      topConstraint = topAnchor.constraint(equalTo: host.topAnchor)
      topConstraint?.isActive = true
      centerXAnchor.constraint(equalTo: host.centerXAnchor).isActive = true
    }
    topConstraint?.constant = top + 8
  }

  func show(progress: CGFloat) {
    layer.removeAllAnimations()
    isHidden = progress == 0
    alpha = progress
    let scale = 0.5 + progress / 2
    transform = CGAffineTransform(scaleX: scale, y: scale)
    indicator.transform = CGAffineTransform(rotationAngle: progress * .pi)
  }

  func spin() {
    show(progress: 1)
    indicator.startAnimating()
    UIAccessibility.post(notification: .announcement, argument: accessibilityLabel)
  }

  func hide() {
    guard !isHidden else { return }
    UIView.animate(withDuration: 0.2, delay: 0, options: .beginFromCurrentState) {
      self.alpha = 0
      self.transform = CGAffineTransform(scaleX: 0.5, y: 0.5)
    } completion: { finished in
      // Not if another pull has shown it since.
      guard finished else { return }
      self.isHidden = true
      self.indicator.stopAnimating()
    }
  }
}
