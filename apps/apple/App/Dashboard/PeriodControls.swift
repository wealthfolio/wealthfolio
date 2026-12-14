import SwiftUI
import WealthfolioBridge
import WealthfolioKit

/// Investments' and Net Worth's period chips with the calendar beside them.
struct PortfolioPeriodBar: View {
    let periods: DashboardPeriodModel
    let period: PortfolioPeriod
    let isWide: Bool

    var body: some View {
        HStack(spacing: isWide ? 8 : 6) {
            ChipPicker(
                options: Labels.portfolioPresets.map { (value: Optional($0.value), label: $0.label) },
                selection: Binding { period.selectedPreset } set: { preset in
                    if let preset { periods.select(preset) }
                },
                fit: isWide ? .wide : .phone,
                spoken: { preset in
                    Labels.portfolioPresets.first { $0.value == preset }
                        .map { L10n.t("ui:interval.\($0.label)") } ?? ""
                }
            )
            PeriodCalendarButton(
                today: periods.today,
                label: period.label,
                range: period.range,
                isCustom: period.selectedPreset == nil,
                pick: { periods.select($0, on: period) },
                clear: { periods.clear() }
            )
        }
    }
}

struct SpendingPeriodBar: View {
    let periods: DashboardPeriodModel
    let isWide: Bool

    var body: some View {
        let period = periods.spending
        HStack(spacing: isWide ? 8 : 6) {
            ChipPicker(
                options: Labels.spendingPresets(short: !isWide).map { (value: Optional($0.value), label: $0.label) },
                selection: Binding { period.selectedPreset } set: { preset in
                    if let preset { periods.select(preset) }
                },
                fit: isWide ? .wide : .phone,
                spoken: { preset in
                    preset.map { ValueFormatter().periodName(.spending($0)) } ?? ""
                }
            )
            PeriodCalendarButton(
                today: periods.today,
                label: period.label,
                range: period.range,
                isCustom: period.selectedPreset == nil,
                pick: { periods.select(onSpending: $0) },
                clear: { periods.clear(onSpending: true) }
            )
        }
    }
}

/// Opens the calendar: a month, a year, or two dates.
private struct PeriodCalendarButton: View {
    let today: CalendarDay
    let label: PeriodLabel
    let range: DayRange?
    let isCustom: Bool
    let pick: (PeriodPick) -> Void
    let clear: () -> Void
    @State private var isOpen = false

    var body: some View {
        Button {
            isOpen = true
        } label: {
            PhIcon("ph-calendar", size: 16)
                .foregroundStyle(isCustom ? Theme.primaryForeground : Theme.foreground)
                .frame(width: 32, height: 32)
                .background(Circle().fill(isCustom ? Theme.primary : Theme.muted))
                .contentShape(Circle().inset(by: -6))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L10n.t("spending:period.selectDates"))
        .help(L10n.t("spending:period.selectDates"))
        .popover(isPresented: $isOpen) {
            PeriodCalendar(
                today: today,
                label: label,
                range: range,
                clear: isCustom ? { clear(); isOpen = false } : nil
            ) { picked in
                pick(picked)
                isOpen = false
            }
            .frame(minWidth: 320)
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
            .presentationBackground(Theme.card)
        }
    }
}

private struct PeriodCalendar: View {
    @Environment(AppModel.self) private var app
    let today: CalendarDay
    let clear: (() -> Void)?
    let pick: (PeriodPick) -> Void

    private enum Mode: Hashable { case month, year, custom }
    @State private var mode: Mode
    @State private var year: Int
    @State private var lastYear: Int
    @State private var from: Date
    @State private var to: Date
    private let selectedMonth: String?
    private let selectedYear: Int?

    init(
        today: CalendarDay,
        label: PeriodLabel,
        range: DayRange?,
        clear: (() -> Void)?,
        pick: @escaping (PeriodPick) -> Void
    ) {
        self.today = today
        self.clear = clear
        self.pick = pick
        let thisYear = Self.year(of: today.isoString)
        // Today's month is the one the presets cover; whole months end before it.
        let lastMonthYear = Self.month(of: today.isoString) == 1 ? thisYear - 1 : thisYear
        var month: String?
        var whole: Int?
        var mode = Mode.month
        switch label {
        case .month(let value): month = value
        case .year(let value):
            whole = Int(value)
            mode = .year
        case .range: mode = .custom
        default: break
        }
        selectedMonth = month
        selectedYear = whole
        _mode = State(initialValue: mode)
        _year = State(initialValue: month.map(Self.year(of:)) ?? lastMonthYear)
        _lastYear = State(initialValue: max(whole ?? thisYear - 1, thisYear - 1))
        let end = range.flatMap { CalendarDay($0.to) } ?? today
        _from = State(initialValue: range.flatMap { CalendarDay($0.from) }?.date ?? end.date.addingTimeInterval(-90 * 86_400))
        _to = State(initialValue: end.date)
    }

