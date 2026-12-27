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

    var progressTitle: String {
        switch state {
        case "waiting": return operation == .answer ? "Needs an answer" : "Needs review"
        case "working": return detail.isEmpty ? "Working" : detail
        case "finished", "failed": return testOutcome ?? (detail.isEmpty ? state.capitalized : detail)
        default: return state.capitalized
        }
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
    enum Trailing { case machine, project, time }
    var trailing: Trailing = .machine
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 5)) : AnyLayout(HStackLayout(spacing: 8))
        layout {
            HStack(spacing: 6) {
                SessionIcon(item: item, size: size)
                let agent = Text(item.harness == "Terminal" ? item.identity : item.harness.isEmpty ? item.source : item.harness).fontWeight(.semibold)
                if let model = item.model {
                    Text("\(agent)\(Text("  ·  \(model)").foregroundStyle(.secondary))")
                } else {
                    agent
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Group {
                switch trailing {
                case .machine:
                    Label(machine, systemImage: "laptopcomputer")
                case .project:
                    if let project = item.projectLabel { Text(project) }
                case .time:
                    WorkTime(item: item)
                }
            }
            .foregroundStyle(.secondary)
        }
        .font(size < 26 ? .caption : .footnote)
        .lineLimit(typeSize.isAccessibilitySize ? nil : 1).minimumScaleFactor(0.82)
    }
}

struct WorkerRow: View {
    let worker: WorkItem.Worker
    var showModel = true

    var body: some View {
        HStack(spacing: 10) {
            HarnessTile(name: worker.harness ?? "", size: showModel ? 28 : 24)
            VStack(alignment: .leading, spacing: 3) {
                Text(worker.name).font(.subheadline.weight(.semibold))
                if showModel {
                    let identity = [worker.harness, worker.model].compactMap { $0 }.joined(separator: " · ")
                    if !identity.isEmpty { Text(identity).font(.footnote).foregroundStyle(.secondary) }
                }
            }
            Spacer(minLength: 0)
            WorkState(state: worker.state).labelStyle(.iconOnly).imageScale(.large)
        }
        .frame(minHeight: showModel ? 50 : 40)
        .accessibilityElement(children: .combine)
    }
}

struct ActivityCard: View {
    let item: WorkItem
    let machine: String
    let compact: Bool
    var selected = false
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 17, style: .continuous)
        VStack(alignment: .leading, spacing: 6) {
            WorkByline(item: item, machine: machine, size: 22, trailing: .time)
            Text(item.title).font(.headline).lineLimit(typeSize.isAccessibilitySize ? nil : 2)
            listStatus
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, compact ? 12 : 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            shape.fill(Color.workSurface)
            shape.strokeBorder(selected ? Color.lilac : Color.porcelain.opacity(0.14), lineWidth: selected ? 1.5 : 0.8)
        }
        .contentShape(shape).accessibilityElement(children: .combine)
    }

    private var listStatus: some View {
        HStack(spacing: 6) {
            WorkState(state: item.state).labelStyle(.iconOnly)
            Text(item.state == "working" ? item.testOutcome ?? item.progressTitle : item.progressTitle)
                .foregroundStyle(item.group == .needsYou ? item.tint : Color.porcelain.opacity(0.85))
                .lineLimit(typeSize.isAccessibilitySize ? nil : 2)
                .layoutPriority(1)
            Spacer(minLength: 0)
            if let project = item.projectLabel, !typeSize.isAccessibilitySize {
                Text(project).lineLimit(1).foregroundStyle(.secondary)
            }
        }
        .font(.footnote.weight(.medium))
    }
}
