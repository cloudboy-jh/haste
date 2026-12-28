import ActivityKit
import SwiftUI
import WidgetKit

private let mercury = Color(red: 0.61, green: 0.55, blue: 1.0)
private let lavender = Color(red: 0.78, green: 0.74, blue: 1.0)
private let obsidian = Color(red: 0.043, green: 0.043, blue: 0.055)
private let porcelain = Color(red: 0.98, green: 0.973, blue: 0.957)
private let pearl = Color(red: 0.933, green: 0.949, blue: 0.973)
private let amethyst = Color(red: 0.58, green: 0.32, blue: 0.98)
private let silver = Color(red: 0.98, green: 0.98, blue: 1)
private let commandFoil = LinearGradient(colors: [amethyst, silver, amethyst, silver],
                                         startPoint: .topLeading, endPoint: .bottomTrailing)
private typealias Recording = HasteActivityAttributes.ContentState.Recording

struct HasteLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: HasteActivityAttributes.self) { context in
            let status = ActivityStatus(context)
            VStack(spacing: 12) {
                HStack(spacing: 10) {
                    HareMark(size: 38, recording: status.recording)
                    Title()
                    Spacer(minLength: 0)
                    if status.phase == .approval, status.url != nil {
                        Text(status.label).font(.subheadline.weight(.semibold)).foregroundStyle(lavender)
                    } else {
                        PhasePill(status: status, lockScreen: true).layoutPriority(1)
                    }
                }
                if let key = status.planReference {
                    PlanControls(route: .command, session: context.attributes.sessionID, reference: key)
                } else if status.phase == .approval, let url = status.url {
                    DecisionReview(url: url)
                } else {
                    RecordingRow(status: status, sessionID: context.attributes.sessionID)
                }
            }
            .padding(14)
            .frame(minHeight: 84)
            .activityBackgroundTint(obsidian)
            .activitySystemActionForegroundColor(porcelain)
            .widgetURL(status.url)
        } dynamicIsland: { context in
            let status = ActivityStatus(context)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    HStack(spacing: 6) {
                        HareMark(size: 30, recording: status.recording)
                        Title()
                    }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    PhasePill(status: status)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    if let key = status.planReference {
                        PlanControls(route: .command, session: context.attributes.sessionID, reference: key, island: true)
                            .padding(.horizontal, 6)
                    } else if status.phase == .approval, let url = status.url {
                        DecisionReview(url: url, island: true).padding(.horizontal, 6)
                    } else {
                        RecordingRow(status: status, sessionID: context.attributes.sessionID)
                            .padding(.horizontal, 6).padding(.top, 4)
                    }
                }
            } compactLeading: {
                IslandMark(status: status)
            } compactTrailing: {
                CompactStatus(status: status)
            } minimal: {
                IslandMark(status: status, badged: true)
            }
            .widgetURL(status.url)
            .keylineTint(status.tint)
        }
    }
}

/// Every presentation drops the last phase, meter and controls together when updates expire.
private struct ActivityStatus {
    let phase: HasteActivityAttributes.ContentState.Phase?
    let label: String
    let bands: [Double]
    let runningStep: Int?
    let recording: Recording?
    let url: URL?
    let planReference: String?

    init(_ context: ActivityViewContext<HasteActivityAttributes>) {
        planReference = context.isStale ? nil : context.state.planReference
        url = context.isStale ? nil : context.state.reviewURL
        recording = context.isStale ? nil : context.state.recording
        runningStep = context.state.runningStep
        phase = context.isStale ? nil : context.state.phase
        label = context.isStale ? "Out of date" : context.state.label
        bands = phase == .listening ? context.state.bands : []
    }

    @ViewBuilder func icon(size: CGFloat) -> some View {
        switch phase {
        case .listening: Image(systemName: "mic.fill")
        case .finishing: Image(systemName: "ellipsis")
        case .running: RunningMark(step: runningStep, size: size)
        case .approval: Image(systemName: "hand.raised.fill")
        case .done: Image(systemName: "checkmark")
        case .error: Image(systemName: "exclamationmark.triangle.fill")
        case nil: Image(systemName: "clock")
        }
    }