    private static func year(of iso: String) -> Int { Int(iso.prefix(4)) ?? 2000 }
    private static func month(of iso: String) -> Int { Int(iso.dropFirst(5).prefix(2)) ?? 1 }

    var body: some View {
        VStack(spacing: 16) {
            Picker(L10n.t("spending:period.selectDates"), selection: $mode) {
                Text(L10n.t("spending:period.month")).tag(Mode.month)
                Text(L10n.t("spending:period.year")).tag(Mode.year)
                Text(L10n.t("spending:period.custom")).tag(Mode.custom)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            switch mode {
            case .month: months
            case .year: years
            case .custom: custom
            }
            if let clear {
                Button(L10n.t("common:clear"), action: clear)
                    .font(Theme.textSM)
                    .foregroundStyle(Theme.mutedForeground)
                    .buttonStyle(.plain)
            }
        }
        .padding(20)
        .frame(maxHeight: .infinity, alignment: .top)
        .foregroundStyle(Theme.foreground)
        // The dates are calendar days at UTC midnight.
        .environment(\.timeZone, .gmt)
        .environment(\.locale, app.formatter.locale)
    }

    private var months: some View {
        let todayMonth = String(today.isoString.prefix(7))
        return VStack(spacing: 12) {
            stepper(
                title: String(year),
                back: { year -= 1 },
                forward: "\(String(format: "%04d", year + 1))-01" < todayMonth ? { year += 1 } : nil
            )
            grid(Array(1...12)) { month in
                let key = String(format: "%04d-%02d", year, month)
                cell(
                    title: CalendarDay("\(key)-01").map { app.formatter.date($0, parts: .dateTime.month(.abbreviated)) } ?? key,
                    spoken: app.formatter.monthName(key),
                    isSelected: key == selectedMonth,
                    isEnabled: key < todayMonth
                ) {
                    pick(.month(month: key))
                }
            }
        }
    }

    private var years: some View {
        let newest = Self.year(of: today.isoString) - 1
        return VStack(spacing: 12) {
            stepper(
                title: "\(lastYear - 11) – \(lastYear)",
                back: { lastYear -= 12 },
                forward: lastYear < newest ? { lastYear = min(newest, lastYear + 12) } : nil
            )
            grid(Array((lastYear - 11)...lastYear)) { year in
                cell(title: String(year), spoken: String(year), isSelected: year == selectedYear, isEnabled: true) {
                    pick(.year(year: Int32(year)))
                }
            }
        }
    }

    private var custom: some View {
        VStack(spacing: 12) {
            DatePicker(L10n.t("spending:period.startDate"), selection: $from, in: ...min(to, today.date), displayedComponents: .date)
            DatePicker(L10n.t("spending:period.endDate"), selection: $to, in: min(from, today.date)...today.date, displayedComponents: .date)
            Button {
                pick(.range(
                    from: CalendarDay(date: from, in: .gmt).isoString,
                    to: CalendarDay(date: to, in: .gmt).isoString,
                    window: nil
                ))
            } label: {
                Text(L10n.t("common:apply"))
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.glassProminent)
            .foregroundStyle(Theme.primaryForeground)
            .controlSize(.large)
            .padding(.top, 4)
        }
        .datePickerStyle(.compact)
    }

    private func stepper(title: String, back: @escaping () -> Void, forward: (() -> Void)?) -> some View {
        HStack {
            Button(action: back) { PhIcon("ph-caret-left", size: 14).frame(width: 44, height: 36).contentShape(Rectangle()) }
                .accessibilityLabel(L10n.t("common:previous"))
            Spacer()
            Text(verbatim: title).font(Theme.textBase.weight(.semibold)).monospacedDigit()
            Spacer()
            Button { forward?() } label: {
                PhIcon("ph-caret-right", size: 14).frame(width: 44, height: 36).contentShape(Rectangle())
            }
            .disabled(forward == nil)
            .opacity(forward == nil ? 0.3 : 1)
            .accessibilityLabel(L10n.t("common:next"))
        }
        .buttonStyle(.plain)
    }

    private func grid(_ values: [Int], @ViewBuilder cell: @escaping (Int) -> some View) -> some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 8) {
            ForEach(values, id: \.self) { cell($0) }
        }
    }

    private func cell(
        title: String,
        spoken: String,
        isSelected: Bool,
        isEnabled: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Text(verbatim: title)
                .font(Theme.textSM.weight(isSelected ? .semibold : .regular))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .foregroundStyle(isSelected ? Theme.primaryForeground : Theme.foreground)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(isSelected ? Theme.primary : Theme.muted))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.35)
        .accessibilityLabel(spoken)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}
