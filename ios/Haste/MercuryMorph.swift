import QuartzCore
import SwiftUI

struct MercuryMorph: View {
    let size: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.isLuminanceReduced) private var dimmed
    @Environment(\.scenePhase) private var scene
    @Environment(\.displayScale) private var scale
    @State private var start = CACurrentMediaTime()

    var body: some View {
        let still = reduced || dimmed
        TimelineView(.animation(minimumInterval: 1.0 / 60, paused: still || scene != .active)) { _ in
            let seconds = still ? 4.5 : (CACurrentMediaTime() - start).truncatingRemainder(dividingBy: 9)
            Rectangle().fill(ShaderLibrary.hasteRunning(.boundingRect, .float(Float(seconds)), .float(Float(scale))))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
