import ActivityKit
import SwiftUI
import WidgetKit

private let porcelain = Color(red: 0.98, green: 0.973, blue: 0.957)
private let lavender = Color(red: 0.78, green: 0.74, blue: 1)
private let obsidian = Color(red: 0.055, green: 0.055, blue: 0.075)

struct WorkLiveWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: WorkLiveAttributes.self) { context in
            let status = WorkStatus(context)
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    WorkBrand(size: 26)
                    Text("Haste").font(.subheadline.weight(.semibold))
                    Spacer(minLength: 4)
                    WorkPhase(status: status)
                }
                WorkProgress(status: status)
            }
            .foregroundStyle(porcelain)
            .padding(15)
            .background(LinearGradient(colors: [status.tint.opacity(0.13), .clear],
                                       startPoint: .topLeading, endPoint: .trailing))
            .activityBackgroundTint(obsidian)
            .activitySystemActionForegroundColor(porcelain)
            .widgetURL(status.url)
        } dynamicIsland: { context in
            let status = WorkStatus(context)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    HStack(spacing: 5) {
                        WorkBrand(size: 26)
                        Text("Haste").font(.subheadline.weight(.semibold))
                    }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    WorkPhase(status: status)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    WorkProgress(status: status).padding(.horizontal, 6).padding(.top, 5)
                }
            } compactLeading: {
                WorkBrand(size: 23).accessibilityLabel("Haste")
            } compactTrailing: {
                WorkGlyph(status: status, showCount: true)
            } minimal: {
                WorkGlyph(status: status, showCount: false)
            }
            .widgetURL(status.url)
            .keylineTint(status.tint)
        }
    }
}

// Expiration removes both the review target and every progress indicator,
// including the compact and minimal island presentations.
private struct WorkStatus {
    typealias State = WorkLiveAttributes.ContentState
    let state: State?
    let label, symbol: String
    let tint: Color
    var url: URL? { state?.reviewURL }

    init(_ context: ActivityViewContext<WorkLiveAttributes>) {
        state = context.isStale || context.state.phase == .unavailable ? nil : context.state
        (label, symbol, tint) = switch state?.phase {
        case .working: ("Working", "gearshape.2.fill", lavender)
        case .waiting: ("Needs you", "hand.raised.fill", lavender)
        case .finished: ("Finished", "checkmark.circle.fill", .mint)
        case .failed: ("Failed", "exclamationmark.triangle.fill", .orange)
        case .cancelled: ("Cancelled", "stop.circle.fill", porcelain.opacity(0.8))
        case .unavailable, nil: ("Out of date", "clock", porcelain.opacity(0.7))
        }
    }
}

private struct WorkBrand: View {
    let size: CGFloat
    var body: some View {
        Image("Hare").resizable().scaledToFit().frame(width: size, height: size)
    }
}

private struct WorkGlyph: View {
    @Environment(\.isDynamicIslandLimitedInWidth) private var limited
    let status: WorkStatus
    let showCount: Bool
    var body: some View {
        let workers = status.state?.workers ?? 0
        let count = showCount && !limited && status.state?.phase == .working && workers > 0 && workers < 100
        HStack(spacing: 2) {
            Image(systemName: count ? "person.2.fill" : status.symbol)
            if count { Text("\(workers)").monospacedDigit().contentTransition(.numericText()) }
        }
        .font(.system(size: count ? 11 : limited ? 14 : 17, weight: .semibold))
        .foregroundStyle(status.tint)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: count ? "\(workers) active workers" : status.label))
    }
}

private struct WorkPhase: View {
    let status: WorkStatus
    var body: some View {
        Label(status.label, systemImage: status.symbol)
            .font(.caption.weight(.semibold))
            .foregroundStyle(status.tint)
            .lineLimit(1).minimumScaleFactor(0.75)
            .padding(.horizontal, 9).padding(.vertical, 6)
            .background(status.tint.opacity(0.12), in: Capsule())
    }
}

private struct WorkProgress: View {
    let status: WorkStatus
    var body: some View {
        HStack(spacing: 10) {
            if let state = status.state {
                if state.steps > 0 {
                    MercuryTrail(steps: min(4, state.steps), phase: state.phase, tint: status.tint)
                }
                if let passed = state.passed {
                    Label("\(passed) passed", systemImage: "checkmark").foregroundStyle(.mint)
                }
                if let failed = state.failed, failed > 0 || state.passed == nil {
                    Label("\(failed) failed", systemImage: "xmark").foregroundStyle(failed > 0 ? Color.orange : porcelain)
                }
                if state.workers > 0, !state.terminal {
                    Label("\(state.workers) active", systemImage: "person.2.fill").foregroundStyle(lavender)
                }
                if state.passed == nil, state.failed == nil, state.workers == 0 || state.terminal {
                    Text("Unlock to review").foregroundStyle(porcelain.opacity(0.75))
                }
            } else {
                Text("Open Haste to refresh").foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .font(.caption.weight(.medium)).monospacedDigit()
        .lineLimit(1).minimumScaleFactor(0.72)
        .contentTransition(.numericText())
        .accessibilityElement(children: .combine)
    }
}

// Only observed milestones get a bead. No fraction, remaining time, or
// projected completion is inferred from a count of confirmed milestones.
private struct MercuryTrail: View {
    let steps: Int
    let phase: WorkLiveAttributes.ContentState.Phase
    let tint: Color
    var body: some View {
        HStack(spacing: 0) {
            ForEach(0..<steps, id: \.self) { index in
                if index > 0 {
                    Capsule().fill(LinearGradient(colors: [lavender, .white, tint], startPoint: .top, endPoint: .bottom))
                        .frame(width: 14, height: 2).shadow(color: lavender, radius: 3)
                }
                let current = index == steps - 1
                Group {
                    if current && (phase == .waiting || phase == .failed) {
                        Circle().strokeBorder(tint, lineWidth: 2.5)
                            .overlay {
                                if phase == .failed {
                                    Capsule().fill(tint).frame(height: 2.5).rotationEffect(.degrees(45))
                                }
                            }
                    } else if current && phase == .finished {
                        Path { path in
                            path.move(to: CGPoint(x: 0, y: 7))
                            path.addLine(to: CGPoint(x: 5, y: 12))
                            path.addLine(to: CGPoint(x: 13, y: 2))
                        }
                        .stroke(LinearGradient(colors: [.white, lavender, .white], startPoint: .top, endPoint: .bottom),
                                style: StrokeStyle(lineWidth: 2.7, lineCap: .round, lineJoin: .round))
                    } else {
                        Image(.mercuryBead).resizable().scaledToFit()
                    }
                }
                .frame(width: current ? 14 : 8, height: current ? 14 : 8)
                .shadow(color: current ? tint : lavender.opacity(0.65), radius: current ? 5 : 2)
            }
        }
        .frame(height: 20)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(steps) recorded milestones")
    }
}
