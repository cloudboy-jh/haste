import SwiftUI

struct HomeWorkCards: View {
    let machine: String
    let items: [WorkItem]
    let compact: Bool
    let review: (WorkRef) -> Void
    @State private var current: String?

    var body: some View {
        VStack(spacing: compact ? 8 : 14) {
            Divider().padding(.horizontal, 18)
            ScrollView(.horizontal) {
                LazyHStack(spacing: 0) {
                    ForEach(items) { item in
                        let ref = item.ref(on: machine)
                        Button { review(ref) } label: {
                            WorkCard(item: item, compact: compact)
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint("Review in Activity")
                        .accessibilityIdentifier("homeWork-\(item.id)")
                        .containerRelativeFrame(.horizontal)
                    }
                }
                .scrollTargetLayout()
            }
            .scrollIndicators(.hidden)
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .scrollTargetBehavior(.paging)
            .scrollPosition(id: $current, anchor: .center)
            .fixedSize(horizontal: false, vertical: true)
            if items.count > 1 {
                let index = items.firstIndex { $0.id == current } ?? 0
                HStack(spacing: 5) {
                    if items.count <= 7 {
                        ForEach(items.indices, id: \.self) { page in
                            Capsule().fill(page == index ? Color.lilac : .white.opacity(0.22))
                                .frame(width: page == index ? 15 : 5, height: 5)
                        }
                    } else {
                        Text("\(index + 1) / \(items.count)")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Item \(index + 1) of \(items.count)")
            }
        }
        .padding(.top, compact ? 8 : 14)
        .padding(.bottom, compact ? 12 : 18)
        .privacySensitive()
    }
}

private struct WorkCard: View {
    let item: WorkItem
    let compact: Bool
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let attention = item.group == .needsYou
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                HarnessTile(item: item)
                VStack(alignment: .leading, spacing: 3) {
                    Text(compact ? item.title : item.identity)
                        .font(.subheadline.weight(.semibold)).lineLimit(1)
                    if compact {
                        state
                    } else if let context = item.project == item.source ? item.model : item.project ?? item.model {
                        Text(context).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                if !typeSize.isAccessibilitySize {
                    WorkTime(item: item).font(.caption).foregroundStyle(.secondary)
                }
                if compact { chevron }
            }
            if !compact {
                VStack(alignment: .leading, spacing: 5) {
                    Text(item.title).font(.title2.bold()).lineLimit(2)
                    if !item.detail.isEmpty {
                        Text(item.detail).font(.subheadline).foregroundStyle(.secondary)
                            .lineLimit(2, reservesSpace: true)
                    }
                }
                HStack(spacing: 6) {
                    state
                    Spacer(minLength: 0)
                    Text(attention ? "Review" : "Activity").font(.subheadline.weight(.medium))
                    chevron
                }
                .foregroundStyle(Color.lilac)
            }
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(.rect)
    }

    @ViewBuilder private var state: some View {
        if item.state == "waiting" {
            Label("Needs you", systemImage: "questionmark.circle")
                .font(.subheadline.weight(.semibold)).foregroundStyle(Color.lilac)
        } else {
            WorkState(state: item.state)
        }
    }

    private var chevron: some View {
        Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(Color.lilac)
            .accessibilityHidden(true)
    }
}

struct WorkHistory: View {
    @EnvironmentObject private var remote: Remote
    let review: (WorkRef) -> Void

    var body: some View {
        if let feed = remote.feed, let items = remote.workGroups[.finished] {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    Text("Recently finished on \(remote.computer ?? "Mac")")
                        .font(.subheadline.weight(.medium)).foregroundStyle(.secondary).padding(.bottom, 8)
                    ForEach(items) { item in
                        let ref = item.ref(on: feed.machine)
                        Button { review(ref) } label: {
                            HStack(spacing: 12) {
                                HarnessTile(item: item)
                                VStack(alignment: .leading, spacing: 6) {
                                    Text(item.title).font(.headline).lineLimit(2)
                                    Text(item.identity).font(.subheadline).foregroundStyle(.secondary)
                                    HStack(spacing: 10) {
                                        WorkState(state: item.state)
                                        WorkTime(item: item).font(.caption).foregroundStyle(.secondary)
                                    }
                                }
                                Spacer(minLength: 0)
                                Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(.secondary)
                            }
                            .multilineTextAlignment(.leading).padding(14)
                            .background(.white.opacity(0.055), in: .rect(cornerRadius: 18))
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint("Review in Activity")
                        .accessibilityIdentifier("history-\(item.id)")
                    }
                }
                .frame(maxWidth: 610).padding(16)
            }
            .scrollBounceBehavior(.basedOnSize)
            .privacySensitive()
        } else if remote.connected, remote.activityAccess == true, remote.feed == nil, remote.feedError == nil {
            ProgressView("Checking Activity…")
        } else {
            ContentUnavailableView("No recent work", systemImage: "clock.arrow.circlepath", description: Text(emptyMessage))
        }
    }

    private var emptyMessage: String {
        if !remote.connected { return "Reconnect to see recently finished work." }
        if let error = remote.feedError { return error }
        if remote.activityAccess == nil { return "Update Haste on your Mac to share Activity." }
        if remote.activityAccess == false { return "Allow View Activity in Haste → Settings → iPhone on your Mac." }
        return "Only recent Activity results appear here. Your Mac’s dictation and command history aren’t shared."
    }
}

struct DiscoverCommands: View {
    @EnvironmentObject private var remote: Remote
    let runCommand: (String) -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                if remote.dictation {
                    Label("Slide right while talking to switch from dictation to a command.", systemImage: "waveform")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                Text("Tap to run on your Mac").font(.headline)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 248), spacing: 10)], spacing: 10) {
                    example("Can you hear me?", icon: "mic")
                    example("Who are you?", icon: "bubble.left")
                    if remote.expanded {
                        example("What’s running?", icon: "macwindow")
                        example("How many displays?", icon: "display")
                        example("What’s playing?", icon: "music.note")
                    }
                    if remote.canOpenBraveTab { example(braveCommand, icon: "plus.rectangle.on.rectangle") }
                }
                Button("What can you do?", systemImage: "sparkles") { runCommand("What can you do?") }
                    .buttonStyle(.glass).controlSize(.large).foregroundStyle(Color.lilac)
                    .accessibilityHint("Ask your Mac for all available examples")
                    .accessibilityIdentifier("shortcut-discover")
            }
            .disabled(!remote.connected || remote.busy)
            .frame(maxWidth: 610, alignment: .leading).padding(16)
            if !remote.connected { Notice(message: "Reconnect to your Mac to try these examples.") }
        }
        .scrollBounceBehavior(.basedOnSize)
    }

    private func example(_ phrase: String, icon: String) -> some View {
        Button { runCommand(phrase) } label: {
            HStack(spacing: 12) {
                Image(systemName: icon).foregroundStyle(Color.lilac).frame(width: 24)
                Text(phrase).font(.body.weight(.medium)).multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: "arrow.up.right").font(.caption.bold()).foregroundStyle(.secondary)
            }
            .padding(16).frame(minHeight: 60)
            .background(.white.opacity(0.06), in: .rect(cornerRadius: 18))
            .contentShape(.rect)
        }
        .buttonStyle(.plain).accessibilityLabel(phrase).accessibilityHint("Run on your Mac")
    }
}
