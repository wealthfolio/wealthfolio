import Tauri
import UIKit

/// A list in a system sheet: a title and a close button, an optional search field, then
/// the rows in sections. Tapping a row closes the sheet.
final class ListSheetController: UIViewController {
  let sheetId: String
  private let args: PresentSheetArgs
  private let events: Channel?
  private var sections: [SheetSectionArgs] = []
  private var icons: [String: UIImage] = [:]

  private let tableView = UITableView(frame: .zero, style: .plain)
  private let emptyLabel = UILabel()
  private var lastFittingHeight: CGFloat = 0

  // The app's colours, or the system's where it sent none.
  private let textColor: UIColor
  private let mutedTextColor: UIColor
  private let activeTextColor: UIColor
  private let separatorColor: UIColor
  private let backgroundColor: UIColor
  private let warningColor: UIColor
  private let errorColor: UIColor

  private enum Metrics {
    static let sideInset: CGFloat = 24
    static let headerTop: CGFloat = 28
    static let headerHeight: CGFloat = 52
    static let headerGap: CGFloat = 8
    static let closeButtonSize: CGFloat = 44
    static let rowHeight: CGFloat = 64
    static let sectionTitleHeight: CGFloat = 52
    static let bottomGap: CGFloat = 12
    static let iconSize: CGFloat = 28
    static let avatarSize: CGFloat = 32
    static let badgeSize: CGFloat = 7
  }

