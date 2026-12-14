import SwiftUI
import WealthfolioBridge
import WealthfolioKit

extension NetWorthRow {
    /// Built-in categories are translated; a liability keeps its own name.
    var title: String { Labels.netWorthCategory(category, fallback: name) }
}

extension Theme {
    /// A net worth category's colour in the bar, rows and flow.
    static func netWorthCategory(_ category: String) -> Color {
        switch category {
        case "properties": chart1
        case "investments": chart2
        case "cash": chart3
        case "vehicles": chart4
        case "preciousMetals": chart5
        case "collectibles": chart6
        case "otherAssets": chartStone
        case "liabilities", "liability": destructive
        default: mutedForeground
        }
    }
}

/// What a breakdown row opens.
struct NetWorthSelection: Identifiable {
    let row: NetWorthRow
    let isLiability: Bool
    var id: String { (isLiability ? "liability:" : "asset:") + (row.key ?? row.name) }
}

/// Assets, less liabilities, is net worth: each side's rows with share, value
/// and change, the bar of what assets are made of, and the flow it opens into
/// (`breakdown-table.tsx`, `composition-bar.tsx`).
struct NetWorthBreakdown: View {
    @Environment(AppModel.self) private var app
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let model: NetWorthModel
    let period: PortfolioPeriod
    @AppStorage("net-worth:flow-expanded") private var showsFlow = false
    @State private var showsAssets = true
    @State private var showsLiabilities = true
    @State private var selection: NetWorthSelection?
    @State private var width: CGFloat = 0
    @ScaledMetric(relativeTo: .subheadline) private var column: CGFloat = 78

    /// The share column needs a card this wide; below it a row's figures also
    /// go under its name.
    private var isCompact: Bool { width < 560 }

