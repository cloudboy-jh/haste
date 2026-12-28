import SwiftUI

struct WorkFiles: View {
    let evidence: WorkEvidence
    var initiallyExpanded = false
    @State private var expanded: Bool?

    var body: some View {
        let files = evidence.files ?? []
        VStack(alignment: .leading, spacing: 6) {
            Divider()
            DisclosureGroup(isExpanded: Binding(
                get: { expanded ?? initiallyExpanded }, set: { expanded = $0 }
            )) {
                VStack(alignment: .leading, spacing: 0) {
                    // Distinct paths can have the same display name. Preserve both,
                    // keeping source order within each kind of activity.
                    rows(files, edited: true)
                    rows(files, edited: false)
                    if evidence.more_files == true {
                        Text("Only some files are shown.").font(.footnote).foregroundStyle(.secondary)
                            .padding(.top, 6)
                    }
                }
            } label: {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        heading(files)
                        Spacer(minLength: 0)
                        totals
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        heading(files)
                        totals
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(.rect)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("workFiles")
            }
            .tint(.lilac)
        }
    }

    private func rows(_ files: [WorkEvidence.FileActivity], edited: Bool) -> some View {
        ForEach(files.indices, id: \.self) { index in
            if files[index].edited == edited { FileRow(file: files[index]) }
        }
    }

    @ViewBuilder private func heading(_ files: [WorkEvidence.FileActivity]) -> some View {
        let edited = files.count(where: \.edited)
        let read = files.count - edited
        Text("Files").font(.headline)
        Group {
            if evidence.more_files == true {
                if let changes = evidence.changes {
                    Text("\(changes.files) edited · \(files.count) shown")
                } else {
                    Text("\(files.count) shown")
                }
            } else if edited == 0 {
                Text("\(read) read")
            } else if read == 0 {
                Text("\(edited) edited")
            } else {
                Text("\(edited) edited · \(read) read")
            }
        }
        .font(.subheadline).foregroundStyle(.secondary)
    }

    @ViewBuilder private var totals: some View {
        if let changes = evidence.changes {
            LineCounts(added: changes.added, removed: changes.removed).font(.subheadline)
        }
    }
}

private struct FileRow: View {
    let file: WorkEvidence.FileActivity
    @ScaledMetric(relativeTo: .callout) private var iconSize = 20.0

    var body: some View {
        HStack(spacing: 10) {
            icon.resizable().scaledToFit().frame(width: iconSize, height: iconSize)
                .foregroundStyle(.secondary).accessibilityHidden(true)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    filename
                    Spacer(minLength: 0)
                    activity
                }
                VStack(alignment: .leading, spacing: 3) {
                    filename
                    activity
                }
            }
        }
        .padding(.vertical, 7).frame(maxWidth: .infinity, minHeight: 39, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private var filename: some View {
        Text(verbatim: file.name).font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private var activity: some View {
        Text(file.edited ? "Edited" : "Read").font(.footnote).foregroundStyle(.secondary)
        if let added = file.added, let removed = file.removed {
            LineCounts(added: added, removed: removed).font(.footnote)
        }
    }

    private var icon: Image {
        let name = file.name.lowercased()
        let suffix = name.lastIndex(of: ".").map { name[name.index(after: $0)...] } ?? ""
        switch suffix {
        case "rs": return mark("rust")
        case "swift": return mark("swift")
        case "ts", "mts", "cts": return mark("typescript")
        case "js", "mjs", "cjs": return mark("javascript")
        case "py", "pyi", "pyw": return mark("python")
        case "go": return mark("go")
        case "kt", "kts": return mark("kotlin")
        case "rb": return mark("ruby")
        case "java": return mark("java")
        case "html", "htm": return mark("html")
        case "css": return mark("css")
        case "jsx", "tsx": return mark("react")
        case "vue": return mark("vue")
        case "md", "mdx", "markdown": return mark("markdown")
        case "json", "jsonc", "jsonl": return mark("json")
        case "toml": return mark("toml")
        case "yaml", "yml": return mark("yaml")
        case "sh", "bash", "zsh", "fish": return mark("shell")
        case "png", "jpg", "jpeg", "gif", "webp", "svg", "heic", "ico", "tiff": return Image(systemName: "photo")
        case "ini", "cfg", "conf", "config", "plist", "xcconfig", "lock": return Image(systemName: "gearshape")
        case "c", "cpp", "cc", "cs", "h", "hpp", "m", "mm", "sql", "xml": return Image(systemName: "chevron.left.forwardslash.chevron.right")
        default:
            if name == "dockerfile" || name == "makefile" { return Image(systemName: "gearshape") }
            return Image(systemName: "doc")
        }
    }

    // Shared with the Mac as standalone PNGs, not asset catalog entries.
    private func mark(_ name: String) -> Image {
        guard let image = UIImage(named: "\(name).png") else { return Image(systemName: "doc") }
        return Image(uiImage: image).renderingMode(.original)
    }
}

private struct LineCounts: View {
    let added, removed: UInt32

    var body: some View {
        let plus = Text("+\(added)").foregroundStyle(Color.workFinished)
        let minus = Text("−\(removed)").foregroundStyle(Color.workRemoved)
        Text("\(plus)  \(minus)").fontWeight(.semibold).monospacedDigit()
            .accessibilityLabel("\(added) additions, \(removed) deletions")
    }
}