  init(args: PresentSheetArgs, events: Channel?) {
    sheetId = args.sheetId
    self.args = args
    self.events = events
    let color = { (hex: String?, fallback: UIColor) in
      hex.flatMap(UIColor.init(hexRGBA:)) ?? fallback
    }
    textColor = color(args.colors.text, .label)
    mutedTextColor = color(args.colors.mutedText, .secondaryLabel)
    activeTextColor = color(args.colors.activeText, .label)
    separatorColor = color(args.colors.separator, .separator)
    backgroundColor = color(args.colors.background, .systemBackground)
    warningColor = color(args.colors.warning, .systemOrange)
    errorColor = color(args.colors.error, .systemRed)
    super.init(nibName: nil, bundle: nil)
    modalPresentationStyle = .pageSheet
    configurePresentation()
    update(args.content)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

  /// Replaces the rows, such as with the matches for new search text.
  func update(_ content: SheetContentArgs) {
    sections = content.sections
    icons = content.icons.compactMapValues(UIImage.init(base64PNG:))
    emptyLabel.isHidden = !sections.allSatisfy { $0.rows.isEmpty }
    tableView.reloadData()
  }

  private func sendEvent(_ type: String, _ fields: JsonObject = [:]) {
    events?.sendEvent(type, fields.merging(["sheetId": sheetId]) { $1 })
  }

  private func configurePresentation() {
    guard let sheet = sheetPresentationController else { return }
    if args.search == nil {
      // Opens just tall enough for its rows.
      let fitting = UISheetPresentationController.Detent.custom { [weak self] context in
        min(self?.fittingHeight ?? .infinity, context.maximumDetentValue)
      }
      sheet.detents = [fitting, .large()]
    } else {
      // Leaves room for the matches above the keyboard.
      sheet.detents = [.large()]
    }
    sheet.prefersGrabberVisible = true
    // The grabber follows the presentation's light or dark style, not the sheet's.
    sheet.overrideTraitCollection = UITraitCollection(
      userInterfaceStyle: args.dark ? .dark : .light)
  }

  /// A size at the app's text size.
  private func scaled(_ size: CGFloat) -> CGFloat { size * args.textScale }

  /// The system's font in the style of the app's, at the app's text size.
  private func font(_ size: CGFloat, weight: UIFont.Weight = .regular) -> UIFont {
    styled(.systemFont(ofSize: size, weight: weight), size: size)
  }

  /// A system font in the style of the app's, at the app's text size.
  private func styled(_ font: UIFont, size: CGFloat) -> UIFont {
    let design: UIFontDescriptor.SystemDesign =
      switch args.fontStyle {
      case "serif": .serif
      case "mono": .monospaced
      default: .default
      }
    let descriptor = font.fontDescriptor.withDesign(design) ?? font.fontDescriptor
    return UIFont(descriptor: descriptor, size: scaled(size))
  }

  /// The height that shows every row.
  private var fittingHeight: CGFloat {
    tableView.layoutIfNeeded()
    return Metrics.headerTop + scaled(Metrics.headerHeight) + Metrics.headerGap
      + tableView.contentSize.height + Metrics.bottomGap
  }

  // MARK: View

  override func viewDidLoad() {
    super.viewDidLoad()
    overrideUserInterfaceStyle = args.dark ? .dark : .light
    view.backgroundColor = backgroundColor

    let header = makeHeader()
    setUpTableView()
    [header, tableView].forEach(view.addSubview)

    var listTop = header.bottomAnchor
    if let search = args.search {
      let searchBar = makeSearchBar(search)
      setUpEmptyLabel(search)
      [searchBar, emptyLabel].forEach(view.addSubview)
      NSLayoutConstraint.activate([
        searchBar.topAnchor.constraint(equalTo: header.bottomAnchor, constant: 4),
        searchBar.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
        searchBar.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),
        emptyLabel.topAnchor.constraint(equalTo: searchBar.bottomAnchor, constant: 32),
        emptyLabel.leadingAnchor.constraint(
          equalTo: view.leadingAnchor, constant: Metrics.sideInset),
        emptyLabel.trailingAnchor.constraint(
          equalTo: view.trailingAnchor, constant: -Metrics.sideInset),
      ])
      listTop = searchBar.bottomAnchor
    }

    for subview in view.subviews {
      subview.translatesAutoresizingMaskIntoConstraints = false
    }
    applyDirection(to: view)
    // Clear of the camera in landscape, as UIKit keeps the rows and the search field.
    let safeArea = view.safeAreaLayoutGuide
    NSLayoutConstraint.activate([
      header.topAnchor.constraint(equalTo: view.topAnchor, constant: Metrics.headerTop),
      header.leadingAnchor.constraint(
        equalTo: safeArea.leadingAnchor, constant: Metrics.sideInset),
      header.trailingAnchor.constraint(equalTo: safeArea.trailingAnchor, constant: -16),
      header.heightAnchor.constraint(equalToConstant: scaled(Metrics.headerHeight)),
      tableView.topAnchor.constraint(equalTo: listTop, constant: Metrics.headerGap),
      tableView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
      tableView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
      // Without a search field the keyboard never shows, and this is the bottom edge.
      tableView.bottomAnchor.constraint(
        equalTo: args.search == nil ? view.bottomAnchor : view.keyboardLayoutGuide.topAnchor),
    ])
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    guard args.search == nil, let sheet = sheetPresentationController else { return }
    let height = fittingHeight
    guard abs(height - lastFittingHeight) > 0.5 else { return }
    lastFittingHeight = height
    sheet.animateChanges { sheet.invalidateDetents() }
  }

  override func viewDidDisappear(_ animated: Bool) {
    super.viewDidDisappear(animated)
    // Dragged down, closed, after a row's tap, or by the web app.
    if isBeingDismissed { sendEvent("sheetDismissed") }
  }

  /// The app's direction, which may not be the phone's. Views don't inherit it.
  private func applyDirection(to root: UIView) {
    root.semanticContentAttribute = args.rtl ? .forceRightToLeft : .forceLeftToRight
    root.subviews.forEach(applyDirection)
  }