    var body: some View {
        VStack(spacing: 10) {
            CardTitle(L10n.t("insights:networth.breakdown")) {
                CardNote(L10n.t("insights:networth.breakdown_table.change_over", app.formatter.periodCode(period.label)))
            }
            if let summary = model.summary.value {
                content(summary)
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            } else if let message = model.summary.errorMessage {
                PartError(title: L10n.t("insights:networth.failed_to_load"), message: message) { app.noteLocalChange() }
            } else {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: 200)
                    .dashboardCard()
            }
        }
        .sheet(item: $selection) { selected in
            NavigationStack {
                if selected.row.category == "investments", !selected.isLiability {
                    InvestmentClassesView(row: selected.row, currency: currency)
                } else {
                    NetWorthCategoryView(
                        selection: selected,
                        change: change(selected.row),
                        currency: currency,
                        period: period
                    )
                }
            }
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
            .presentationBackground(Theme.pageTop)
            #if os(macOS)
            .frame(width: 460, height: 600)
            #endif
        }
    }

    private var currency: String { model.summary.value?.currency ?? app.baseCurrency }

    private func change(_ row: NetWorthRow) -> ValueChange? {
        row.key.flatMap { model.period.value?.changes[$0] }
    }

    @ViewBuilder private func content(_ summary: NetWorthSummary) -> some View {
        if summary.assets.isEmpty, summary.liabilities.isEmpty {
            Text(L10n.t("insights:networth.no_assets_found"))
                .font(Theme.textSM)
                .foregroundStyle(Theme.mutedForeground)
                .frame(maxWidth: .infinity, minHeight: 80)
                .dashboardCard()
        } else {
            VStack(alignment: .leading, spacing: 0) {
                sectionHeader(
                    L10n.t("insights:networth.breakdown_table.assets"),
                    isOpen: $showsAssets,
                    total: summary.totalAssets,
                    color: Theme.success
                )
                if showsAssets, !summary.assets.isEmpty {
                    composition(summary)
                    columnHeader
                    rows(summary.assets, isLiability: false)
                }
                if !summary.liabilities.isEmpty {
                    sign("−")
                    sectionHeader(
                        L10n.t("insights:networth.breakdown_table.liabilities"),
                        isOpen: $showsLiabilities,
                        total: -summary.totalLiabilities,
                        color: Theme.destructive
                    )
                    if showsLiabilities {
                        rows(summary.liabilities, isLiability: true)
                    }
                }
                Hairline().padding(.vertical, 12)
                total(summary)
            }
            .dashboardCard()
        }
    }

    private func sectionHeader(_ title: String, isOpen: Binding<Bool>, total: Decimal, color: Color) -> some View {
        Button {
            withAnimation(reduceMotion ? nil : .snappy) { isOpen.wrappedValue.toggle() }
        } label: {
            HStack(spacing: 6) {
                caret(isOpen.wrappedValue)
                Text(verbatim: title)
                    .font(Theme.textSM.weight(.semibold))
                    .foregroundStyle(Theme.foreground)
                Spacer(minLength: 12)
                Text(verbatim: app.formatter.compactAmount(total, currency: currency))
                    .font(Theme.textSM.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(color)
            }
            .frame(minHeight: 32)
            .contentShape(Rectangle())
        }
        // Taller to press than the line of text it takes up.
        .padding(.vertical, -6)
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits([.isHeader, .isButton])
        .accessibilityValue(L10n.t(isOpen.wrappedValue ? "native:expanded" : "native:collapsed"))
    }

    private func caret(_ isOpen: Bool) -> some View {
        Group {
            if isOpen { PhIcon("ph-caret-down", size: 14) } else { PhIcon("ph-caret-right", size: 14) }
        }
        .foregroundStyle(Theme.mutedForeground)
        .frame(width: 14)
    }

    @ViewBuilder private func composition(_ summary: NetWorthSummary) -> some View {
        CompositionBar(rows: summary.assets)
            .frame(height: 8)
            .padding(.top, 12)
        Button {
            withAnimation(reduceMotion ? nil : .snappy) { showsFlow.toggle() }
        } label: {
            HStack(spacing: 6) {
                caret(showsFlow)
                CardNote(L10n.t(showsFlow ? "insights:networth.flow.hide" : "insights:networth.flow.show"), weight: .semibold)
            }
            .frame(minHeight: 28)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        if showsFlow {
            NetWorthFlow(model: model, currency: currency, isCompact: isCompact) { category in
                guard let row = summary.assets.first(where: { $0.category == category }) else { return }
                selection = NetWorthSelection(row: row, isLiability: false)
            }
            .task(id: app.dataVersion) {
                guard let core = app.core else { return }
                await model.loadFlow(core: core)
            }
        }
        Hairline().padding(.top, 6).padding(.bottom, 9)
    }

    private var columnHeader: some View {
        columns {
            CardNote(L10n.t("insights:networth.breakdown_table.category"), weight: .semibold)
        } figures: {
            if !isCompact { CardNote("%", weight: .semibold).frame(width: column * 0.8, alignment: .trailing) }
            CardNote(L10n.t("insights:networth.breakdown_table.value"), weight: .semibold).modifier(figureColumn)
            CardNote(L10n.t("insights:networth.breakdown_table.delta_period", app.formatter.periodCode(period.label)), weight: .semibold)
                .minimumScaleFactor(0.6)
                .modifier(figureColumn)
        }
        .padding(.vertical, 4)
        .accessibilityHidden(true)
    }

    /// A row of the table: on a phone the figures go under the name, in two
    /// halves; wider, beside it.
    private func columns(
        @ViewBuilder name: () -> some View, @ViewBuilder figures: () -> some View
    ) -> some View {
        let layout = isCompact
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 12))
        return layout {
            name().frame(maxWidth: .infinity, alignment: .leading)
            HStack(alignment: .firstTextBaseline, spacing: 12) { figures() }
        }
    }

    private var figureColumn: FigureColumn { FigureColumn(width: isCompact ? nil : column) }

    private func rows(_ rows: [NetWorthRow], isLiability: Bool) -> some View {
        ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
            Button {
                selection = NetWorthSelection(row: row, isLiability: isLiability)
            } label: {
                figures(
                    name: row.title,
                    dot: isLiability ? Theme.destructive : Theme.netWorthCategory(row.category),
                    share: row.share,
                    value: isLiability ? -row.value : row.value,
                    change: change(row)
                )
            }
            .buttonStyle(.plain)
            if index < rows.count - 1 { Hairline() }
        }
    }

    private func total(_ summary: NetWorthSummary) -> some View {
        let isKnown = summary.valueStatus == .complete
        return figures(
            name: L10n.t(isKnown ? "insights:networth.breakdown_table.net_worth" : "common:known_subtotal"),
            dot: nil,
            share: nil,
            value: summary.netWorth,
            change: isKnown ? model.period.value?.history.change : nil
        )
    }

    private func sign(_ symbol: String) -> some View {
        HStack(spacing: 10) {
            Text(verbatim: symbol).frame(width: 14)
            Hairline()
        }
        .foregroundStyle(Theme.mutedForeground)
        .padding(.vertical, 8)
        .accessibilityHidden(true)
    }

    /// Name, share, value, and the change with its size under it. `dot` nil is
    /// the total.
    private func figures(name: String, dot: Color?, share: Decimal?, value: Decimal, change: ValueChange?) -> some View {
        let formatter = app.formatter
        let isTotal = dot == nil
        return columns {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                if let dot {
                    Circle()
                        .fill(dot)
                        .frame(width: 8, height: 8)
                        .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
                } else {
                    Text(verbatim: "=")
                        .foregroundStyle(Theme.mutedForeground)
                        .frame(width: 14)
                        .accessibilityHidden(true)
                }
                Text(verbatim: name)
                    .foregroundStyle(Theme.foreground)
                    .fontWeight(isTotal ? .semibold : .regular)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
        } figures: {
            if !isCompact, let share {
                Text(verbatim: formatter.percent(share, signed: false, digits: 1))
                    .foregroundStyle(Theme.mutedForeground.opacity(0.7))
                    .frame(width: column * 0.8, alignment: .trailing)
            }
            Text(verbatim: formatter.compactAmount(value, currency: currency))
                .fontWeight(isTotal ? .bold : .regular)
                .foregroundStyle(Theme.foreground)
                .minimumScaleFactor(0.7)
                .modifier(figureColumn)
            VStack(alignment: .trailing, spacing: 2) {
                if let change {
                    Text(verbatim: formatter.compactAmount(change.amount, currency: currency, signed: true))
                        .foregroundStyle(GainText.color(for: change.amount))
                    Text(verbatim: Self.size(change, formatter))
                        .foregroundStyle(Theme.mutedForeground.opacity(0.6))
                } else {
                    Text(verbatim: "—").foregroundStyle(Theme.mutedForeground)
                }
            }
            .minimumScaleFactor(0.7)
            .modifier(figureColumn)
            .opacity(model.period.isStale ? 0.5 : 1)
        }
        .font(isCompact ? Theme.textXS : Theme.textSM)
        .monospacedDigit()
        .lineLimit(1)
        .padding(.vertical, 8)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    static func size(_ change: ValueChange, _ formatter: ValueFormatter) -> String {
        if change.isNew { return L10n.t("insights:networth.breakdown_table.new") }
        return change.ratio.map(formatter.changeRatio) ?? "—"
    }
}