    var tint: Color {
        if recording == .command { return amethyst }
        return switch phase {
        case .listening: lavender
        case .finishing, .running: mercury
        case .approval: url == nil ? .orange : lavender
        case .done: .mint
        case .error: Color(red: 1, green: 0.46, blue: 0.43)
        case nil: porcelain.opacity(0.72)
        }
    }
}

// Keep each droplet alive between ActivityKit updates. WidgetKit can interpolate
// transforms, but it can't run the app's Metal animation between snapshots.
private struct RunningMark: View {
    let step: Int?
    let size: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.isLuminanceReduced) private var dimmed

    var body: some View {
        let animatedStep = reduced || dimmed ? nil : step
        let still = animatedStep == nil
        // Only the shape repeats. Wrapping the angle makes the orbit spin
        // backwards when a new cycle starts.
        let tick = animatedStep ?? 1
        let split = tick % 3 == 0
        let orbit = tick % 3 == 1
        let merged = tick % 3 == 2
        let turn = Angle.degrees(30 + Double(tick) * 120)
        let flow: Animation? = still ? nil : .easeInOut(duration: merged ? 1.1 : 1.8)

        ZStack {
            bead
                .scaleEffect(merged ? 0.16 : split ? 0.29 : 0.28)
                .offset(x: size * (merged ? 0 : split ? -0.30 : -0.13),
                        y: orbit ? -0.225 * size : 0)
            bead
                .scaleEffect(orbit ? 0.26 : 0.12)
                .offset(x: orbit ? -0.13 * size : 0,
                        y: orbit ? 0.225 * size : 0)
            // The satellites disappear behind the main drop. Let its height
            // overshoot more than its width as the three collide.
            bead
                .scaleEffect(x: merged ? 0.61 : split ? 0.52 : 0.33, y: 1)
                .animation(flow, value: tick)
                .scaleEffect(x: 1, y: merged ? 0.68 : split ? 0.45 : 0.33)
                .animation(merged ? .spring(duration: 1.5, bounce: 0.42).delay(0.3) : flow, value: tick)
                .offset(x: size * (merged ? 0 : split ? 0.145 : 0.26))
        }
        .animation(flow, value: tick)
        .rotationEffect(turn)
        .animation(still ? nil : .linear(duration: 2), value: tick)
        .accessibilityHidden(true)
    }

    private var bead: some View {
        Image(.mercuryBead)
            .renderingMode(.original)
            .resizable()
            .frame(width: size, height: size)
    }
}

private struct HareMark: View {
    let size: CGFloat
    let recording: Recording?

    var body: some View {
        Image("Hare")
            .renderingMode(.original)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .saturation(recording == .command ? 0 : 1)
            .contrast(recording == .command ? 1.4 : 1)
            .overlay {
                switch recording {
                case .pearl: pearl.opacity(0.5).blendMode(.sourceAtop)
                case .command: commandFoil.opacity(0.62).blendMode(.sourceAtop)
                case nil: EmptyView()
                }
            }
            .compositingGroup()
            .accessibilityHidden(true)
    }
}

private struct IslandMark: View {
    @Environment(\.isDynamicIslandLimitedInWidth) private var limited
    let status: ActivityStatus
    var badged = false

    var body: some View {
        ZStack {
            HareMark(size: limited ? 19 : 28, recording: status.recording)
            if badged {
                status.icon(size: limited ? 9 : 12)
                    .font(.system(size: limited ? 7 : 9, weight: .bold))
                    .foregroundStyle(obsidian)
                    .frame(width: limited ? 11 : 14, height: limited ? 11 : 14)
                    .background(status.phase == .running ? obsidian : status.tint, in: Circle())
                    .overlay(Circle().stroke(.black, lineWidth: 1))
                    .offset(x: limited ? 4 : 6, y: limited ? 6 : 8)
            }
        }
        .frame(width: limited ? 28 : 36, height: limited ? 28 : 36)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Haste")
        .accessibilityValue(Text(verbatim: badged ? status.label : ""))
    }
}

