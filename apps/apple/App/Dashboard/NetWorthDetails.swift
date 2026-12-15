import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// A category of the breakdown: its value, change and trend over the period,
/// and the items in it (`category-detail-sheet.tsx`). Cash items open their
/// account; properties and the like have no screen in this app yet.
struct NetWorthCategoryView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    let selection: NetWorthSelection
    let change: ValueChange?
    let currency: String
    let period: PortfolioPeriod
    @State private var model = NetWorthTrendModel()

    var body: some View {
        let row = selection.row
        let formatter = app.formatter
        let name = formatter.periodName(period.label)
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: formatter.compactAmount(selection.isLiability ? -row.value : row.value, currency: currency))
                        .font(Theme.text2XL.weight(.bold))
                        .foregroundStyle(Theme.foreground)
                    HStack(spacing: 6) {
                        if let change {
                            Text(verbatim: formatter.compactAmount(change.amount, currency: currency, signed: true))
                            Text(verbatim: NetWorthBreakdown.size(change, formatter))
                        } else {
                            Text(verbatim: "—").foregroundStyle(Theme.mutedForeground)
                        }
                        Text(L10n.t("insights:networth.category_sheet.over_period", name))
                            .foregroundStyle(Theme.mutedForeground)
                    }
                    .font(Theme.textSM)
                    .foregroundStyle(GainText.color(for: change?.amount))
                }
                .monospacedDigit()

                if row.key != nil {
                    VStack(alignment: .leading, spacing: 8) {
                        CardNote(L10n.t("insights:networth.category_sheet.trend_period", name))
                        trend
                            .frame(height: 160)
                    }
                }
                if !row.items.isEmpty { items(row) }
            }
            .padding(20)
        }
        .navigationTitle(row.title)
        .toolbarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button(role: .close) { dismiss() }
            }
        }
        .task {
            guard let core = app.core, let key = row.key else { return }
            await model.load(key: key, period: period, core: core)
        }
    }

    @ViewBuilder private var trend: some View {
        if let series = model.trend.value, series.points.count < 2 {
            Text(L10n.t("insights:networth.trend.not_enough_history"))
                .font(Theme.textSM)
                .foregroundStyle(Theme.mutedForeground)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            DashboardChart(part: model.trend, title: selection.row.title, color: GainText.color(for: change?.amount)) {
                app.formatter.amount($0, currency: currency)
            }
        }
    }

    private func items(_ row: NetWorthRow) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            CardNote(L10n.t("insights:networth.category_sheet.items"))
            VStack(spacing: 0) {
                ForEach(Array(row.items.enumerated()), id: \.offset) { index, item in
                    if case .account(let accountId) = item.target {
                        NavigationLink {
                            AccountDetailView(accountId: accountId)
                        } label: {
                            itemRow(item, opens: true)
                        }
                        .buttonStyle(.plain)
                    } else {
                        itemRow(item, opens: false)
                    }
                    if index < row.items.count - 1 { Hairline() }
                }
            }
            .padding(.horizontal, 16)
            .card(padding: 0)
        }
    }

    private func itemRow(_ item: NetWorthItem, opens: Bool) -> some View {
        HStack(spacing: 10) {
            Text(verbatim: item.name)
                .foregroundStyle(Theme.foreground)
                .lineLimit(2)
            Spacer(minLength: 8)
            Text(verbatim: app.formatter.percent(item.share, signed: false, digits: 1))
                .font(Theme.textXS)
                .foregroundStyle(Theme.mutedForeground)
            Text(verbatim: app.formatter.compactAmount(item.value, currency: currency))
                .foregroundStyle(Theme.foreground)
            if opens {
                PhIcon("ph-caret-right", size: 12)
                    .foregroundStyle(Theme.mutedForeground.opacity(0.6))
                    .accessibilityHidden(true)
            }
        }
        .font(Theme.textSM)
        .monospacedDigit()
        .padding(.vertical, 12)
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// The investments by asset class and sub-category, then the holdings of the
/// one picked.
struct InvestmentClassesView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dismiss) private var dismiss
    let row: NetWorthRow
    let currency: String
    @State private var model = InvestmentClassesModel()
    @State private var expanded: Set<String> = []

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(verbatim: app.formatter.compactAmount(row.value, currency: currency))
                    .font(Theme.text2XL.weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(Theme.foreground)
                if let classes = model.classes.value {
                    bar(classes)
                    list(classes)
                } else if let message = model.classes.errorMessage {
                    PartError(title: L10n.t("native:error_title"), message: message) { Task { await load() } }
                } else {
                    ProgressView().frame(maxWidth: .infinity, minHeight: 160)
                }
            }
            .padding(20)
        }
        .navigationTitle(row.title)
        .toolbarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button(role: .close) { dismiss() }
            }
        }
        .task { await load() }
    }

    private func load() async {
        guard let core = app.core else { return }
        await model.loadClasses(core: core)
    }

    private static func color(_ index: Int) -> Color { Theme.chart[index % Theme.chart.count] }

    private func bar(_ classes: [InvestmentClass]) -> some View {
        GeometryReader { geometry in
            HStack(spacing: 1) {
                ForEach(Array(classes.enumerated()), id: \.offset) { index, item in
                    Rectangle()
                        .fill(Self.color(index))
                        .frame(width: max(2, (geometry.size.width - CGFloat(classes.count - 1)) * item.share.double))
                }
            }
            .frame(width: geometry.size.width, alignment: .leading)
            .clipShape(Capsule())
        }
        .frame(height: 8)
        .accessibilityHidden(true)
    }

    private func list(_ classes: [InvestmentClass]) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(classes.enumerated()), id: \.offset) { index, item in
                let isOpen = expanded.contains(item.categoryId)
                let title = Labels.assetClass(item.categoryId, name: item.name)
                HStack(spacing: 0) {
                    NavigationLink {
                        ClassHoldingsView(title: title, categoryId: item.categoryId, currency: currency)
                    } label: {
                        classRow(title, item.value, item.share, color: Self.color(index))
                    }
                    .buttonStyle(.plain)
                    if !item.subclasses.isEmpty {
                        Button {
                            withAnimation(reduceMotion ? nil : .snappy) {
                                if isOpen { expanded.remove(item.categoryId) } else { expanded.insert(item.categoryId) }
                            }
                        } label: {
                            PhIcon("ph-caret-down", size: 12)
                                .rotationEffect(.degrees(isOpen ? 180 : 0))
                                .foregroundStyle(Theme.mutedForeground)
                                .frame(width: 44, height: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(title)
                        .accessibilityValue(L10n.t(isOpen ? "native:expanded" : "native:collapsed"))
                    }
                }
                if isOpen {
                    ForEach(Array(item.subclasses.enumerated()), id: \.offset) { _, part in
                        Hairline().padding(.leading, 18)
                        let name = part.isResidual
                            ? L10n.t("common:allocation_other_in_category", title)
                            : Labels.assetClass(part.categoryId, name: part.name)
                        if part.isResidual {
                            classRow(name, part.value, part.share, color: nil)
                        } else {
                            NavigationLink {
                                ClassHoldingsView(title: name, categoryId: part.categoryId, currency: currency)
                            } label: {
                                classRow(name, part.value, part.share, color: nil)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                if index < classes.count - 1 { Hairline() }
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 8)
        .card(padding: 0)
    }

    private func classRow(_ name: String, _ value: Decimal, _ share: Decimal, color: Color?) -> some View {
        HStack(spacing: 10) {
            Circle().fill(color ?? .clear).frame(width: 8, height: 8)
            Text(verbatim: name)
                .foregroundStyle(color == nil ? Theme.mutedForeground : Theme.foreground)
                .lineLimit(2)
            Spacer(minLength: 8)
            Text(verbatim: app.formatter.percent(share, signed: false, digits: 1))
                .font(Theme.textXS)
                .foregroundStyle(Theme.mutedForeground)
            Text(verbatim: app.formatter.compactAmount(value, currency: currency))
                .foregroundStyle(Theme.foreground)
        }
        .font(Theme.textSM)
        .monospacedDigit()
        .padding(.vertical, 10)
        .padding(.trailing, 8)
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// The holdings of an asset class.
private struct ClassHoldingsView: View {
    @Environment(AppModel.self) private var app
    let title: String
    let categoryId: String
    let currency: String
    @State private var model = InvestmentClassesModel()

    var body: some View {
        Group {
            if let holdings = model.holdings.value {
                List(holdings, id: \.assetId) { row($0).themeRows() }
                    .listStyle(.plain)
                    .themePage()
            } else if let message = model.holdings.errorMessage {
                ErrorStateView(message: message) { Task { await load() } }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle(title)
        .toolbarTitleDisplayMode(.inline)
        .task { await load() }
    }

    private func load() async {
        guard let core = app.core else { return }
        await model.loadHoldings(categoryId: categoryId, core: core)
    }

    private func row(_ holding: ClassHolding) -> some View {
        HStack(spacing: 12) {
            TickerAvatar(
                symbol: holding.isCash ? nil : holding.symbol,
                exchangeMic: holding.exchangeMic,
                instrumentType: holding.instrumentType,
                size: 32
            ) {
                Text(verbatim: String(holding.symbol.prefix(1)).uppercased())
                    .font(Theme.textXS.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                    .frame(width: 32, height: 32)
                    .background(Theme.secondary, in: Circle())
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: holding.symbol).font(Theme.textBase.weight(.semibold))
                if let name = holding.name {
                    Text(verbatim: name)
                        .font(Theme.textXS)
                        .foregroundStyle(Theme.mutedForeground)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 2) {
                AmountText(value: holding.value, currency: currency).font(Theme.textBase.weight(.semibold))
                Text(verbatim: app.formatter.percent(holding.share, signed: false, digits: 1))
                    .font(Theme.textXS)
                    .monospacedDigit()
                    .foregroundStyle(Theme.mutedForeground)
            }
        }
        .foregroundStyle(Theme.foreground)
        .listRowBackground(Color.clear)
        .accessibilityElement(children: .combine)
    }
}
