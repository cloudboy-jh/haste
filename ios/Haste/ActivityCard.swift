import SwiftUI

extension WorkItem {
    var tint: Color {
        if state == "failed" || (evidence?.failed ?? 0) > 0 { return .workFailed }
        switch state {
        case "waiting": return .lilac
        case "finished": return .workFinished
        case "working": return .workRunning
        default: return .secondary
        }
    }

    var testOutcome: String? {
        guard let passed = evidence?.passed, let failed = evidence?.failed else { return nil }
        if failed > 0 { return "\(failed) \(failed == 1 ? "test" : "tests") failed" }
        return "\(passed) \(passed == 1 ? "test" : "tests") passed"
    }

    var origin: String { project ?? source }

    var progressTitle: String {
        switch state {
        case "waiting":
            if isPlan { return "Plan ready" }
            if isChoice && operation == .answer { return "Choose an option" }
            if source == "Haste" && operation == .answer { return "Needs permission" }
            return operation == .answer ? "Needs an answer" : "Needs review"
        case "finished", "failed": return testOutcome ?? step
        default: return step
        }
    }

    private var step: String {
        detail.split(separator: "\n", maxSplits: 1).first.map(String.init) ?? state.capitalized
    }

    var projectLabel: String? {
        if let pr = evidence?.pullRequest { return "\(project ?? pr.pathComponents[2]) #\(pr.lastPathComponent)" }
        return project
    }
}

struct HarnessTile: View {
    let name: String
    let size: CGFloat

    init(item: WorkItem, size: CGFloat = 38) {
        self.init(name: item.harness, size: size)
    }

    init(name: String, size: CGFloat) {
        self.name = name
        self.size = size
    }

    private var color: Color {
        switch name {
        case "OMP": .purple
        case "Claude Code": .orange
        case "OpenCode": .gray
        case "Codex": .cyan
        default: .secondary
        }
    }

    var body: some View {
        let tile = RoundedRectangle(cornerRadius: size * 0.28, style: .continuous)
        ZStack {
            tile.fill(Color(white: 0.11))
            tile.fill(.linearGradient(colors: [color.opacity(0.42), color.opacity(0.08)], startPoint: .topLeading, endPoint: .bottomTrailing))
            tile.strokeBorder(.white.opacity(0.15), lineWidth: 0.75)
            switch name {
            case "OMP":
                Path { p in
                    p.addRect(CGRect(x: 0.21, y: 0.22, width: 0.58, height: 0.115))
                    p.addRect(CGRect(x: 0.33, y: 0.33, width: 0.115, height: 0.45))
                    p.addRect(CGRect(x: 0.59, y: 0.33, width: 0.115, height: 0.45))
                }
                .applying(.init(scaleX: size, y: size))
                .fill(.linearGradient(colors: [.pink, .lilac, .cyan], startPoint: .topLeading, endPoint: .bottomTrailing))
            case "Claude Code":
                Path { p in
                    for i in 0..<12 {
                        let a = Double(i) * .pi / 6 + 0.18
                        p.move(to: CGPoint(x: size / 2, y: size / 2))
                        p.addLine(to: CGPoint(x: size * (0.5 + cos(a) * 0.31), y: size * (0.5 + sin(a) * 0.31)))
                    }
                }.stroke(Color(red: 1, green: 0.7, blue: 0.49), style: StrokeStyle(lineWidth: 0.069 * size, lineCap: .round))
            case "OpenCode":
                Rectangle().strokeBorder(.white, lineWidth: size * 0.105)
                    .frame(width: size * 0.46, height: size * 0.56)
                    .background(Color.white.opacity(0.33).padding(.top, size * 0.21))
            case "Haste": Image("Hare").resizable().scaledToFit()
            case "Codex": Image(systemName: "chevron.left.forwardslash.chevron.right").foregroundStyle(.cyan)
            case "Pi": Text("π").font(.system(size: size * 0.72, weight: .bold, design: .rounded))
            default: Image(systemName: "cpu")
            }
        }
        .font(.system(size: size * 0.49, weight: .semibold))
        .foregroundStyle(.white)
        .frame(width: size, height: size).accessibilityHidden(true)
    }
}

