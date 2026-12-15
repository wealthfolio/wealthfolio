import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Where the period's money went, as a list under one stacked bar or as a map
/// of tiles.
struct SpendingDistribution: View {
    @Environment(AppModel.self) private var app
    let part: LoadablePart<SpendingOverview>
    @AppStorage("spending-where-view") private var layout = Layout.list

    enum Layout: String {
        case list, map
    }

    var body: some View {
        VStack(spacing: 10) {
            CardTitle(L10n.t("spending:tabContent.whereItWent")) {
                ChipPicker(
                    options: [
                        (.list, L10n.t("spending:tabContent.listView")),
                        (.map, L10n.t("spending:tabContent.mapView")),
                    ],
                    selection: $layout,
                    fit: .small
                )
                .padding(2)
                .background(Capsule().fill(Theme.card.opacity(0.4)).strokeBorder(Theme.border.opacity(0.6), lineWidth: 0.5))
                .fixedSize()
                .accessibilityElement(children: .contain)
                .accessibilityLabel(L10n.t("spending:tabContent.whereItWentView"))
                NotInNativeLink(title: L10n.t("spending:tabContent.stageWhereLabel"), image: "ph-chart-pie") {
                    CardLinkText(L10n.t("spending:tabContent.viewAll"))
                }
            }
            if let overview = part.value {
                Group {
                    if overview.categories.isEmpty || overview.distributionTotal <= 0 {
                        VStack(spacing: 8) {
                            Text(L10n.t(overview.accountCount == 0
                                ? "spending:tabContent.noAccountsSelected"
                                : "spending:hierarchy.noCategorizedSpending"))
                                .font(Theme.textSM)
                                .foregroundStyle(Theme.mutedForeground)
                                .multilineTextAlignment(.center)
                            if overview.accountCount == 0 {
                                NavigationLink {
                                    MoreDestination.settings.screen
                                } label: {
                                    CardLinkText(L10n.t("spending:tabContent.openSpendingSettings"))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .frame(maxWidth: .infinity, minHeight: 80)
                    } else if layout == .map {
                        CategoryMap(overview: overview).frame(height: 220)
                    } else {
                        CategoryList(overview: overview)
                    }
                }
                .dashboardCard()
                .opacity(part.isStale ? 0.5 : 1)
            } else if let message = part.errorMessage {
                PartError(title: L10n.t("spending:tabContent.loadError"), message: message) { app.noteLocalChange() }
            } else {
                ProgressView().frame(maxWidth: .infinity, minHeight: 160).dashboardCard()
            }
        }
    }
}

extension SpendingCategoryAmount {
    /// `.uncategorized` is named by the row it is drawn in.
    var title: String {
        switch kind {
        case .savings: L10n.t("spending:cashFlow.saving")
        case .uncategorized: L10n.t("spending:dashboard.uncategorized")
        case .category: Labels.spendingCategory(categoryId, name: name)
        }
    }

    @MainActor var tint: Color {
        kind == .savings ? Theme.saving : Color(stored: color) ?? Theme.spending
    }
}

private struct CategoryList: View {
    @Environment(AppModel.self) private var app
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .footnote) private var amountWidth: CGFloat = 84
    let overview: SpendingOverview
    @State private var expanded: Set<String> = []

    var body: some View {
        let fold = SpendingFold(overview.categories, showing: 7)
        VStack(spacing: 2) {
            bar(fold)
                .frame(height: 12)
                .padding(.bottom, 10)
            if overview.groups.isEmpty {
                flat(fold)
            } else {
                ForEach(overview.groups, id: \.id) { group($0) }
            }
        }
    }

    /// Each piece a step fainter than the one before.
    private static func opacity(_ index: Int) -> Double { 0.85 - Double(index) * 0.05 }

    private func bar(_ fold: SpendingFold) -> some View {
        GeometryReader { geometry in
            HStack(spacing: 1) {
                ForEach(Array(fold.shown.enumerated()), id: \.offset) { index, row in
                    Rectangle()
                        .fill(row.tint.opacity(Self.opacity(index)))
                        .frame(width: max(1, geometry.size.width * row.share.double - 1))
                        .help("\(row.title) — \(amount(row.amount)) (\(share(row.share)))")
                }
                if fold.restAmount > 0 {
                    Rectangle()
                        .fill(Theme.spending.opacity(Self.opacity(fold.shown.count)))
                        .frame(width: max(1, geometry.size.width * fold.restShare.double - 1))
                        .help("\(L10n.t("spending:hero.other")) — \(amount(fold.restAmount)) (\(share(fold.restShare)))")
                }
            }
            .frame(width: geometry.size.width, alignment: .leading)
            .background(Theme.foreground.opacity(0.1))
            .clipShape(Capsule())
        }
        .accessibilityHidden(true)
    }

    private func amount(_ value: Decimal) -> String {
        app.formatter.amount(value, currency: overview.currency)
    }

    private func share(_ value: Decimal) -> String {
        app.formatter.percent(value, signed: false, digits: 1)
    }

    @ViewBuilder private func flat(_ fold: SpendingFold) -> some View {
        ForEach(Array(fold.shown.enumerated()), id: \.offset) { index, item in
            row(item.title, item.amount, item.share) {
                Circle().fill(item.tint.opacity(Self.opacity(index))).frame(width: 10, height: 10)
            }
        }
        if let item = fold.uncategorized {
            row(L10n.t("spending:tabContent.uncategorizedImprove"), item.amount, item.share) {
                PhIcon("ph-warning-circle", size: 12).foregroundStyle(Theme.mutedForeground)
            }
            .padding(.horizontal, 6)
            .overlay {
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(Theme.border, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
            }
            .padding(.horizontal, -6)
        }
        if fold.restCount > 0 {
            Text(verbatim: "\(L10n.plural("spending:tabContent.plusMore", count: fold.restCount)) · \(amount(fold.restAmount))")
                .font(Theme.textXS)
                .foregroundStyle(Theme.mutedForeground.opacity(0.8))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 4)
        }
    }

    @ViewBuilder private func group(_ group: SpendingCategoryGroup) -> some View {
        let isOpen = expanded.contains(group.id)
        let tint = group.kind == .savings ? Theme.saving : Color(stored: group.color) ?? Theme.spending
        Button {
            withAnimation(reduceMotion ? nil : .snappy) {
                if isOpen { expanded.remove(group.id) } else { expanded.insert(group.id) }
            }
        } label: {
            row(name(group), group.amount, group.share, isGroup: true) {
                HStack(spacing: 10) {
                    Group {
                        if isOpen { PhIcon("ph-caret-down", size: 12) } else { PhIcon("ph-caret-right", size: 12) }
                    }
                    .foregroundStyle(Theme.mutedForeground.opacity(0.8))
                    Circle().fill(tint).frame(width: 10, height: 10)
                }
            }
        }
        .buttonStyle(.plain)
        .accessibilityValue(L10n.t(isOpen ? "native:expanded" : "native:collapsed"))
        if isOpen {
            ForEach(Array(group.categories.enumerated()), id: \.offset) { _, item in
                let isUncategorized = item.kind == .uncategorized
                row(
                    isUncategorized ? L10n.t("spending:tabContent.uncategorizedReview") : item.title,
                    item.amount, item.share, isQuiet: isUncategorized
                ) {
                    Circle()
                        .fill(item.kind == .category ? Color(stored: item.color) ?? tint : tint)
                        .frame(width: 8, height: 8)
                        .padding(.leading, 23)
                }
            }
        }
    }

    private func name(_ group: SpendingCategoryGroup) -> String {
        switch group.kind {
        case .budget: Labels.budgetGroup(group.id, name: group.name)
        case .savings: L10n.t("spending:cashFlow.saving")
        case .other: group.name.isEmpty ? L10n.t("spending:hero.other") : Labels.budgetGroup(group.id, name: group.name)
        }
    }

    private func row(
        _ name: String, _ value: Decimal, _ share: Decimal,
        isGroup: Bool = false, isQuiet: Bool = false,
        @ViewBuilder marker: () -> some View
    ) -> some View {
        HStack(spacing: 10) {
            marker().accessibilityHidden(true)
            Text(verbatim: name)
                .textCase(isGroup ? .uppercase : nil)
                .tracking(isGroup ? 0.4 : 0)
                .fontWeight(isGroup ? .semibold : .medium)
                .italic(isQuiet)
                .foregroundStyle(isQuiet ? Theme.mutedForeground : Theme.foreground)
            Spacer(minLength: 4)
            Text(verbatim: self.share(share))
                .font(Theme.textXS)
                .foregroundStyle(Theme.mutedForeground.opacity(0.9))
            Text(verbatim: amount(value))
                .fontWeight(isGroup ? .semibold : .medium)
                .foregroundStyle(Theme.foreground)
                .minimumScaleFactor(0.7)
                .frame(minWidth: amountWidth, alignment: .trailing)
        }
        .font(Theme.textXS)
        .monospacedDigit()
        .lineLimit(1)
        .frame(minHeight: isGroup ? 32 : 30)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// Tiles sized by amount, darker the larger their share.
private struct CategoryMap: View {
    @Environment(AppModel.self) private var app
    let overview: SpendingOverview

    private struct Tile {
        let name: String
        let amount: Decimal
        let share: Decimal
        let dot: Color?
    }

    private var tiles: [Tile] {
        let fold = SpendingFold(overview.categories, showing: 8)
        var tiles = fold.shown.map {
            Tile(name: $0.title, amount: $0.amount, share: $0.share, dot: $0.kind == .savings ? Theme.saving : Color(stored: $0.color))
        }
        if fold.restAmount > 0 {
            tiles.append(Tile(name: L10n.t("spending:hero.other"), amount: fold.restAmount, share: fold.restShare, dot: nil))
        }
        return tiles
    }

    var body: some View {
        GeometryReader { geometry in
            let tiles = tiles
            let frames = TreemapLayout.frames(for: tiles.map(\.amount.double), in: geometry.size)
            ZStack(alignment: .topLeading) {
                ForEach(Array(zip(tiles, frames).enumerated()), id: \.offset) { _, item in
                    tile(item.0, size: item.1.insetBy(dx: 1, dy: 1).size)
                        .offset(x: item.1.minX + 1, y: item.1.minY + 1)
                }
            }
        }
    }

    private func tile(_ tile: Tile, size: CGSize) -> some View {
        let (width, height) = (max(0, size.width), max(0, size.height))
        let showsAmount = width > 60 && height > 48
        let amount = app.formatter.amount(tile.amount, currency: overview.currency)
        let share = app.formatter.percent(tile.share, signed: false, digits: 1)
        return RoundedRectangle(cornerRadius: 5, style: .continuous)
            .fill(Theme.spending.opacity(0.12 + min(0.55, tile.share.double / 0.3 * 0.55)))
            .strokeBorder(Theme.spending.opacity(0.4), lineWidth: 0.75)
            .overlay {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 6) {
                        if let dot = tile.dot, width > 40, height > 28 {
                            Circle().fill(dot).frame(width: 7, height: 7)
                        }
                        if width > 56, height > 32 {
                            Text(verbatim: tile.name)
                                .textCase(.uppercase)
                                .font(Theme.text2XS.weight(.semibold))
                                .tracking(0.5)
                                .opacity(0.75)
                        }
                    }
                    Spacer(minLength: 0)
                    if showsAmount {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(verbatim: amount).font(Theme.textXS.weight(.semibold))
                            Spacer(minLength: 0)
                            if height > 70, width > 130 {
                                Text(verbatim: share).font(Theme.text2XS).opacity(0.6)
                            }
                        }
                        .monospacedDigit()
                    }
                }
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                .dynamicTypeSize(...DynamicTypeSize.xLarge)
                .foregroundStyle(Theme.foreground)
                .padding(10)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            }
            .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
            .frame(width: width, height: height)
            .accessibilityElement()
            .accessibilityLabel(tile.name)
            .accessibilityValue("\(amount), \(share)")
            .help("\(tile.name): \(amount) · \(share)")
    }
}