/// A figure at the end of its column: `width` wide, or an equal share.
private struct FigureColumn: ViewModifier {
    let width: CGFloat?

    func body(content: Content) -> some View {
        if let width {
            content.frame(width: width, alignment: .trailing)
        } else {
            content.frame(maxWidth: .infinity, alignment: .trailing)
        }
    }
}

/// The assets' categories as one bar.
private struct CompositionBar: View {
    let rows: [NetWorthRow]

    var body: some View {
        GeometryReader { geometry in
            let shown = rows.filter { $0.value > 0 }
            let room = max(0, geometry.size.width - CGFloat(max(0, shown.count - 1)))
            HStack(spacing: 1) {
                ForEach(Array(shown.enumerated()), id: \.offset) { _, row in
                    Rectangle()
                        .fill(Theme.netWorthCategory(row.category))
                        .frame(width: max(2, room * row.share.double))
                }
            }
            .frame(width: geometry.size.width, alignment: .leading)
            .clipShape(Capsule())
        }
        .accessibilityHidden(true)
    }
}

/// How holdings add up to categories, assets, then net worth and debts
/// (`net-worth-flow-diagram.tsx`).
private struct NetWorthFlow: View {
    @Environment(AppModel.self) private var app
    let model: NetWorthModel
    let currency: String
    let isCompact: Bool
    let open: (String) -> Void
    /// The category under the pointer.
    @State private var highlighted: String?

    var body: some View {
        if let diagram = model.flow.value {
            if let diagram { chart(diagram) }
        } else if let message = model.flow.errorMessage {
            PartError(title: L10n.t("native:error_title"), message: message) { app.noteLocalChange() }
        } else {
            ProgressView().frame(maxWidth: .infinity, minHeight: 260)
        }
    }

    private func chart(_ diagram: NetWorthFlowDiagram) -> some View {
        GeometryReader { geometry in
            let layout = FlowLayout(diagram: diagram, size: geometry.size, isCompact: isCompact)
            ZStack(alignment: .topLeading) {
                Canvas { context, _ in
                    for ribbon in layout.ribbons { draw(ribbon, of: diagram, in: context) }
                    for (index, frame) in layout.frames.enumerated() {
                        draw(diagram.nodes[index], in: frame, context)
                    }
                }
                .accessibilityHidden(true)
                ForEach(Array(diagram.nodes.enumerated()), id: \.offset) { index, node in
                    label(node, frame: layout.frames[index])
                }
            }
        }
        .frame(height: FlowLayout.height(for: diagram, isCompact: isCompact))
        // Money flows left to right in every language, as charts read.
        .environment(\.layoutDirection, .leftToRight)
    }

    private func color(_ kind: NetWorthFlowNodeKind, _ category: String?) -> Color {
        switch kind {
        case .assets, .netWorth: Theme.netWorth
        case .debts: Theme.destructive
        default: Theme.netWorthCategory(category ?? "")
        }
    }

