import SwiftUI

struct HomeWorkCards: View {
    let machine: String
    let computer: String
    let items: [WorkItem]
    let compact: Bool
    let tall: Bool
    let review: (WorkRef) -> Void
    @Binding var current: String?
    @State private var pageHeight: CGFloat?
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        let index = items.firstIndex { $0.id == current } ?? 0
        VStack(spacing: compact ? 8 : tall ? 16 : 12) {
            Divider().padding(.horizontal, 20)
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: 0) {
                    ForEach(items) { item in
                        let visible = item.id == items[index].id
                        HomeTask(item: item, ref: item.ref(on: machine), computer: computer,
                                 tall: tall, compact: compact, review: review)
                            .containerRelativeFrame(.horizontal)
                            .fixedSize(horizontal: false, vertical: true)
                            .onGeometryChange(for: CGFloat?.self) { visible ? $0.size.height : nil } action: { height in
                                if let height { pageHeight = height }
                            }
                            .allowsHitTesting(visible)
                            .accessibilityElement(children: .contain)
                            .accessibilityHidden(!visible)
                    }
                }
                .scrollTargetLayout()
            }
            .scrollIndicators(.hidden)
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .scrollTargetBehavior(.paging)
            .scrollPosition(id: $current, anchor: .center)
            .frame(height: pageHeight, alignment: .top)
            .animation(reduced ? nil : .smooth(duration: 0.24), value: pageHeight)
            if items.count > 1 {
                HStack(spacing: 5) {
                    if items.count <= 7 {
                        ForEach(items.indices, id: \.self) { page in
                            Capsule().fill(page == index ? Color.lilac : Color.porcelain.opacity(0.22))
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
        .padding(.top, tall ? 14 : 8)
        .padding(.bottom, tall ? 18 : 12)
        .privacySensitive()
    }
}

private struct HomeTask: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    let item: WorkItem
    let ref: WorkRef
    let computer: String
    let tall: Bool
    let compact: Bool
    let review: (WorkRef) -> Void

    private var decision: Bool {
        !compact && item.source != "Haste" && item.choices.count <= 2 &&
            item.operation == .answer && remote.canRespond(ref)
    }

    var body: some View {
        let question = item.state == "waiting" && !item.detail.isEmpty
        let summary = question ? item.detail : item.testOutcome ?? item.progressTitle
        let workers = item.workers.prefix(item.state == "working" && !compact ? 2 : 0)
        VStack(alignment: .leading, spacing: tall ? 16 : 10) {
            Button { review(ref) } label: {
                VStack(alignment: .leading, spacing: compact ? 8 : tall ? 19 : 12) {
                    WorkByline(item: item, machine: computer, trailing: .project)
                    Text(item.title).font(.title2.bold())
                        .lineLimit(decision || typeSize.isAccessibilitySize ? nil : 2)
                        .accessibilityLabel(decision && !item.workers.isEmpty ? "\(item.title), \(workerCount)" : item.title)
                    HStack(spacing: 10) {
                        Text(summary).font(question ? .body : .headline)
                            .lineLimit(decision || typeSize.isAccessibilitySize ? nil : 2)
                            .fixedSize(horizontal: false, vertical: true)
                            .foregroundStyle(Color.porcelain.opacity(0.9))
                        Spacer(minLength: 0)
                        if !question && !typeSize.isAccessibilitySize { WorkProgress(item: item) }
                    }
                    if decision {
                        if tall, let result = item.testOutcome {
                            Text(result).font(.footnote).foregroundStyle(item.tint)
                        }
                    } else {
                        if !workers.isEmpty {
                            Divider()
                            VStack(spacing: tall ? 8 : 2) {
                                ForEach(workers.indices, id: \.self) { i in
                                    WorkerRow(worker: workers[i], showModel: tall).lineLimit(2)
                                }
                            }
                            if tall { Divider() }
                        }
                        HStack(spacing: 6) {
                            if question {
                                Label(item.progressTitle, systemImage: "questionmark.bubble")
                            } else if !item.workers.isEmpty {
                                Text(workerCount).foregroundStyle(Color.porcelain.opacity(0.72))
                            }
                            Spacer(minLength: 0)
                            Text(item.group == .needsYou ? "Review" : "Open task")
                            Image(systemName: "chevron.right").font(.caption.bold())
                        }
                        .font(.subheadline.weight(.semibold)).foregroundStyle(item.tint)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(.rect)
            }
            .buttonStyle(.plain).accessibilityHint("Review in Activity")
            .accessibilityIdentifier("homeWork-\(item.id)")
            if decision { WorkAnswers(item: item, ref: ref) }
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 20)
    }

    private var workerCount: String {
        item.workers.count == 1 ? "1 worker" : "\(item.workers.count) workers"
    }
}

struct OtherActivity: View {
    @EnvironmentObject private var remote: Remote
    let feed: WorkFeed
    let featured: String?
    let headerInset: CGFloat
    let review: (WorkRef) -> Void
    let open: () -> Void

    var body: some View {
        VStack(spacing: 8) {
            Button(action: open) {
                HStack {
                    Text("Other activity").font(.title3.bold())
                    Spacer()
                    Image(systemName: "arrow.up.right").foregroundStyle(Color.lilac)
                }
                .frame(minHeight: 44).contentShape(.rect)
            }
            .buttonStyle(.plain).accessibilityIdentifier("otherActivity")
            .padding(.trailing, headerInset)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(WorkItem.Group.allCases, id: \.self) { group in
                        if group != .idle, let items = remote.workGroups[group], items.contains(where: { $0.id != featured }) {
                            Text(group.rawValue).font(.subheadline.weight(.semibold))
                                .foregroundStyle(.secondary).padding(.top, 6)
                            ForEach(items) { item in
                                if item.id != featured {
                                    Button { review(item.ref(on: feed.machine)) } label: {
                                        ActivityCard(item: item, machine: remote.computer ?? "Mac", compact: true)
                                    }
                                    .buttonStyle(.plain).accessibilityIdentifier("other-\(item.id)")
                                }
                            }
                        }
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .padding(.horizontal, 26).padding(.vertical, 10)
        .frame(maxWidth: .infinity)
        .privacySensitive()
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
                            .background(Color.porcelain.opacity(0.055), in: .rect(cornerRadius: 18))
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
            .background(Color.porcelain.opacity(0.06), in: .rect(cornerRadius: 18))
            .contentShape(.rect)
        }
        .buttonStyle(.plain).accessibilityLabel(phrase).accessibilityHint("Run on your Mac")
    }
}
