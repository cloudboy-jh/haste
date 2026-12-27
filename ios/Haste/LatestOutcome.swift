import SwiftUI

struct LatestOutcome: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("showLiveWords") private var showLiveWords = true
    @Environment(\.scenePhase) private var scenePhase
    @State private var collapsed = false
    @State private var mediaDetail = false
    @State private var copied = false
    @State private var contentHeight: CGFloat?
    let request: String
    let wide: Bool
    let readingHeight: CGFloat
    let runCommand: (String) -> Void
    let edit: () -> Void
    let dismiss: () -> Void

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

    private var title: String {
        if let section, let snapshot = remote.snapshot {
            let prefix = snapshot.truncated ? "≥" : ""
            switch section {
            case .apps: return "Running apps · \(prefix)\(snapshot.appCount)"
            case .displays: return "Displays · \(prefix)\(snapshot.displays.count)"
            case .tasks: return "Tasks · \(prefix)\(snapshot.tasks.count)"
            }
        }
        switch remote.status {
        case "discover": return "Discover"
        case "pending": return isDictation ? "Dictation" : "Request"
        case "approval": return "Approval needed"
        case "blocked": return isDictation ? "Dictation blocked" : "Blocked"
        case "unknown": return "Check your Mac"
        case "answer": return request
        default: return ""
        }
    }

    private var expandable: Bool {
        section != nil || remote.status == "discover" || remote.status == "answer" || remote.card?.type == "media"
    }

    private var hasDetails: Bool {
        if isDictation { return !title.isEmpty }
        if remote.card?.type == "browser" { return remote.canOpenBraveTab }
        return expandable || !title.isEmpty || remote.card != nil
    }

    private var targetedPlayback: Bool {
        remote.card?.type == "media" && targetApp?.playerName != nil
    }

    private var showsContents: Bool { targetedPlayback ? mediaDetail : hasDetails && !collapsed }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Divider().padding(.horizontal, 6).padding(.bottom, 6)
            header
                .animation(nil, value: remote.status)
            if showsContents {
                ScrollView {
                    contents
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 6).padding(.bottom, 6)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                            withAnimation(reduced ? nil : .smooth(duration: 0.24)) { contentHeight = height }
                        }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: min(contentHeight ?? 44, readingHeight))
                .transition(.asymmetric(insertion: reduced ? .identity : .opacity, removal: .identity))
            }
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 14).padding(.top, 10).padding(.bottom, collapsed || !hasDetails ? 10 : 14)
        .clipped()
        .onChange(of: remote.busy) { _, busy in
            if busy {
                collapsed = false
                mediaDetail = false
                copied = false
                contentHeight = nil
            }
        }
        .privacySensitive()
    }

    @ViewBuilder private var header: some View {
        if title.isEmpty, !remote.busy, remote.card?.type != "media" || remote.card?.target != nil {
            receipt
                .overlay(alignment: .topTrailing) {
                    HStack(spacing: 0) {
                        if targetedPlayback { expandButton }
                        dismissButton
                    }
                    .font(.subheadline.weight(.medium)).buttonStyle(.plain).foregroundStyle(.secondary)
                }
        } else {
            detailHeader
        }
    }

    private var detailHeader: some View {
        HStack(spacing: 0) {
            if !title.isEmpty {
                if remote.status == "pending" {
                    MercuryMorph(size: 20).padding(.trailing, 8)
                } else if remote.status == "approval" {
                    Image(systemName: "hand.raised.fill")
                        .foregroundStyle(.orange).padding(.trailing, 8).accessibilityHidden(true)
                } else if remote.status != "answer" {
                    Image(systemName: section?.symbol ?? (remote.status == "discover" ? "sparkles" : "exclamationmark.circle"))
                        .foregroundStyle(remote.status == "blocked" || remote.status == "unknown" ? .orange : Color.mercury)
                        .padding(.trailing, 8).accessibilityHidden(true)
                }
                Text(title).font(.subheadline.weight(.semibold)).lineLimit(collapsed ? 1 : 2)
                    .accessibilityIdentifier(remote.status == "answer" ? "request" : "status")
            } else if remote.card?.type == "media" {
                Label("Now playing", systemImage: "music.note").font(.headline)
            }
            Spacer(minLength: 0)
            if !remote.busy {
                if remote.status == "blocked" && !isDictation {
                    Button("Edit", systemImage: "pencil", action: edit)
                        .frame(minHeight: 44).accessibilityIdentifier("editRequest")
                }
                if remote.status == "answer", let result = remote.result {
                    Button {
                        UIPasteboard.general.setItems([["public.utf8-plain-text": result]], options: [.localOnly: true])
                        copied = true
                    } label: {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc").frame(width: 44, height: 44).contentShape(.circle)
                    }
                    .accessibilityLabel(copied ? "Copied" : "Copy answer").accessibilityIdentifier("copyAnswer")
                }
                if expandable { expandButton }
                dismissButton
            }
        }
        .padding(.leading, 6).font(.subheadline.weight(.medium)).buttonStyle(.plain)
        .foregroundStyle(.secondary).frame(minHeight: 44)
    }

    private var expandButton: some View {
        Button {
            withAnimation(reduced ? nil : .smooth(duration: 0.24)) {
                if targetedPlayback { mediaDetail.toggle() } else { collapsed.toggle() }
            }
        } label: {
            Image(systemName: showsContents ? "chevron.up" : "chevron.down").frame(width: 44, height: 44).contentShape(.circle)
        }
        .accessibilityLabel(showsContents ? "Collapse" : "Expand").accessibilityIdentifier("collapseResult")
    }

    private var dismissButton: some View {
        Button(action: dismiss) {
            Image(systemName: "xmark").frame(width: 44, height: 44).contentShape(.circle)
        }
        .accessibilityLabel("Dismiss result").accessibilityIdentifier("dismissResult")
    }

    private var targetApp: MacSnapshot.App? {
        guard let card = remote.card else { return nil }
        return remote.snapshot?.apps.first { app in
            if card.type == "browser" { return ["brave", "brave browser"].contains(app.groupID) }
            guard let name = card.target else { return false }
            return (app.playerName ?? app.name).caseInsensitiveCompare(name) == .orderedSame
                || app.name.caseInsensitiveCompare(name) == .orderedSame
        }
    }

    private var receipt: some View {
        VStack(spacing: 8) {
            if let app = targetApp {
                AppIcon(app: app, size: 52)
            } else {
                Image(systemName: isDictation ? "text.badge.plus" : remote.card?.type == "browser" ? "plus.rectangle" : "checkmark.circle.fill")
                    .font(.title).foregroundStyle(Color.workFinished).frame(height: 48).accessibilityHidden(true)
            }
            if let result = remote.result {
                Text(result).font(isDictation ? .subheadline : .title3.weight(.semibold))
                    .foregroundStyle(isDictation ? Color.secondary : Color.porcelain)
                    .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("result")
            }
            if isDictation, remote.status == "verified", showLiveWords, scenePhase == .active {
                Text(verbatim: request).font(.headline).lineLimit(3).multilineTextAlignment(.center)
                    .accessibilityIdentifier("insertedText")
                Button(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc") {
                    UIPasteboard.general.setItems([["public.utf8-plain-text": request]], options: [.localOnly: true])
                    copied = true
                }
                .frame(minHeight: 44).tint(.lilac).accessibilityIdentifier("copyDictation")
            } else if targetedPlayback, !mediaDetail, let player = targetApp?.playerName {
                PlaybackReceipt(player: player, runCommand: runCommand)
            }
        }
        .padding(.horizontal, 10).padding(.bottom, 8)
        .frame(maxWidth: .infinity)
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
        } else if !title.isEmpty, let result = remote.result {
            VStack(alignment: .leading, spacing: 6) {
                Text(request).font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
                    .accessibilityIdentifier("request")
                Text(result).font(.body).accessibilityIdentifier("result")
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