    private func draw(_ ribbon: FlowLayout.Ribbon, of diagram: NetWorthFlowDiagram, in context: GraphicsContext) {
        let link = diagram.links[ribbon.link]
        let target = diagram.nodes[Int(link.target)]
        let category = Theme.netWorthCategory(link.category ?? "")
        let opacity = highlighted.map { $0 == link.category ? 0.82 : link.category == nil ? 0.42 : 0.12 } ?? 0.42
        var path = Path()
        path.move(to: ribbon.start)
        let bend = (ribbon.end.x - ribbon.start.x) * 0.55
        path.addCurve(
            to: ribbon.end,
            control1: CGPoint(x: ribbon.start.x + bend, y: ribbon.start.y),
            control2: CGPoint(x: ribbon.end.x - bend, y: ribbon.end.y)
        )
        let colors = switch target.kind {
        case .assets: [category, Theme.netWorth]
        case .netWorth, .debts: [color(target.kind, nil), color(target.kind, nil)]
        default: [category, category]
        }
        context.stroke(
            path,
            with: .linearGradient(
                Gradient(colors: colors.map { $0.opacity(opacity) }),
                startPoint: ribbon.start,
                endPoint: CGPoint(x: ribbon.end.x, y: ribbon.start.y)
            ),
            lineWidth: ribbon.thickness
        )
    }

    /// A box; striped when it stands for several holdings.
    private func draw(_ node: NetWorthFlowNode, in frame: CGRect, _ context: GraphicsContext) {
        let box = Path(
            roundedRect: CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: max(frame.height, 1.5)),
            cornerRadius: 1.5
        )
        context.fill(box, with: .color(color(node.kind, node.category)))
        guard case .smallerItems = node.kind else { return }
        var striped = context
        striped.clip(to: box)
        var stripes = Path()
        for y in stride(from: frame.minY - frame.width, to: frame.maxY + frame.width, by: 7) {
            stripes.move(to: CGPoint(x: frame.minX, y: y + frame.width))
            stripes.addLine(to: CGPoint(x: frame.maxX, y: y))
        }
        striped.stroke(stripes, with: .color(Theme.card.opacity(0.5)), lineWidth: 3)
    }

    private func name(_ node: NetWorthFlowNode) -> String {
        switch node.kind {
        case .item: node.name
        case .smallerItems(let count): L10n.plural("insights:networth.flow.other_holdings", count: Int(count))
        case .unattributed: L10n.t("insights:networth.flow.unattributed")
        case .category: Labels.netWorthCategory(node.category ?? "", fallback: node.name)
        case .assets: L10n.t("insights:networth.breakdown_table.assets")
        case .netWorth: L10n.t("insights:networth.breakdown_table.net_worth")
        case .debts: L10n.t("insights:networth.flow.debts_label")
        }
    }

    @ViewBuilder private func label(_ node: NetWorthFlowNode, frame: CGRect) -> some View {
        let name = name(node)
        let amount = app.formatter.compactAmount(node.amount, currency: currency)
        switch node.kind {
        case .assets, .netWorth, .debts:
            let isEnd = node.kind != .assets
            // Over its box on a phone, so that neighbours keep clear of
            // each other; beside it where there is room.
            let edge = isCompact ? -2 : frame.width + 6
            let width: CGFloat = isCompact ? 64 : 92
            let height = max(frame.height, FlowLayout.labelHeight * 2)
            VStack(alignment: isEnd ? .trailing : .leading, spacing: 0) {
                chip(name, Theme.foreground)
                if node.kind != .netWorth { chip(amount, Theme.mutedForeground) }
            }
            .frame(width: width, height: height, alignment: isEnd ? .trailing : .leading)
            .offset(x: isEnd ? frame.maxX - edge - width : frame.minX + edge, y: frame.midY - height / 2)
            .accessibilityElement()
            .accessibilityLabel(L10n.t("insights:networth.flow.node_aria", name, amount))
        default:
            // A phone has no room for the names of single holdings.
            let isLeaf = node.kind != .category
            Button {
                if let category = node.category { open(category) }
            } label: {
                chip(isCompact && isLeaf ? "" : name, Theme.foreground)
                    .frame(width: isCompact ? 76 : 104, height: max(frame.height, FlowLayout.labelHeight), alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover { highlighted = $0 ? node.category : nil }
            .offset(x: frame.maxX + 6, y: frame.midY - max(frame.height, FlowLayout.labelHeight) / 2)
            .accessibilityLabel(L10n.t("insights:networth.flow.node_aria", name, amount))
            .help("\(name) — \(amount)")
        }
    }

    private func chip(_ text: String, _ color: Color) -> some View {
        Text(verbatim: text)
            .font(Theme.text2XS.weight(.medium))
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
            .monospacedDigit()
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 2)
            .background(RoundedRectangle(cornerRadius: 3).fill(Theme.card.opacity(text.isEmpty ? 0 : 0.85)))
    }
}
