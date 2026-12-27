import QuartzCore
import SwiftUI

struct MercuryMorph: View {
    let size: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.isLuminanceReduced) private var dimmed
    @Environment(\.scenePhase) private var scene
    @Environment(\.displayScale) private var scale
    @Environment(\.colorScheme) private var scheme
    @State private var visible = true
    @State private var start = CACurrentMediaTime()

    var body: some View {
        let still = reduced || dimmed || scene != .active || !visible
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: still)) { _ in
            let seconds = still ? 4.5 : (CACurrentMediaTime() - start).truncatingRemainder(dividingBy: 9)
            Rectangle().fill(ShaderLibrary.hasteRunning(
                .boundingRect, .float(Float(seconds)), .float(scale), .float(scheme == .light ? 1.0 : 0.0)))
        }
        .frame(width: size, height: size)
        .onGeometryChange(for: Bool.self) { geometry in
            guard let viewport = geometry.bounds(of: .scrollView) else { return true }
            return viewport.intersects(CGRect(origin: .zero, size: geometry.size))
        } action: { visible = $0 }
        .accessibilityHidden(true)
    }
}
