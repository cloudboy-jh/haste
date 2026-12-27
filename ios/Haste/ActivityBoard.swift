import SwiftUI

struct ActivityBoard<Tools: View>: View {
    @EnvironmentObject private var remote: Remote
    let wide: Bool
    let split: Bool
    let locked: Bool
    let motion: Namespace.ID
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Binding var selected: WorkRef?
    @Binding var listPosition: String?
    @ViewBuilder let tools: () -> Tools

    private var machine: String { remote.computer ?? "Mac" }
    private var hasActivity: Bool {
        guard remote.connected, remote.activityAccess == true, let feed = remote.feed else { return false }
        return (remote.workGroups[.idle]?.count ?? 0) < feed.items.count
    }

    var body: some View {
        VStack(spacing: 0) {
            if split {
                Text("Activity").font(.title.bold()).accessibilityAddTraits(.isHeader)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16).frame(height: 60)
            } else {
                DeviceHeader(title: "Activity", actions: tools)
                    .padding(.horizontal, 16).padding(.vertical, 8)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    sharedWork
                }
                .frame(maxWidth: 570, alignment: .leading)
                .padding(.horizontal, split ? 12 : 16).padding(.top, 8).padding(.bottom, 22)
            }
            .defaultScrollAnchor(!hasActivity ? .center : .top, for: .alignment)
            .scrollBounceBehavior(.basedOnSize)
            .scrollPosition(id: $listPosition)
            .disabled(locked)
            .accessibilityIdentifier("activityList")
        }
        .privacySensitive()
    }

    @ViewBuilder private var sharedWork: some View {
        if !remote.connected {
            if let last = remote.lastContact {
                Text("Last contact: \(Text(last, style: .relative)) ago").font(.footnote).foregroundStyle(.secondary)
            }
            Text(remote.notice ?? "Reconnect to see the latest work.")
                .foregroundStyle(.secondary).multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
        } else if remote.activityAccess != true {
            emptyState("View Activity is off", message: remote.activityAccess == nil ? "Update Haste on your Mac to share Activity." : "On your Mac, open Haste → Settings → iPhone and allow View Activity.")
        } else if let feed = remote.feed {
            activity(feed)
            if !feed.unavailable.isEmpty {
                Label("Unavailable: \(feed.unavailable.joined(separator: ", "))", systemImage: "exclamationmark.circle")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        } else if let error = remote.feedError {
            Notice(message: error)
        } else {
            ProgressView("Checking Activity…").frame(maxWidth: .infinity)
        }
    }

    @ViewBuilder private func activity(_ feed: WorkFeed) -> some View {
        let groups = remote.workGroups
        if (groups[.idle]?.count ?? 0) == feed.items.count {
            emptyState("Nothing active", message: "Idle sessions are in Machines.")
        }
        ForEach(WorkItem.Group.allCases, id: \.self) { group in
            if group != .idle, let items = groups[group] {
                VStack(alignment: .leading, spacing: 9) {
                    groupHeader(group.rawValue, count: items.count, attention: group == .needsYou)
                    LazyVStack(spacing: 10) {
                        ForEach(items) { item in
                            let ref = item.ref(on: feed.machine)
                            let current = selected?.machine == feed.machine && selected?.id == item.id
                            Button {
                                guard !current else { return }
                                withAnimation(reduced ? nil : .smooth(duration: split ? 0.22 : 0.38)) {
                                    selected = ref
                                }
                            } label: {
                                ActivityCard(item: item, machine: machine, compact: split, selected: current)
                            }
                            .buttonStyle(.plain)
                            .matchedGeometryEffect(id: item.id, in: motion, properties: wide || reduced ? [] : .frame)
                            .accessibilityAddTraits(current ? .isSelected : [])
                            .accessibilityIdentifier("work-\(item.id)")
                        }
                    }.scrollTargetLayout()
                }
            }
        }
    }

    private func groupHeader(_ title: String, count: Int, attention: Bool = false) -> some View {
        HStack(spacing: 8) {
            Text(title).font(.headline)
            Text(count, format: .number).font(.caption.monospacedDigit().bold())
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(Color.porcelain.opacity(0.075), in: .capsule)
        }
        .foregroundStyle(attention ? Color.lilac : .porcelain.opacity(0.85))
        .padding(.horizontal, 4).accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
    }
}

