import Foundation
import Testing
@testable import WealthfolioKit

@Suite struct ChartSeriesTests {
    private func days(_ values: [Double?]) -> [ChartPoint?] {
        values.enumerated().map { index, value in
            value.map {
                ChartPoint(
                    day: CalendarDay(date: Date(timeIntervalSince1970: Double(index) * 86_400), in: .gmt),
                    value: Decimal($0)
                )
            }
        }
    }

    @Test func aLongHistoryKeepsItsPeaksAndEndsWhenReducedForDrawing() {
        var values: [Double?] = (0..<4_000).map { 1_000 + Double($0 % 7) }
        values[1_234] = 5_000
        values[2_345] = 10
        let series = ChartSeries(days(values))
        #expect(series.points.count == 4_000)
        #expect(series.marks.count <= ChartSeries.maxMarks)
        #expect(series.marks.map(\.value).max() == 5_000)
        #expect(series.marks.map(\.value).min() == 10)
        #expect(series.marks.first?.date == series.points.first?.day.date)
        #expect(series.marks.last?.date == series.points.last?.day.date)
        #expect(zip(series.marks, series.marks.dropFirst()).allSatisfy { $0.date < $1.date })
    }

    @Test func anIncompleteDaySplitsTheLine() {
        let series = ChartSeries(days([1, 2, nil, 3, 4]))
        #expect(series.hasGaps)
        #expect(series.marks.map(\.segment) == [0, 0, 1, 1])
    }

    @Test func readingFindsTheNearestDay() throws {
        let series = ChartSeries(days([1, 2, 3]))
        #expect(series.point(nearest: Date(timeIntervalSince1970: 86_400 * 0.4))?.value == 1)
        #expect(series.point(nearest: Date(timeIntervalSince1970: 86_400 * 0.6))?.value == 2)
        #expect(series.point(nearest: .distantFuture)?.value == 3)
        #expect(ChartSeries.empty.point(nearest: .now) == nil)
    }

    @Test func aQuietPeriodDoesNotFillTheHeight() {
        let series = ChartSeries(days([1_000, 1_001]), scale: .history(minSpan: 0.1, contributionSpan: nil))
        #expect(series.range.upperBound - series.range.lowerBound >= 100)
    }

    /// What Recharts gives for the same values.
    @Test(arguments: [
        (240_000.0, 1_121_200.0, 0.0, 1_200_000.0),
        (0, 4_111, 0, 6_000),
        (0, 37, 0, 40),
        (-50, 4_111, -1_500, 4_500),
        (-900, -100, -1_000, 0),
    ])
    func aSteppedRangeHoldsItsValuesOnEvenSteps(low: Double, high: Double, bottom: Double, top: Double) {
        let range = ChartSeries.stepped(low, high)
        #expect(abs(range.lowerBound - bottom) < 0.001)
        #expect(abs(range.upperBound - top) < 0.001)
    }

    @Test func moneyPutInIsDrawnOnlyWhenItFits() {
        func series(contribution: Decimal) -> ChartSeries {
            let points = days([1_000, 1_200]).map { day in
                day.map { ChartPoint(day: $0.day, value: $0.value, netContribution: contribution) }
            }
            return ChartSeries(points, scale: .history(minSpan: 0.02, contributionSpan: 2))
        }
        #expect(series(contribution: 1_100).showsContribution)
        #expect(!series(contribution: 10).showsContribution)
    }
}
