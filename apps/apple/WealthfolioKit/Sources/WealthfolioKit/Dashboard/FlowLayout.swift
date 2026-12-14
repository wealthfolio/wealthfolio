import CoreGraphics
import WealthfolioBridge

/// Where the net worth flow's boxes and ribbons go: holdings on the left,
/// their categories, total assets, then net worth and debts. Every column
/// shares one scale, and boxes in a column are at least a label apart.
public struct FlowLayout: Equatable, Sendable {
    public struct Ribbon: Equatable, Sendable {
        public let link: Int
        public let start: CGPoint
        public let end: CGPoint
        public let thickness: CGFloat
    }

    public static let nodeWidth: CGFloat = 8
    public static let labelHeight: CGFloat = 24

    public let frames: [CGRect]
    public let ribbons: [Ribbon]

    /// The height that fits the fullest column with room for the ribbons.
    public static func height(for diagram: NetWorthFlowDiagram, isCompact: Bool) -> CGFloat {
        let first = columns(of: diagram).filter { $0 == 0 }.count
        let needed = CGFloat(first) * (isCompact ? 14 : 28) + (isCompact ? 60 : 140)
        return max(isCompact ? 260 : 300, needed) + labelHeight
    }

    public init(diagram: NetWorthFlowDiagram, size: CGSize, isCompact: Bool) {
        let columns = Self.columns(of: diagram)
        let amounts = diagram.nodes.map { CGFloat($0.amount.double) }
        let gap: CGFloat = isCompact ? 14 : 28
        let (top, side): (CGFloat, CGFloat) = (8, 8)
        let room = size.height - top - Self.labelHeight
        let last = columns.max() ?? 0

        var scale = CGFloat.greatestFiniteMagnitude
        for column in 0...last {
            let members = columns.indices.filter { columns[$0] == column }
            let total = members.reduce(0) { $0 + amounts[$1] }
            guard total > 0 else { continue }
            scale = min(scale, max(0, room - CGFloat(members.count - 1) * gap) / total)
        }
        if scale == .greatestFiniteMagnitude { scale = 0 }

        var frames = Array(repeating: CGRect.zero, count: diagram.nodes.count)
        for column in 0...last {
            let members = columns.indices.filter { columns[$0] == column }
            let heights = members.map { amounts[$0] * scale }
            let full = heights.reduce(0, +) + CGFloat(max(0, members.count - 1)) * gap
            // A box sits level with what feeds it, below the one above it, and
            // leaves room for those under it.
            var y = top
            var below = full
            for (member, height) in zip(members, heights) {
                let sources = diagram.links.filter { Int($0.target) == member }.map { frames[Int($0.source)] }
                let weight = sources.reduce(0) { $0 + $1.height }
                let middle = weight > 0
                    ? sources.reduce(0) { $0 + $1.midY * $1.height } / weight - height / 2
                    : y
                let place = min(max(y, sources.isEmpty ? y : middle), top + room - below)
                frames[member] = CGRect(
                    x: side + (size.width - 2 * side - Self.nodeWidth) * CGFloat(column) / CGFloat(max(last, 1)),
                    y: max(y, place),
                    width: Self.nodeWidth,
                    height: height
                )
                y = frames[member].maxY + gap
                below -= height + gap
            }
        }
        self.frames = frames

        var left = Array(repeating: CGFloat(0), count: frames.count)
        var right = left
        ribbons = diagram.links.enumerated().map { index, link in
            let (source, target) = (Int(link.source), Int(link.target))
            let thickness = CGFloat(link.amount.double) * scale
            let start = CGPoint(x: frames[source].maxX, y: frames[source].minY + right[source] + thickness / 2)
            let end = CGPoint(x: frames[target].minX, y: frames[target].minY + left[target] + thickness / 2)
            right[source] += thickness
            left[target] += thickness
            return Ribbon(link: index, start: start, end: end, thickness: max(thickness, 1))
        }
    }

    /// How many steps each box is from the left edge. A category without
    /// listed items starts there too.
    static func columns(of diagram: NetWorthFlowDiagram) -> [Int] {
        var columns = Array(repeating: 0, count: diagram.nodes.count)
        for _ in diagram.nodes.indices {
            for link in diagram.links {
                columns[Int(link.target)] = max(columns[Int(link.target)], columns[Int(link.source)] + 1)
            }
        }
        return columns
    }
}
