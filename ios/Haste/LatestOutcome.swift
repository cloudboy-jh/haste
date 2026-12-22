import SwiftUI

struct LatestOutcome: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var collapsed = false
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
            case .remote: break
            }
        }
        switch remote.status {
        case "discover": return "Discover"
        case "pending": return isDictation ? "Dictation" : "Request"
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

    var body: some View {
        VStack(spacing: 0) {
            Rectangle().fill(.linearGradient(colors: [.mercury.opacity(0.65), .white.opacity(0.14)],
                                             startPoint: .top, endPoint: .bottom))
                .frame(width: 1, height: 14)
            VStack(alignment: .leading, spacing: 4) {
                header
                if hasDetails && !collapsed {
                    ScrollView {
                        contents
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 6).padding(.bottom, 6)
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .frame(height: min(contentHeight ?? readingHeight, readingHeight))
                    .transition(reduced ? .identity : .scale(scale: 0.97, anchor: .top).combined(with: .opacity))
                }
            }
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 12).padding(.top, 6).padding(.bottom, collapsed || !hasDetails ? 6 : 12)
            .glassEffect(.regular.tint(Color.indigo.opacity(0.055)), in: .rect(cornerRadius: 28))
            .overlay(RoundedRectangle(cornerRadius: 28).strokeBorder(
                .linearGradient(colors: [.white.opacity(0.22), .mercury.opacity(0.32), .clear],
                                startPoint: .topLeading, endPoint: .bottomTrailing)))
            .animation(reduced ? nil : .smooth(duration: 0.24), value: remote.status)
            .animation(reduced ? nil : .smooth(duration: 0.22), value: collapsed)
            .onChange(of: remote.busy) { _, busy in
                if busy {
                    collapsed = false
                    copied = false
                    contentHeight = nil
                }
            }
        }
        .privacySensitive()
    }

    private var header: some View {
        HStack(spacing: 0) {
            if !title.isEmpty {
                if remote.busy { ProgressView().controlSize(.small).padding(.trailing, 9) }
                else if remote.status != "answer" {
                    Image(systemName: section?.symbol ?? (remote.status == "discover" ? "sparkles" : "exclamationmark.circle"))
                        .foregroundStyle(remote.status == "blocked" || remote.status == "unknown" ? .orange : Color.mercury)
                        .padding(.trailing, 8).accessibilityHidden(true)
                }
                Text(title).font(.subheadline.weight(.semibold)).lineLimit(collapsed ? 1 : 2)
                    .accessibilityIdentifier(remote.status == "answer" ? "request" : "status")
            } else if remote.card?.type == "media", remote.card?.target == nil {
                Label("Now playing", systemImage: "music.note").font(.headline)
            } else {
                receipt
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
                if expandable {
                    Button { collapsed.toggle() } label: {
                        Image(systemName: collapsed ? "chevron.down" : "chevron.up").frame(width: 44, height: 44).contentShape(.circle)
                    }
                    .accessibilityLabel(collapsed ? "Expand" : "Collapse").accessibilityIdentifier("collapseResult")
                }
                Button(action: dismiss) {
                    Image(systemName: "xmark").frame(width: 44, height: 44).contentShape(.circle)
                }
                .accessibilityLabel("Dismiss result").accessibilityIdentifier("dismissResult")
            }
        }
        .padding(.leading, 6).font(.subheadline.weight(.medium)).buttonStyle(.plain)
        .foregroundStyle(.secondary).frame(minHeight: 44)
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
        HStack(spacing: 10) {
            if let app = targetApp {
                AppIcon(app: app, size: 38)
            } else if remote.status == "verified" {
                Image(systemName: isDictation ? "text.badge.plus" : remote.card?.type == "browser" ? "plus.rectangle" : "checkmark.circle.fill")
                    .foregroundStyle(.mint).accessibilityHidden(true)
            }
            Text(remote.result ?? "").font(.headline).foregroundStyle(Color.porcelain)
                .fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("result")
        }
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
                let muted = card.muted == true
                commandButton(muted ? "Unmute" : "Mute", symbol: muted ? "speaker.wave.2" : "speaker.slash",
                              command: muted ? "Unmute speakers" : "Mute speakers", run: runCommand)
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
        let headings = grouped ? groups.reduce(into: [String]()) { if $0.last != $1 { $0.append($1) } } : ["Try asking"]
        let columns = wide && !typeSize.isAccessibilitySize ? 2 : 1
        return VStack(alignment: .leading, spacing: 14) {
            ForEach(headings, id: \.self) { heading in
                VStack(alignment: .leading, spacing: 7) {
                    Text(heading).font(.footnote.weight(.semibold)).foregroundStyle(Color.mercury)
                        .accessibilityAddTraits(.isHeader)
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: columns), spacing: 7) {
                        ForEach(phrases.indices, id: \.self) { index in
                            if !grouped || groups[index] == heading {
                                let phrase = phrases[index]
                                Button { runCommand(phrase) } label: {
                                    HStack {
                                        Text(phrase).font(.subheadline.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                                        Spacer(minLength: 2)
                                        Image(systemName: "arrow.up.right").font(.caption.weight(.semibold)).foregroundStyle(Color.mercury)
                                            .accessibilityHidden(true)
                                    }
                                    .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 48)
                                    .inventoryTile().contentShape(.rect(cornerRadius: 18))
                                }
                                .buttonStyle(.plain).accessibilityLabel(phrase)
                                .accessibilityHint("Run on your Mac").accessibilityIdentifier("example-\(index)")
                            }
                        }
                    }
                }
            }
        }
    }
}