struct WorkByline: View {
    let item: WorkItem
    let machine: String
    var size: CGFloat = 26
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 5)) : AnyLayout(HStackLayout(spacing: 8))
        layout {
            HStack(spacing: 6) {
                SessionIcon(item: item, size: size)
                let name = item.isApp ? item.origin : item.harness == "Terminal" ? item.identity : item.harness.isEmpty ? item.source : item.harness
                let agent = Text(name).font(.callout.weight(.semibold))
                if let model = item.model {
                    Text("\(agent)\(Text("  ·  \(model)").foregroundStyle(.secondary))")
                } else {
                    agent
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(machine).foregroundStyle(.secondary)
        }
        .font(size < 26 ? .caption : .footnote)
        .lineLimit(typeSize.isAccessibilitySize ? nil : 1).minimumScaleFactor(0.82)
    }
}

struct WorkerRow: View {
    let worker: WorkItem.Worker
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout(spacing: 12))
        layout {
            HarnessTile(name: worker.harness ?? "", size: 32)
            VStack(alignment: .leading, spacing: 2) {
                Text(worker.name).font(.callout.weight(.semibold))
                let identity = [worker.harness, worker.model].compactMap { $0 }.joined(separator: " · ")
                if !identity.isEmpty { Text(identity).font(.footnote).foregroundStyle(.secondary) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            WorkState(state: worker.state)
        }
        .frame(minHeight: 54)
        .accessibilityElement(children: .combine)
    }
}

struct ChangeCounts: View {
    let changes: WorkEvidence.Changes
    var showFiles = true

    var body: some View {
        HStack(spacing: 6) {
            if showFiles { Text("\(changes.files) \(changes.files == 1 ? "file" : "files")") }
            Text("+\(changes.added)").foregroundStyle(Color.workFinished).fontWeight(.semibold)
            Text("−\(changes.removed)").foregroundStyle(Color.workRemoved).fontWeight(.semibold)
        }
        .monospacedDigit()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(changes.files) \(changes.files == 1 ? "file" : "files"), \(changes.added) additions, \(changes.removed) deletions")
    }
}

struct ActivityRow: View {
    let item: WorkItem
    let machine: String
    let compact: Bool
    let selected: Bool
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        HStack(spacing: 12) {
            if item.harness == "Terminal" && item.source != "Compi" {
                Image(systemName: "terminal.fill").font(.title).frame(width: 36, height: 36).accessibilityHidden(true)
            } else {
                SessionIcon(item: item, size: 36)
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(item.title).font(.headline)
                    Spacer(minLength: 0)
                    WorkTime(item: item).font(.footnote).foregroundStyle(.secondary).fixedSize()
                }
                let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4)) : AnyLayout(HStackLayout(spacing: 6))
                layout {
                    HStack(spacing: 5) {
                        WorkState(state: item.state).labelStyle(.iconOnly)
                        Text(item.progressTitle)
                            .foregroundStyle(item.state == "waiting" || item.state == "failed" ? item.tint : Color.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if let changes = item.evidence?.changes {
                        ChangeCounts(changes: changes, showFiles: false).font(.footnote).layoutPriority(1)
                    }
                    Text(machine).font(.caption).truncationMode(.middle)
                        .frame(maxWidth: typeSize.isAccessibilitySize ? nil : 93, alignment: .trailing)
                }
                .font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .lineLimit(typeSize.isAccessibilitySize ? nil : 1)
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 12).padding(.vertical, compact ? 11 : 14)
        .frame(maxWidth: .infinity, minHeight: compact ? 69 : 76, alignment: .leading)
        .background {
            if selected {
                shape.fill(Color.mercury.opacity(0.13))
                shape.strokeBorder(Color.lilac.opacity(0.42), lineWidth: 0.8)
            }
        }
        .contentShape(shape).accessibilityElement(children: .combine)
    }
}
