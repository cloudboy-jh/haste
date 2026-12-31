import SwiftUI

struct CopyResult: View {
    let text: String
    let dictation: Bool
    var expanded = false
    @State private var copied = false

    var body: some View {
        Button(copied ? "Copied" : expanded ? "Copy answer" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc") {
            UIPasteboard.general.setItems([["public.utf8-plain-text": text]], options: [.localOnly: true])
            copied = true
        }
        .frame(minHeight: 44)
        .accessibilityLabel(copied ? "Copied" : dictation ? "Copy dictation" : "Copy answer")
        .accessibilityIdentifier(dictation ? "copyDictation" : "copyAnswer")
        .task(id: copied) {
            guard copied else { return }
            do { try await Task.sleep(for: .seconds(2)) } catch { return }
            copied = false
        }
    }
}

extension Remote {
    // A result can arrive before the next Activity snapshot. Never infer its
    // task from the title, feed position, or another device's pending work.
    var homeCommand: (item: WorkItem, ref: WorkRef)? {
        if case .dictation = requestTarget { return nil }
        guard connected, activityAccess == true, let lastCommandID, let feed,
              let item = feed.items.first(where: { $0.id == lastCommandID && $0.source == "Haste" }),
              commandBusy || item.group == .finished else { return nil }
        return (item, feed.ref(item))
    }
}