  private func makeHeader() -> UIView {
    let title = UILabel()
    title.text = args.title
    title.font = font(24, weight: .semibold)
    title.textColor = textColor
    title.accessibilityTraits = .header

    let close = UIButton(
      type: .system, primaryAction: UIAction { [weak self] _ in self?.dismiss(animated: true) })
    close.setImage(symbol("xmark", size: 15), for: .normal)
    close.tintColor = textColor
    close.backgroundColor = mutedTextColor.withAlphaComponent(0.15)
    close.layer.cornerRadius = Metrics.closeButtonSize / 2
    close.accessibilityLabel = args.closeLabel
    NSLayoutConstraint.activate([
      close.widthAnchor.constraint(equalToConstant: Metrics.closeButtonSize),
      close.heightAnchor.constraint(equalToConstant: Metrics.closeButtonSize),
    ])
    close.setContentHuggingPriority(.required, for: .horizontal)

    let header = UIStackView(arrangedSubviews: [title, close])
    header.alignment = .center
    header.spacing = 12
    return header
  }

  private func makeSearchBar(_ search: SheetSearchArgs) -> UISearchBar {
    let searchBar = UISearchBar()
    searchBar.searchBarStyle = .minimal
    searchBar.placeholder = search.placeholder
    searchBar.delegate = self
    searchBar.tintColor = activeTextColor
    searchBar.searchTextField.textColor = textColor
    // Made from its own font: UIKit makes the field taller for any other.
    searchBar.searchTextField.font = searchBar.searchTextField.font.map { styled($0, size: 17) }
    searchBar.returnKeyType = .done
    return searchBar
  }

  private func setUpEmptyLabel(_ search: SheetSearchArgs) {
    emptyLabel.text = search.emptyText
    emptyLabel.textColor = mutedTextColor
    emptyLabel.font = font(16)
    emptyLabel.textAlignment = .center
    emptyLabel.numberOfLines = 0
  }

  private func setUpTableView() {
    tableView.dataSource = self
    tableView.delegate = self
    tableView.backgroundColor = .clear
    tableView.separatorColor = separatorColor
    tableView.separatorInset = UIEdgeInsets(
      top: 0, left: Metrics.sideInset, bottom: 0, right: Metrics.sideInset)
    tableView.rowHeight = scaled(Metrics.rowHeight)
    tableView.sectionHeaderTopPadding = 0
    tableView.alwaysBounceVertical = args.search != nil
    tableView.keyboardDismissMode = .onDrag
    tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
  }

  private func symbol(_ name: String, size: CGFloat) -> UIImage? {
    UIImage(
      systemName: name,
      withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: .semibold))
  }
}

// MARK: - Search

extension ListSheetController: UISearchBarDelegate {
  func searchBar(_ searchBar: UISearchBar, textDidChange searchText: String) {
    sendEvent("sheetSearchChanged", ["text": searchText])
  }

  func searchBarSearchButtonClicked(_ searchBar: UISearchBar) {
    searchBar.resignFirstResponder()
  }
}

// MARK: - Rows

extension ListSheetController: UITableViewDataSource, UITableViewDelegate {
  private func row(at indexPath: IndexPath) -> SheetRowArgs {
    sections[indexPath.section].rows[indexPath.row]
  }

  func numberOfSections(in tableView: UITableView) -> Int { sections.count }

