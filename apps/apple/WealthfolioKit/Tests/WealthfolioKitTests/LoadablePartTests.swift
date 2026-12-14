import Foundation
import Testing
@testable import WealthfolioKit

@MainActor
@Suite struct LoadablePartTests {
    private struct Failure: Error {}

    @Test func aFailedReloadKeepsTheValueOfTheSamePeriodOnly() async {
        let part = LoadablePart<Int>()
        await part.load(for: "3M") { 1 }
        await part.load(for: "3M") { throw Failure() }
        #expect(part.value == 1)
        #expect(part.errorMessage != nil)
        await part.load(for: "1Y") { throw Failure() }
        #expect(part.value == nil)
        await part.load(for: "1Y") { 2 }
        #expect(part.value == 2)
        #expect(part.errorMessage == nil)
    }

    @Test func aSlowLoadNeverReplacesANewerOne() async {
        let part = LoadablePart<Int>()
        let (gate, open) = AsyncStream<Void>.makeStream()
        let slow = Task {
            await part.load(for: "All") {
                for await _ in gate { break }
                return 1
            }
        }
        while !part.isLoading { await Task.yield() }
        await part.load(for: "1W") { 2 }
        open.yield()
        await slow.value
        #expect(part.value == 2)
        #expect(!part.isStale)
    }

    @Test func theOldPeriodStaysAsStaleWhileTheNewOneLoads() async {
        let part = LoadablePart<Int>()
        await part.load(for: "3M") { 1 }
        let (gate, open) = AsyncStream<Void>.makeStream()
        let next = Task {
            await part.load(for: "1Y") {
                for await _ in gate { break }
                return 2
            }
        }
        while !part.isLoading { await Task.yield() }
        #expect(part.value == 1)
        #expect(part.isStale)
        open.yield()
        await next.value
        #expect(part.value == 2)
        #expect(!part.isStale)
    }
}
