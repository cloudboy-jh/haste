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
                    WorkBrand(size: 31)
                    Text("Haste").font(.subheadline.weight(.semibold))
                    Spacer(minLength: 4)
                    WorkPhase(status: status)
                }
                if let key = status.state?.planReference {
                    PlanControls(route: .work, session: context.attributes.nonce.uuidString, reference: key)
                } else if status.state?.phase == .waiting {
                    DecisionReview(url: status.url)
                } else {
                    Text(status.headline).font(.title2.weight(.semibold))
                    WorkProgress(status: status)
                }
            }
            .foregroundStyle(porcelain)
            .padding(.horizontal, 19).padding(.vertical, 16)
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
                    if let key = status.state?.planReference {
                        PlanControls(route: .work, session: context.attributes.nonce.uuidString, reference: key, island: true)
                            .padding(.horizontal, 6)
                    } else if status.state?.phase == .waiting {
                        DecisionReview(url: status.url, island: true).padding(.horizontal, 6)
                    } else {
                        WorkProgress(status: status).padding(.horizontal, 6).padding(.top, 5)
                    }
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
    var headline: String {
        switch state?.phase {
        case .working: state?.passed == nil ? "Work in progress" : "Checking the changes"
        case .waiting: "1 decision waiting"
        case .finished: "Work ready to review"
        case .failed: "Task failed"
        case .cancelled: "Task stopped"
        default: "Status unavailable"
        }
    }

    init(_ context: ActivityViewContext<WorkLiveAttributes>) {
        state = context.isStale || context.state.phase == .unavailable ? nil : context.state
        (label, symbol, tint) = switch state?.phase {
        case .working: ("Working", "gearshape.2.fill", lavender)
        case .waiting: (state?.plan == true ? "Plan ready" : "Needs you", "questionmark.bubble", lavender)
        case .finished: ("Finished", "checkmark.circle.fill", .mint)
        case .failed: ("Failed", "exclamationmark.triangle.fill", .orange)
        case .cancelled: ("Cancelled", "stop.circle.fill", porcelain.opacity(0.8))
        case .unavailable, nil: ("Out of date", "clock", porcelain.opacity(0.7))
        }
    }
}

// The background tap stays review-only. No title, prompt, plan text or
// source-defined choice is ever shown outside the unlocked app.
struct PlanControls: View {
    let route: ReviewLink
    let session: String
    let reference: String
    var island = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !island {
                Label("Unlock to review the plan", systemImage: "lock")
                    .font(.subheadline).foregroundStyle(porcelain.opacity(0.8))
            }
            HStack(spacing: 9) {
                if island, let url = route.url(reference) {
                    Link(destination: url) {
                        HStack(spacing: 4) {
                            Text("Review")
                            Image(systemName: "arrow.up.right").font(.caption)
                        }
                        .foregroundStyle(lavender)
                        .frame(minHeight: 44)
                    }
                    .accessibilityLabel("Review plan")
                }
                control(.decline)
                control(.accept)
            }
            .id(reference)
            .font(.subheadline.weight(.semibold))
        }
        .lineLimit(1).minimumScaleFactor(0.8)
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
    }

    private func control(_ answer: PlanAnswer) -> some View {
        let accept = answer == .accept
        return Button(intent: PlanDecisionIntent(source: route, session: session, reference: reference, answer: answer)) {
            HStack(spacing: 5) {
                Image(systemName: accept ? "checkmark" : "xmark").font(.caption.weight(.bold))
                Text(verbatim: answer.title)
            }
            .foregroundStyle(accept ? obsidian : porcelain)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(accept ? lavender : porcelain.opacity(0.14), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(accept ? "Accept plan" : "Decline plan")
        .accessibilityHint("Unlocks Haste and checks the plan on your Mac.")
    }
}

struct DecisionReview: View {
    let url: URL?
    var island = false

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 5) {
                Text("1 decision waiting").font(island ? .headline : .title2.weight(.semibold))
                if !island {
                    Text("Unlock to review").font(.subheadline).foregroundStyle(porcelain.opacity(0.75))
                }
            }
            Spacer(minLength: 0)
            if let url {
                if island {
                    Link(destination: url) {
                        HStack(spacing: 6) {
                            Text("Review")
                            Image(systemName: "arrow.up.right")
                        }
                        .font(.subheadline.weight(.semibold)).foregroundStyle(lavender)
                        .padding(.horizontal, 14).frame(minHeight: 44)
                        .background(lavender.opacity(0.17), in: .capsule)
                    }
                } else {
                    Image(systemName: "chevron.right").foregroundStyle(lavender).accessibilityHidden(true)
                }
            }
        }
        .foregroundStyle(porcelain)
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
        Text(status.label)
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(status.tint)
            .lineLimit(1).minimumScaleFactor(0.75)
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