  func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
    sections[section].rows.count
  }

  func tableView(_ tableView: UITableView, heightForHeaderInSection section: Int) -> CGFloat {
    sections[section].title == nil ? 0 : scaled(Metrics.sectionTitleHeight)
  }

  func tableView(_ tableView: UITableView, viewForHeaderInSection section: Int) -> UIView? {
    guard let title = sections[section].title else { return nil }
    let label = UILabel()
    // Spaced capitals, as in the web sheet. Arabic letters join, and spacing would
    // pull them apart.
    label.attributedText = NSAttributedString(
      string: title.uppercased(),
      attributes: [
        .font: font(12, weight: .semibold),
        .kern: args.rtl ? 0 : 3.5,
        .foregroundColor: mutedTextColor,
      ])
    label.accessibilityLabel = title
    label.accessibilityTraits = .header
    label.translatesAutoresizingMaskIntoConstraints = false

    let header = UIView()
    header.addSubview(label)
    applyDirection(to: header)
    let safeArea = header.safeAreaLayoutGuide
    NSLayoutConstraint.activate([
      label.leadingAnchor.constraint(equalTo: safeArea.leadingAnchor, constant: Metrics.sideInset),
      label.trailingAnchor.constraint(
        lessThanOrEqualTo: safeArea.trailingAnchor, constant: -Metrics.sideInset),
      label.bottomAnchor.constraint(equalTo: header.bottomAnchor, constant: -10),
    ])
    return header
  }

  func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
    let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
    let row = row(at: indexPath)
    cell.contentConfiguration = contentConfiguration(for: row)
    cell.backgroundColor = .clear
    cell.accessoryView = args.showsChevrons ? makeChevron() : nil
    applyDirection(to: cell)

    cell.accessibilityLabel =
      row.accessibilityLabel ?? [row.title, row.subtitle].compactMap { $0 }.joined(separator: ", ")
    cell.accessibilityTraits = .button
    if row.isActive { cell.accessibilityTraits.insert(.selected) }
    if row.isDisabled { cell.accessibilityTraits.insert(.notEnabled) }
    return cell
  }

  func tableView(_ tableView: UITableView, shouldHighlightRowAt indexPath: IndexPath) -> Bool {
    !row(at: indexPath).isDisabled
  }

  func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
    tableView.deselectRow(at: indexPath, animated: true)
    sendEvent("sheetRowSelected", ["id": row(at: indexPath).id])
    dismiss(animated: true)
  }

  private func contentConfiguration(for row: SheetRowArgs) -> UIListContentConfiguration {
    let color = row.isDisabled ? mutedTextColor : row.isActive ? activeTextColor : textColor
    var content = UIListContentConfiguration.subtitleCell()
    content.text = row.title
    content.textProperties.font = font(18, weight: .semibold)
    content.textProperties.color = color
    content.textProperties.numberOfLines = 1
    content.secondaryText = row.subtitle
    content.secondaryTextProperties.font = font(14)
    content.secondaryTextProperties.color = mutedTextColor
    content.secondaryTextProperties.numberOfLines = 1
    content.directionalLayoutMargins = NSDirectionalEdgeInsets(
      top: 0, leading: Metrics.sideInset, bottom: 0, trailing: Metrics.sideInset)

    if let key = row.iconKey {
      let size = row.isAvatar ? Metrics.avatarSize : Metrics.iconSize
      let placeholder = UIImage(systemName: row.isAvatar ? "person.crop.circle" : "circle")
      content.image = (icons[key] ?? placeholder)?
        .withRenderingMode(row.isAvatar ? .alwaysOriginal : .alwaysTemplate)
      content.imageProperties.tintColor = color
      content.imageProperties.maximumSize = CGSize(width: size, height: size)
      content.imageProperties.cornerRadius = row.isAvatar ? size / 2 : 0
      // The same width for both kinds, so that the titles line up.
      content.imageProperties.reservedLayoutSize = CGSize(
        width: Metrics.avatarSize, height: Metrics.avatarSize)
      content.imageToTextPadding = 16
      if let badge = row.badge {
        let badgeColor = badge == "error" ? errorColor : warningColor
        content.image = content.image.map { withBadge($0, tint: color, badgeColor: badgeColor) }
      }
    }
    return content
  }

  /// The icon in `tint`, with a dot at its top trailing corner.
  private func withBadge(_ icon: UIImage, tint: UIColor, badgeColor: UIColor) -> UIImage {
    let size = icon.size
    return UIGraphicsImageRenderer(size: size).image { _ in
      icon.withTintColor(tint, renderingMode: .alwaysOriginal).draw(at: .zero)
      badgeColor.setFill()
      let x = args.rtl ? 0 : size.width - Metrics.badgeSize
      UIBezierPath(
        ovalIn: CGRect(x: x, y: 0, width: Metrics.badgeSize, height: Metrics.badgeSize)
      ).fill()
    }.withRenderingMode(.alwaysOriginal)
  }

  private func makeChevron() -> UIView {
    let chevron = UIImageView(
      image: symbol(args.rtl ? "chevron.left" : "chevron.right", size: 14))
    chevron.tintColor = mutedTextColor.withAlphaComponent(0.6)
    return chevron
  }
}
