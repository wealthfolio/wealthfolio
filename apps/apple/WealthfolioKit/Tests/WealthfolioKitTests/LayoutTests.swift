import CoreGraphics
import Foundation
import Testing
import WealthfolioBridge
@testable import WealthfolioKit

@Suite struct LayoutTests {
    @Test func treemapTilesCoverTheAreaInProportion() {
        let size = CGSize(width: 320, height: 200)
        let amounts = [50.0, 20, 15, 10, 4, 1]
        let frames = TreemapLayout.frames(for: amounts, in: size)
        #expect(frames.count == amounts.count)
        for (amount, frame) in zip(amounts, frames) {
            #expect(abs(frame.width * frame.height - size.width * size.height * amount / 100) < 0.5)
            #expect(CGRect(origin: .zero, size: size).insetBy(dx: -0.01, dy: -0.01).contains(frame))
        }
        for (index, frame) in frames.enumerated() {
            for other in frames.dropFirst(index + 1) {
                let shared = frame.intersection(other)
                #expect(shared.isNull || shared.width * shared.height < 0.01)
            }
        }
    }

    @Test func treemapOfNothingHasNoArea() {
        #expect(TreemapLayout.frames(for: [], in: CGSize(width: 10, height: 10)).isEmpty)
        #expect(TreemapLayout.frames(for: [0], in: CGSize(width: 10, height: 10)) == [.zero])
    }

    private let diagram = NetWorthFlowDiagram(
        nodes: [
            NetWorthFlowNode(kind: .item, name: "House", amount: 600, category: "properties"),
            NetWorthFlowNode(kind: .item, name: "Savings", amount: 400, category: "cash"),
            NetWorthFlowNode(kind: .category, name: "", amount: 600, category: "properties"),
            NetWorthFlowNode(kind: .category, name: "", amount: 400, category: "cash"),
            NetWorthFlowNode(kind: .assets, name: "", amount: 1_000, category: nil),
            NetWorthFlowNode(kind: .netWorth, name: "", amount: 700, category: nil),
            NetWorthFlowNode(kind: .debts, name: "", amount: 300, category: nil),
        ],
        links: [
            NetWorthFlowLink(source: 0, target: 2, amount: 600, category: "properties"),
            NetWorthFlowLink(source: 1, target: 3, amount: 400, category: "cash"),
            NetWorthFlowLink(source: 2, target: 4, amount: 600, category: "properties"),
            NetWorthFlowLink(source: 3, target: 4, amount: 400, category: "cash"),
            NetWorthFlowLink(source: 4, target: 5, amount: 700, category: nil),
            NetWorthFlowLink(source: 4, target: 6, amount: 300, category: nil),
        ]
    )

    @Test(arguments: [true, false]) func flowBoxesShareAScaleAndKeepApart(isCompact: Bool) {
        let size = CGSize(width: 340, height: FlowLayout.height(for: diagram, isCompact: isCompact))
        let layout = FlowLayout(diagram: diagram, size: size, isCompact: isCompact)
        let scale = layout.frames[4].height / 1_000
        for (node, frame) in zip(diagram.nodes, layout.frames) {
            #expect(abs(frame.height - CGFloat(node.amount.double) * scale) < 0.01)
            #expect(frame.minY >= 0 && frame.maxY <= size.height)
        }
        #expect(layout.frames[1].minY >= layout.frames[0].maxY + 14)
        #expect(layout.frames[4].minX > layout.frames[2].minX)
        #expect(layout.frames[5].minX > layout.frames[4].minX)
    }

    @Test func flowRibbonsFillTheBoxTheyEnter() {
        let layout = FlowLayout(diagram: diagram, size: CGSize(width: 340, height: 400), isCompact: false)
        let intoAssets = layout.ribbons.filter { diagram.links[$0.link].target == 4 }
        #expect(abs(intoAssets.reduce(0) { $0 + $1.thickness } - layout.frames[4].height) < 0.01)
    }
}
