import CoreGraphics

/// Tiles whose areas follow their amounts, kept as square as they can be
/// (squarified treemap).
public enum TreemapLayout {
    /// A frame for each amount, in order. Amounts are positive, largest first.
    public static func frames(for amounts: [Double], in size: CGSize) -> [CGRect] {
        let total = amounts.reduce(0, +)
        guard total > 0, size.width > 0, size.height > 0 else { return amounts.map { _ in .zero } }
        let scale = size.width * size.height / total
        let areas = amounts.map { $0 * scale }
        var free = CGRect(origin: .zero, size: size)
        var frames: [CGRect] = []
        var start = 0
        while start < areas.count {
            let side = min(free.width, free.height)
            var end = start + 1
            while end < areas.count, worst(areas[start...end], side) <= worst(areas[start..<end], side) {
                end += 1
            }
            let row = areas[start..<end]
            let depth = row.reduce(0, +) / side
            let isColumn = free.width >= free.height
            var offset: CGFloat = 0
            for area in row {
                let length = area / depth
                frames.append(isColumn
                    ? CGRect(x: free.minX, y: free.minY + offset, width: depth, height: length)
                    : CGRect(x: free.minX + offset, y: free.minY, width: length, height: depth))
                offset += length
            }
            free = isColumn
                ? CGRect(x: free.minX + depth, y: free.minY, width: max(0, free.width - depth), height: free.height)
                : CGRect(x: free.minX, y: free.minY + depth, width: free.width, height: max(0, free.height - depth))
            start = end
        }
        return frames
    }

    /// How far from square the least square tile of a row is.
    private static func worst(_ row: ArraySlice<Double>, _ side: CGFloat) -> CGFloat {
        let sum = row.reduce(0, +)
        guard side > 0, sum > 0, let largest = row.max(), let smallest = row.min(), smallest > 0 else { return .infinity }
        let (edge, area) = (side * side, sum * sum)
        return max(edge * largest / area, area / (edge * smallest))
    }
}