struct LatestOutcome: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("showLiveWords") private var showLiveWords = true
    @Environment(\.scenePhase) private var scenePhase
    @State private var collapsed = false
    @State private var choice: Int?
    @State private var stopping: WorkRef?
    @State private var decision: WorkRef?
    @AccessibilityFocusState private var focused: Bool
    let request: String
    let wide: Bool
    let compact: Bool
    let runCommand: (String) -> Void
    let edit: () -> Void
    let dismiss: () -> Void
    let review: (WorkRef) -> Void

    private var isDictation: Bool {
        if case .dictation = remote.requestTarget { return true }
        return false
    }

    private var section: RemoteSection? {
        switch remote.card?.type {
        case "apps": .apps
        case "displays": .displays
        case "tasks": .tasks
        default: nil
        }
    }

    private var inventoryTitle: String? {
        guard let section, let snapshot = remote.snapshot else { return nil }
        let prefix = snapshot.truncated ? "≥" : ""
        switch section {
        case .apps: return "Running apps · \(prefix)\(snapshot.appCount)"
        case .displays: return "Displays · \(prefix)\(snapshot.displays.count)"
        case .tasks: return "Tasks · \(prefix)\(snapshot.tasks.count)"
        }
    }

    private var expandable: Bool {
        section != nil || remote.status == "discover" || remote.status == "answer" || remote.card?.type == "media"
    }

    private var targetedPlayback: Bool {
        remote.card?.type == "media" && targetApp?.playerName != nil
    }

    var body: some View {
        let command = remote.homeCommand
        let pendingDecision = command?.item.state == "waiting" ? command?.ref : nil
        let detailed = command.map { $0.item.group != .finished || !$0.item.simpleResult } ?? false
        VStack(alignment: .leading, spacing: compact ? 12 : 16) {
            heading(command?.item)
            if let command, detailed {
                WorkDetail(item: command.item, machine: remote.hostName,
                           ref: pendingDecision == nil ? command.ref : decision ?? command.ref,
                           locked: false, compact: compact, select: { decision = $0 }, surface: .home,
                           stop: { stopping = command.ref }, newTask: dismiss, runCommand: runCommand, choice: $choice)
                if command.item.group == .finished, let result = remote.result,
                   result != command.item.title && result != command.item.detail {
                    resultText(result)
                }
            } else {
                receipt(command?.item)
            }
            Divider()
            footer(command?.ref)
        }
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.top, compact ? 4 : 12)
        .privacySensitive()
        .accessibilityAction(.escape, dismiss)
        .modifier(StopConfirmation(ref: command?.ref, locked: false, stopping: $stopping))
        .animation(reduced ? nil : .smooth(duration: 0.22), value: remote.status)
        .onChange(of: pendingDecision, initial: true) { old, new in
            // Revision changes to a visible decision require "Review update".
            if decision == nil || old?.machine != new?.machine || old?.id != new?.id { decision = new }
        }
        .onChange(of: remote.commandBusy, initial: true) { _, busy in
            if busy {
                collapsed = false
                choice = nil
            }
        }
        .onAppear { focused = true }
    }

    private func heading(_ item: WorkItem?) -> some View {
        let title = isDictation ? "Dictation" : inventoryTitle ?? (remote.status == "discover" ? "Discover" :
            targetedPlayback ? targetApp?.name ?? request : item?.title ?? request)
        return HStack(alignment: .top, spacing: 10) {
            Group {
                if let app = targetApp {
                    AppIcon(app: app, size: 32)
                } else if let item {
                    SessionIcon(item: item, size: 32)
                } else if isDictation {
                    Image(systemName: "text.badge.plus").font(.title2).foregroundStyle(Color.lilac)
                } else if let section {
                    Image(systemName: section.symbol).font(.title2).foregroundStyle(Color.lilac)
                } else {
                    Image("Hare").resizable().scaledToFit().frame(width: 36, height: 32)
                }
            }
            .frame(height: 44).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: title)
                    .font(wide ? .title.bold() : .title2.bold())
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(minHeight: 44, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityFocused($focused)
                    .accessibilityIdentifier(remote.status == "discover" ? "status" : title == request && !isDictation ? "request" : "taskTitle")
                if let item {
                    let byline = [item.project, item.harness == "Haste" ? nil : item.harness, item.model]
                        .compactMap { $0 }.joined(separator: " · ")
                    if !byline.isEmpty {
                        Text(verbatim: byline).font(.subheadline).foregroundStyle(.secondary)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: dismiss) {
                Image(systemName: "xmark").font(.headline).frame(width: 44, height: 44).contentShape(.circle)
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .accessibilityLabel(remote.commandBusy ? "Close task" : "Close result")
            .accessibilityHint(remote.commandBusy ? "Return Home without stopping this task" : "Return to the microphone")
            .accessibilityIdentifier("dismissResult")
        }
    }

    private func footer(_ ref: WorkRef?) -> some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            if let ref {
                Button { review(ref) } label: {
                    Label("View in Activity", systemImage: "arrow.up.right").frame(minHeight: 44).contentShape(.rect)
                }
                .accessibilityIdentifier("viewInActivity")
            }
            if !typeSize.isAccessibilitySize { Spacer(minLength: 0) }
            Button(action: dismiss) {
                Label("New task", systemImage: "plus").frame(minHeight: 44).contentShape(.rect)
            }
            .accessibilityIdentifier("newTask")
        }
        .buttonStyle(.plain).font(.callout.weight(.medium)).foregroundStyle(Color.lilac)
    }

    private var targetApp: MacSnapshot.App? {
        guard remote.connected, remote.expanded, remote.snapshotError == nil, let card = remote.card else { return nil }
        return remote.snapshot?.apps.first { app in
            if card.type == "browser" { return ["brave", "brave browser"].contains(app.groupID) }
            guard let name = card.target else { return false }
            return (app.playerName ?? app.name).caseInsensitiveCompare(name) == .orderedSame
                || app.name.caseInsensitiveCompare(name) == .orderedSame
        }
    }

    @ViewBuilder private func receipt(_ item: WorkItem?) -> some View {
        if remote.commandBusy {
            if remote.status == "approval" {
                Label("Approval needed", systemImage: "hand.raised.fill")
                    .foregroundStyle(Color.lilac).accessibilityIdentifier("status")
                Text(approvalHelp).accessibilityIdentifier("workUnavailable")
            } else {
                HStack(spacing: 8) {
                    MercuryMorph(size: 20).accessibilityHidden(true)
                    Text(remote.result ?? "Waiting for your \(remote.hostKind)…").accessibilityIdentifier("status")
                }
                .foregroundStyle(Color.workRunning)
            }
        } else {
            if remote.status == "unknown" || remote.status == "blocked" || item?.state == "cancelled" {
                if item?.state == "cancelled" {
                    WorkState(state: "cancelled")
                } else {
                    Label(remote.status == "unknown" ? "Check your \(remote.hostKind)" : "Blocked", systemImage: "exclamationmark.circle")
                        .foregroundStyle(Color.workFailed).accessibilityIdentifier("status")
                }
                if let result = remote.result ?? item?.detail { resultText(result) }
                if remote.status == "blocked", !isDictation, item?.state != "cancelled" {
                    Button("Edit task", systemImage: "pencil", action: edit)
                        .buttonStyle(TaskButtonStyle()).accessibilityIdentifier("editRequest")
                }
            } else if isDictation {
                if let result = remote.result { resultText(result) }
                if remote.status == "verified", showLiveWords, scenePhase == .active {
                    Text(verbatim: request).font(.body).textSelection(.enabled)
                        .accessibilityIdentifier("insertedText")
                    CopyResult(text: request, dictation: true).foregroundStyle(Color.lilac)
                }
            } else {
                if !expandable || targetedPlayback {
                    if let result = remote.result, result != item?.title {
                        resultText(result)
                    } else if let item {
                        WorkState(state: item.state)
                        if !item.detail.isEmpty, item.detail != item.title { resultText(item.detail) }
                    }
                }
                let expanded = targetedPlayback ? collapsed : !collapsed
                if targetedPlayback && !expanded, let player = targetApp?.playerName {
                    PlaybackReceipt(player: player, runCommand: runCommand)
                } else if !expandable || expanded {
                    contents
                }
                if expandable {
                    HStack(spacing: 12) {
                        if remote.status == "answer", let result = remote.result {
                            CopyResult(text: result, dictation: false).foregroundStyle(Color.lilac)
                        }
                        Spacer(minLength: 0)
                        Button(expanded ? "Collapse" : "Expand", systemImage: expanded ? "chevron.up" : "chevron.down") {
                            withAnimation(reduced ? nil : .smooth(duration: 0.24)) { collapsed.toggle() }
                        }
                        .frame(minHeight: 44).accessibilityIdentifier("collapseResult")
                    }
                    .font(.subheadline.weight(.medium)).buttonStyle(.plain).foregroundStyle(Color.lilac)
                }
            }
        }
    }

    private var approvalHelp: String {
        if remote.isPC { return "Review this request on your PC." }
        if !remote.connected { return "Reconnect to check the request, or continue on your Mac." }
        if remote.activityAccess == nil { return "Continue on your Mac. Update Haste on your Mac to review requests here." }
        if remote.activityAccess != true || !remote.direct {
            return "Review on your Mac. To respond here, allow View Activity and Direct work in Haste → Settings → Devices → Advanced access on your Mac."
        }
        if remote.reviewPlans == false {
            return "Review on your Mac. To review plans here, turn on Review plans in Haste → Settings → Devices on your Mac."
        }
        return "Check the request on your Mac. You can respond here once your Mac shares it."
    }

    private func resultText(_ result: String) -> some View {
        Text(verbatim: result).font(.body).lineSpacing(3).textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("result")
    }

    @ViewBuilder private var contents: some View {
        if let section {
            if let snapshot = remote.snapshot {
                InventoryCard(section: section, snapshot: snapshot, wide: wide, runCommand: runCommand)
            } else {
                Text(remote.snapshotError ?? "Checking Mac…").foregroundStyle(.secondary)
            }
        } else if remote.card?.type == "media" {
            players
        } else if let card = remote.card {
            actions(card)
        } else if let discover = remote.discover {
            examples(discover)
        } else if remote.status == "answer", let result = remote.result {
            VStack(alignment: .leading, spacing: 14) {
                Text(result).font(.body).lineSpacing(4).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("result")
                if !remote.webReply {
                    commandButton("Tell me more", symbol: "arrow.turn.down.right", command: "Tell me more", run: runCommand)
                        .buttonStyle(.glass).controlSize(.large).font(.subheadline.weight(.medium))
                }
            }
        }
    }

    @ViewBuilder private var players: some View {
        let names = Set(remote.snapshot?.apps.compactMap(\.playerName) ?? [])
        let visible = ["Spotify", "Apple Music"].filter { name in
            names.contains(name) && (remote.card?.target == nil || name.lowercased() == remote.card?.target?.lowercased())
        }
        if visible.isEmpty {
            Text(remote.snapshotError ?? "Open Spotify or Music on your Mac to see playback.")
                .font(.subheadline).foregroundStyle(.secondary)
        } else {
            let layout = wide && !typeSize.isAccessibilitySize ? AnyLayout(HStackLayout(alignment: .top, spacing: 12))
                : AnyLayout(VStackLayout(spacing: 14))
            layout {
                ForEach(visible, id: \.self) { player in
                    MediaCard(player: player, runCommand: runCommand)
                        .padding(12).inventoryTile()
                }
            }
        }
    }

    @ViewBuilder private func actions(_ card: ResultCard) -> some View {
        Group {
            switch card.type {
            case "speakers":
                Button("Mac volume", systemImage: "speaker.wave.2.fill", action: remote.openSpeakers)
                    .accessibilityIdentifier("result-speakers")
            case "browser" where remote.canOpenBraveTab:
                commandButton("Another tab", symbol: "plus", command: braveCommand, run: runCommand)
            case "app", "window":
                if let app = targetApp, let snapshot = remote.snapshot,
                   let group = snapshot.appGroups.first(where: { $0.id == app.groupID }), group.instances == 1 {
                    AppActions(group: group, truncated: snapshot.truncated, runCommand: runCommand)
                } else if remote.apps, !remote.expanded, let name = card.target {
                    HStack {
                        commandButton("Show", symbol: "macwindow.on.rectangle", command: "Show \(name)", run: runCommand)
                        commandButton("Minimize", symbol: "minus.rectangle", command: "Minimize \(name)", run: runCommand)
                    }
                }
            default: EmptyView()
            }
        }
        .buttonStyle(.glass).controlSize(.large).font(.subheadline.weight(.medium))
    }

    private func examples(_ discover: Discovery) -> some View {
        let phrases = discover.phrases
        let groups = discover.groups
        let grouped = groups.count == phrases.count
        let paired = wide && !typeSize.isAccessibilitySize
        let columns = paired ? 2 : 1
        return Grid(alignment: .topLeading, horizontalSpacing: 12, verticalSpacing: paired ? 10 : 6) {
            ForEach(0..<((phrases.count + columns - 1) / columns), id: \.self) { row in
                GridRow {
                    let start = row * columns
                    let end = min(start + columns, phrases.count)
                    ForEach(start..<end, id: \.self) { index in
                        let group = grouped ? groups[index] : nil
                        VStack(alignment: .leading, spacing: 5) {
                            if paired, let group {
                                Text(group).font(.footnote.weight(.semibold)).foregroundStyle(Color.mercury)
                                    .accessibilityAddTraits(.isHeader)
                            }
                            example(phrases[index], index: index, caption: paired ? nil : group)
                        }
                        .gridCellColumns(end - start == 1 ? columns : 1)
                    }
                }
            }
        }
    }

    private func example(_ phrase: String, index: Int, caption: String?) -> some View {
        Button { runCommand(phrase) } label: {
            HStack {
                VStack(alignment: .leading, spacing: 1) {
                    if let caption {
                        Text(caption).font(.caption2.weight(.semibold)).foregroundStyle(Color.mercury)
                    }
                    Text(phrase).font(.subheadline.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 2)
                Image(systemName: "arrow.up.right").font(.caption.weight(.semibold)).foregroundStyle(Color.mercury)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 14).padding(.vertical, caption == nil ? 9 : 5).frame(minHeight: 44)
            .inventoryTile().contentShape(.rect(cornerRadius: 18))
        }
        .buttonStyle(.plain).accessibilityLabel(phrase)
        .accessibilityHint("Run on your Mac").accessibilityIdentifier("example-\(index)")
    }
}
