import UIKit
import WebKit

/// Pull to refresh for the web app's pages. The page bounces as any WebKit scroll view
/// does; this follows the finger, and shows a spinner over the page.
///
/// It only reads the scroll view. A UIRefreshControl would hold the page down with it while
/// it spins, but WebKit moves the page back as soon as its content changes, which is what a
/// refresh does. So the web app holds the page down.
final class PullToRefresh: NSObject {
  /// How far the page has to be pulled down, in points. The finger travels about twice
  /// as far, as the page resists.
  private static let threshold: CGFloat = 90
  /// Below this the pull may just be the end of a scroll, and the spinner has no room.
  private static let deadZone: CGFloat = 40

  /// The user let go of a page that was pulled far enough.
  var onRefresh: (() -> Void)?

  private let host: UIView
  private let spinner = RefreshSpinner()
  private let feedback = UIImpactFeedbackGenerator(style: .light)
  private var pan: UIPanGestureRecognizer?
  private weak var scrollView: UIScrollView?
  private var start = CGPoint.zero
  private var vibrates = true
  private var isArmed = false
  private var isRefreshing = false

  init(host: UIView) {
    self.host = host
    super.init()
  }

  /// Follows the touch that has just gone down at `point` in the web view, on a page that
  /// is at its top. False if no scroll view is there to follow.
  func follow(touchAt point: CGPoint, in webview: WKWebView, args: FollowPullArgs) -> Bool {
    // One refresh at a time.
    if isRefreshing { return true }
    stopFollowing()
    guard let scrollView = pageScrollView(at: point, in: webview) else { return false }
    self.scrollView = scrollView
    start = webview.convert(point, to: host)
    vibrates = args.vibrates
    pan = scrollView.panGestureRecognizer
    pan?.addTarget(self, action: #selector(panChanged))

    spinner.overrideUserInterfaceStyle = args.dark ? .dark : .light
    spinner.accessibilityLabel = args.label
    spinner.place(in: host, top: max(CGFloat(args.top), host.safeAreaInsets.top))
    return true
  }

  /// Ends the refresh.
  func finish() {
    guard isRefreshing else { return }
    isRefreshing = false
    spinner.hide()
  }

  /// Back to the start, for another page load.
  func reset() {
    stopFollowing()
    isRefreshing = false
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
    if vibrates, progress > 0, spinner.isHidden { feedback.prepare() }
    if vibrates, progress == 1, !isArmed { feedback.impactOccurred() }
    isArmed = progress == 1
    spinner.show(progress: progress)
  }

  private func refresh() {
    isRefreshing = true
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

/// The spinner of a UIRefreshControl: its spokes appear one by one with the pull, and then
/// it spins. Touches go through it.
private final class RefreshSpinner: UIActivityIndicatorView {
  private static let spokes: CGFloat = 8
  /// The height of the space that the web app keeps open during a refresh.
  private static let gap: CGFloat = 60
  private let shownSpokes = CAShapeLayer()
  private var centerConstraint: NSLayoutConstraint?

  init() {
    super.init(frame: .zero)
    style = .medium
    hidesWhenStopped = false
    isHidden = true
    isUserInteractionEnabled = false
    isAccessibilityElement = true
    translatesAutoresizingMaskIntoConstraints = false
    shownSpokes.fillColor = nil
    shownSpokes.strokeColor = UIColor.black.cgColor
  }

  required init(coder: NSCoder) { fatalError("Not made from a storyboard") }

  override func layoutSubviews() {
    super.layoutSubviews()
    // A pie, drawn as a thick ring, that starts half a spoke before the top one.
    let start = -CGFloat.pi / 2 - .pi / Self.spokes
    let radius = bounds.width / 2
    shownSpokes.frame = bounds
    shownSpokes.lineWidth = 2 * radius
    shownSpokes.path =
      UIBezierPath(
        arcCenter: CGPoint(x: bounds.midX, y: bounds.midY), radius: radius,
        startAngle: start, endAngle: start + 2 * .pi, clockwise: true
      ).cgPath
  }

  /// Puts the spinner in the middle of the space that a pull opens below `top`.
  func place(in host: UIView, top: CGFloat) {
    if superview !== host {
      host.addSubview(self)
      centerConstraint = centerYAnchor.constraint(equalTo: host.topAnchor)
      centerConstraint?.isActive = true
      centerXAnchor.constraint(equalTo: host.centerXAnchor).isActive = true
    }
    centerConstraint?.constant = top + Self.gap / 2
  }

  func show(progress: CGFloat) {
    layer.removeAllAnimations()
    alpha = 1
    transform = .identity
    isHidden = progress == 0
    layer.mask = shownSpokes
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    shownSpokes.strokeEnd = (progress * Self.spokes).rounded(.down) / Self.spokes
    CATransaction.commit()
  }

  func spin() {
    layer.mask = nil
    startAnimating()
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
      self.stopAnimating()
    }
  }
}