private func emptyState(_ title: String, message: String) -> some View {
    VStack(spacing: 8) {
        Text(title).font(.headline)
        Text(message).font(.subheadline).foregroundStyle(.secondary)
    }.multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 20)
}

struct ActivityReview<Tools: View>: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    let ref: WorkRef
    let locked: Bool
    let machines: Bool
    @Binding var selected: WorkRef?
    @Binding var followUp: WorkDraft?
    @ViewBuilder let tools: () -> Tools

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                Button(machines ? "Back to Machines" : "Back to Activity", systemImage: "chevron.left") {
                    withAnimation(reduced ? nil : .smooth(duration: 0.32)) { selected = nil }
                }
                    .buttonStyle(HeaderButtonStyle()).accessibilityIdentifier("backToActivity").disabled(locked)
                Spacer(minLength: 0)
                Label(remote.computer ?? "Mac", systemImage: "laptopcomputer")
                    .font(.subheadline.weight(.medium)).lineLimit(1).foregroundStyle(.secondary)
                tools()
            }
            .padding(.horizontal, 16).padding(.vertical, 8)
            ScrollView {
                if let item = remote.feed?.item(ref) {
                    WorkDetail(item: item, machine: remote.computer ?? "Mac", ref: ref, locked: locked,
                               select: { selected = $0 }, start: { followUp = WorkDraft(ref: ref) })
                        .id(ref.id).frame(maxWidth: 610)
                        .padding(.horizontal, 20).padding(.vertical, 12)
                        .transition(reduced ? .identity : .opacity.combined(with: .offset(y: 8)))
                } else {
                    emptyState("Work unavailable", message: remote.connected ? "This item is no longer shared. Check the original session on your Mac." : "Reconnect to check the original session.")
                        .padding()
                }
            }
            .id(ref.id)
            .scrollBounceBehavior(.basedOnSize)
            .accessibilityIdentifier("workDetail")
        }
        .privacySensitive()
    }
}

struct WorkTime: View {
    let item: WorkItem

    var body: some View {
        if item.updated_ms != 0 {
            let date = Date(timeIntervalSince1970: Double(item.updated_ms) / 1000)
            TimelineView(.everyMinute) { context in
                if abs(context.date.timeIntervalSince(date)) < 60 {
                    Text("Now")
                } else {
                    Text(date.formatted(.relative(presentation: .numeric, unitsStyle: .abbreviated)))
                }
            }
            .monospacedDigit().lineLimit(1)
            .accessibilityLabel("Updated \(date.formatted(date: .abbreviated, time: .shortened))")
        }
    }
}

struct WorkState: View {
    let state: String
    private var appearance: (String, Color) {
        switch state {
        case "waiting": ("questionmark.circle.fill", .lilac)
        case "working": ("waveform", .workRunning)
        case "finished": ("checkmark.circle", .workFinished)
        case "failed": ("exclamationmark.circle.fill", .workFailed)
        case "cancelled": ("stop.circle", .porcelain.opacity(0.7))
        case "idle": ("pause.circle", .porcelain.opacity(0.7))
        default: ("questionmark.circle", .porcelain.opacity(0.7))
        }
    }
    var body: some View {
        Label(state.capitalized, systemImage: appearance.0)
            .font(.footnote.weight(.semibold)).foregroundStyle(appearance.1)
    }
}

extension WorkItem {
    var identity: String {
        if source == "OMP" { return "OMP · Terminal" }
        return harness == source || harness.isEmpty ? source : "\(harness) · \(source)"
    }
}