private struct CompactStatus: View {
    @Environment(\.isDynamicIslandLimitedInWidth) private var limited
    let status: ActivityStatus

    var body: some View {
        Group {
            if status.phase == .listening {
                // 18.5 pt square, including the corner dots, inside a 28 pt circle.
                SteppedMatrix(bands: status.bands, command: status.recording == .command,
                              columns: limited ? 5 : 8, radius: 2,
                              dot: limited ? 2.5 : 3, gap: limited ? 1.5 : 2)
            } else {
                status.icon(size: limited ? 21 : 24)
                    .font(.system(size: limited ? 14 : 17, weight: .semibold))
                    .foregroundStyle(status.tint)
            }
        }
        .frame(width: limited ? 28 : 40, height: limited ? 28 : 36)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: status.label))
    }
}

private struct Title: View {
    var body: some View {
        Text("Haste")
            .font(.subheadline.weight(.semibold))
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
            .foregroundStyle(porcelain)
            .lineLimit(1)
    }
}

private struct PhasePill: View {
    let status: ActivityStatus
    var lockScreen = false

    var body: some View {
        HStack(spacing: 5) {
            status.icon(size: lockScreen ? 26 : 18)
                .foregroundStyle(status.tint)
                .accessibilityHidden(true)
            Text(verbatim: status.label)
                .foregroundStyle(porcelain)
                .lineLimit(1)
                .minimumScaleFactor(0.75)
                .contentTransition(.opacity)
        }
        .font(.caption.weight(.semibold))
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .background(status.tint.opacity(0.16), in: Capsule())
    }
}

private struct RecordingRow: View {
    let status: ActivityStatus
    let sessionID: String

    var body: some View {
        if status.phase == .listening {
            HStack(spacing: 12) {
                control(cancel: true)
                SteppedMatrix(bands: status.bands, command: status.recording == .command,
                              columns: 12, radius: 3, dot: 4, gap: 2.5)
                    .accessibilityHidden(true)
                control(cancel: false)
            }
            .transition(.asymmetric(insertion: .opacity, removal: .identity))
        }
    }

    private func control(cancel: Bool) -> some View {
        Button(intent: RecordingControlIntent(sessionID: sessionID, cancel: cancel)) {
            HStack(spacing: 5) {
                Image(systemName: cancel ? "xmark" : "stop.fill")
                    .font(.caption.weight(.bold))
                Text(cancel ? "Cancel" : "Stop")
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
            .foregroundStyle(cancel ? porcelain : obsidian)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(cancel ? porcelain.opacity(0.14) : status.recording == .command ? silver : lavender,
                        in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(cancel ? "Cancel recording" : "Stop recording")
        .id(cancel)
    }
}

/// Peak-pool the whole spectrum so compact views retain narrow peaks. Silence stays flat.
private struct SteppedMatrix: View {
    let bands: [Double]
    let command: Bool
    let columns: Int
    let radius: Int
    let dot: CGFloat
    let gap: CGFloat

    var body: some View {
        HStack(spacing: gap) {
            ForEach(0..<columns, id: \.self) { column in
                let start = column * bands.count / columns
                let end = (column + 1) * bands.count / columns
                let peak = bands[start..<end].max() ?? 0
                let reach = Int((peak * Double(radius)).rounded())
                VStack(spacing: gap) {
                    ForEach(-radius...radius, id: \.self) { row in
                        let ink = row == 0 ? porcelain : abs(row) == 1 ? lavender : mercury
                        Circle()
                            .fill(ink)
                            .opacity(abs(row) <= reach ? 1 : 0.19)
                            .frame(width: dot, height: dot)
                    }
                }
            }
        }
        // One stationary Mercury reflection spans the dots, even in silence.
        .overlay {
            if command { commandFoil.blendMode(.sourceAtop) }
        }
        .compositingGroup()
        .animation(.easeOut(duration: 0.14), value: bands)
    }
}
