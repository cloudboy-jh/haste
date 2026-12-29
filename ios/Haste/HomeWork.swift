import SwiftUI

struct WorkHistory: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var expanded: WorkRef?
    let review: (WorkRef) -> Void

    var body: some View {
        if remote.connected, remote.activityAccess == true, let feed = remote.feed {
            let results = feed.recentResults
            if results.isEmpty {
                empty
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        Text("Recent results on \(remote.hostName)")
                            .font(.subheadline.weight(.medium)).foregroundStyle(.secondary)
                            .padding(.bottom, 10)
                        ForEach(results) { item in
                            let ref = feed.ref(item)
                            let target = feed.reviewTarget(for: item)
                            let open = target == nil && expanded == ref
                            Button {
                                if let target { review(target) }
                                else { expanded = open ? nil : ref }
                            } label: {
                                row(item, inActivity: target != nil, open: open)
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint(target != nil ? "Review in Activity" : open ? "Hide result details" : "Show result details")
                            .accessibilityIdentifier("history-\(item.id)")
                            if open { details(item) }
                            Divider().padding(.leading, 46)
                        }
                        if feed.history == nil {
                            Text("This \(remote.hostKind) shares only visible results. Update Haste on your \(remote.hostKind) to see cleared results here.")
                                .font(.footnote).foregroundStyle(.secondary).padding(.top, 16)
                        }
                    }
                    .frame(maxWidth: 610).padding(16)
                }
                .scrollBounceBehavior(.basedOnSize)
                .privacySensitive()
            }
        } else if remote.connected, remote.activityAccess == true, remote.feedError == nil {
            ProgressView("Checking History…")
        } else {
            empty
        }
    }

    private func row(_ item: WorkItem, inActivity: Bool, open: Bool) -> some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 5)) : AnyLayout(HStackLayout(spacing: 10))
        return HStack(spacing: 12) {
            SessionIcon(item: item, size: 34)
            VStack(alignment: .leading, spacing: 6) {
                Text(item.title).font(.headline).lineLimit(typeSize.isAccessibilitySize ? nil : 2)
                layout {
                    WorkState(state: item.state)
                    Text(item.identity).font(.subheadline).foregroundStyle(.secondary)
                    WorkTime(item: item).font(.footnote).foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Image(systemName: inActivity ? "chevron.right" : open ? "chevron.up" : "chevron.down")
                .font(.caption.bold()).foregroundStyle(.secondary).accessibilityHidden(true)
        }
        .multilineTextAlignment(.leading)
        .padding(.vertical, 15).contentShape(.rect)
    }

    private func details(_ item: WorkItem) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if !item.detail.isEmpty { Text(verbatim: item.detail).font(.body.weight(.medium)) }
            if let evidence = item.evidence {
                if evidence.hasFiles {
                    WorkFiles(evidence: evidence)
                } else if let changes = evidence.changes {
                    ChangeCounts(changes: changes)
                }
            }
            if let tests = item.testOutcome { Text(tests) }
            if let steps = item.evidence?.steps, steps.count > 1 {
                Text(steps.joined(separator: " → ")).foregroundStyle(.secondary)
            }
            if item.updated_ms != 0 {
                let date = Date(timeIntervalSince1970: Double(item.updated_ms) / 1000)
                Text(date.formatted(date: .abbreviated, time: .shortened)).foregroundStyle(.secondary)
            }
        }
        .font(.subheadline).padding(.leading, typeSize.isAccessibilitySize ? 0 : 46).padding(.bottom, 16)
    }

    private var empty: some View {
        ContentUnavailableView("No recent work", systemImage: "clock.arrow.circlepath", description: Text(emptyMessage))
    }

    private var emptyMessage: String {
        if !remote.connected { return "Reconnect to see recently finished work." }
        if let error = remote.feedError { return error }
        if remote.activityAccess != true { return remote.activityHelp }
        if remote.feed?.history == nil { return "Update Haste on your \(remote.hostKind) to see results after you clear Activity." }
        return remote.isPC ? "Finished tasks appear here while your PC keeps them." :
            "Finished tasks appear here while your Mac keeps them. Dictation stays private."
    }
}

struct DiscoverCommands: View {
    @EnvironmentObject private var remote: Remote
    let runCommand: (String) -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                let commands = remote.pcControls.suggestions
                if remote.isPC && commands.isEmpty {
                    if remote.connected { Notice(message: PCControls.help) }
                } else {
                    Text("Tap to run on your \(remote.hostKind)").font(.headline)
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 248), spacing: 10)], spacing: 10) {
                        if remote.isPC {
                            ForEach(commands, id: \.self) { example($0.command, icon: $0.symbol) }
                        } else {
                            example("Can you hear me?", icon: "mic")
                            example("Who are you?", icon: "bubble.left")
                            if remote.expanded {
                                example("What’s running?", icon: "macwindow")
                                example("How many displays?", icon: "display")
                                example("What’s playing?", icon: "music.note")
                            }
                            if remote.canOpenBraveTab { example(braveCommand, icon: "plus.rectangle.on.rectangle") }
                        }
                    }
                    if !remote.isPC {
                        Button("What can you do?", systemImage: "sparkles") { runCommand("What can you do?") }
                            .buttonStyle(.glass).controlSize(.large).foregroundStyle(Color.lilac)
                            .accessibilityHint("Ask your Mac for all available examples")
                            .accessibilityIdentifier("shortcut-discover")
                    }
                }
            }
            .disabled(!remote.connected || remote.busy)
            .frame(maxWidth: 610, alignment: .leading).padding(16)
            if !remote.connected { Notice(message: "Reconnect to your \(remote.hostKind) to try these examples.") }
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
        .buttonStyle(.plain).accessibilityLabel(phrase).accessibilityHint("Run on your \(remote.hostKind)")
    }
}
