import SwiftUI

/// The feed reports history, not a plan. Draw only observed steps, never a
/// starting point, a target, or a milestone for each worker.
struct WorkProgress: View {
    let item: WorkItem

    var body: some View {
        if let steps = item.evidence?.steps, steps.count > 1 {
            HStack(spacing: 0) {
                ForEach(1..<steps.count, id: \.self) { _ in
                    Circle().frame(width: 12, height: 12)
                    Rectangle().frame(height: 2.5)
                }
                Image(systemName: endpoint)
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(Color.obsidian)
                    .frame(width: 26, height: 26)
                    .background(item.tint, in: .circle)
            }
            .foregroundStyle(Color.porcelain.opacity(0.55))
            .frame(minWidth: 88, maxWidth: 116)
            .allowsHitTesting(false)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Progress")
            .accessibilityValue(Text(verbatim: steps.joined(separator: ", ")))
        }
    }

    private var endpoint: String {
        if item.state == "failed" || (item.evidence?.failed ?? 0) > 0 { return "exclamationmark" }
        switch item.state {
        case "waiting": return "questionmark"
        case "finished": return "checkmark"
        case "cancelled": return "stop.fill"
        default: return item.evidence?.passed == nil ? "waveform" : "testtube.2"
        }
    }
}
