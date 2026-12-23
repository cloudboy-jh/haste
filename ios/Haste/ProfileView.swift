import SwiftUI

struct MacProfile: Codable {
    struct App: Codable {
        let name: String
        let tasks: UInt64
    }

    let days: UInt32
    let statistics: Bool
    let words, tasks, successes: UInt64
    let apps: [App]
    let vocabulary: [String]
    let vocabularyCount: Int

    // Round to seconds first, as on the Mac. Keep the estimate in Double so
    // even a full-width word count doesn't overflow when converted to seconds.
    fileprivate var timeSaved: String {
        let seconds = (Double(words) * (60.0 / 40.0 - 60.0 / 130.0)).rounded()
        if seconds < 60 { return "\(seconds.formatted(.number)) s" }
        return "\((seconds / 60).rounded().formatted(.number)) min"
    }
}

struct ProfileView: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.scenePhase) private var scenePhase

    private var canRead: Bool {
        remote.paired && remote.connected && remote.profileAccess == true
    }

    var body: some View {
        GeometryReader { proxy in
            // Duo presents a narrower sheet than the underlying workspace.
            let wide = proxy.size.width >= 620 && typeSize <= .xLarge
            let columns = wide ? AnyLayout(HStackLayout(alignment: .top, spacing: 16))
                               : AnyLayout(VStackLayout(spacing: 16))
            ScrollView {
                VStack(spacing: 16) {
                    if canRead, remote.profileError == nil, let profile = remote.profile {
                        columns {
                            activity(profile)
                            applications(profile.apps)
                        }
                        devices(columns)
                        vocabulary(profile)
                    } else {
                        columns {
                            status
                            devices(AnyLayout(VStackLayout(spacing: 16)))
                        }
                    }
                }
                .frame(maxWidth: 960)
                .padding(.horizontal, wide ? 24 : 18)
                .padding(.top, 12).padding(.bottom, 24)
                .frame(maxWidth: .infinity)
                .privacySensitive()
                .redacted(reason: scenePhase == .active ? [] : .privacy)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .background {
            ZStack {
                Color.obsidian
                RadialGradient(colors: [.mercury.opacity(0.14), .clear],
                               center: UnitPoint(x: 0.35, y: 0.05), startRadius: 0, endRadius: 420)
            }
            .ignoresSafeArea()
        }
        .preferredColorScheme(.dark)
        .foregroundStyle(Color.porcelain)
        .navigationTitle("Profile")
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(.hidden, for: .navigationBar)
        .toolbar {
            if canRead {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Refresh profile", systemImage: "arrow.clockwise") { remote.requestProfile() }
                        .disabled(remote.loadingProfile)
                        .accessibilityIdentifier("refreshProfile")
                }
            }
        }
        .onChange(of: canRead && scenePhase == .active, initial: true) { _, allowed in
            if allowed { remote.requestProfile() }
        }
        .onDisappear { remote.clearProfile() }
    }

    @ViewBuilder private var status: some View {
        if !remote.paired {
            card("No Mac paired", symbol: "laptopcomputer") {
                Text("Pair this iPhone with Haste on your Mac to see your profile.")
                    .accessibilityIdentifier("profileUnpaired")
            }
        } else if !remote.connected {
            card("Mac disconnected", symbol: "wifi.slash") {
                Text("Reconnect to your Mac to see your profile.")
                    .accessibilityIdentifier("profileDisconnected")
                Button("Reconnect") { remote.reconnect() }
                    .buttonStyle(.glass).controlSize(.large)
                    .accessibilityIdentifier("profileReconnect")
            }
        } else if remote.profileAccess == nil {
            card("Update Haste on your Mac", symbol: "arrow.down.circle") {
                Text("This version of Haste on your Mac doesn’t support Profile on iPhone.")
                    .accessibilityIdentifier("profileUnsupported")
            }
        } else if remote.profileAccess == false {
            card("Profile sharing is off", symbol: "lock") {
                Text("On your Mac, open Haste → Settings → iPhone → Profile and turn it on for this iPhone.")
                    .accessibilityIdentifier("profileDisabled")
            }
        } else if let error = remote.profileError {
            card("Profile unavailable", symbol: "exclamationmark.triangle") {
                Text(error).accessibilityIdentifier("profileUnavailable")
            }
        } else {
            ProgressView("Loading profile…")
                .frame(maxWidth: .infinity, minHeight: 144)
                .accessibilityIdentifier("profileLoading")
        }
    }

    private func activity(_ profile: MacProfile) -> some View {
        let period = profile.days == 1 ? "Last day" : "Last \(profile.days.formatted()) days"
        return card("Activity", symbol: "waveform", note: profile.days == 0 ? nil : period) {
            if !profile.statistics {
                Text("Usage statistics are paused on your Mac. Only retained activity is shown.")
                    .font(.subheadline).foregroundStyle(.secondary)
                    .accessibilityIdentifier("profilePaused")
            }
            if profile.days == 0 {
                Text("Your Mac is set to keep statistics for zero days.")
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("profileNoRetention")
            } else if profile.words == 0 && profile.tasks == 0 {
                Text("No activity recorded on your Mac in this period.")
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("profileEmpty")
            } else {
                let metrics = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 14))
                                                           : AnyLayout(HStackLayout(alignment: .top, spacing: 12))
                metrics {
                    metric("Words dictated", value: profile.words.formatted(), id: "profileWords")
                    metric("Time saved", value: profile.timeSaved, id: "profileTimeSaved")
                }
                Text("Estimated at 40 words per minute typing and 130 speaking, excluding editing and processing.")
                    .font(.caption).foregroundStyle(.secondary)
                Divider()
                LabeledContent("Successful tasks") {
                    Text("\(profile.successes) of \(profile.tasks)")
                        .monospacedDigit().foregroundStyle(Color.porcelain)
                }
                .font(.subheadline.weight(.semibold))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("profileTasks")
                if profile.tasks > 0 {
                    ProgressView(value: Double(profile.successes), total: Double(profile.tasks))
                        .tint(.mercury).accessibilityHidden(true)
                }
            }
        }
    }

    private func metric(_ title: String, value: String, id: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(value)
                .font(.title.bold().monospacedDigit())
                .foregroundStyle(.linearGradient(colors: [.porcelain, .mercury],
                                                 startPoint: .topLeading, endPoint: .bottomTrailing))
                .minimumScaleFactor(0.7)
            Text(title).font(.subheadline).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title).accessibilityValue(value)
        .accessibilityIdentifier(id)
    }

    private func applications(_ apps: [MacProfile.App]) -> some View {
        card("Most-used apps", symbol: "square.grid.2x2", note: "Tasks") {
            if let first = apps.first {
                ForEach(apps.indices, id: \.self) { index in
                    let app = apps[index]
                    HStack(spacing: 12) {
                        if let running = remote.snapshot?.apps.first(where: {
                            $0.name.caseInsensitiveCompare(app.name) == .orderedSame && remote.icons[$0.pid] != nil
                        }) {
                            AppIcon(app: running, size: 32)
                        } else {
                            Text("\(index + 1)")
                                .font(.caption.bold().monospacedDigit()).foregroundStyle(Color.mercury)
                                .frame(width: 26, height: 26)
                                .background(Color.mercury.opacity(0.12), in: .circle)
                                .frame(width: 32, height: 32)
                        }
                        VStack(spacing: 6) {
                            LabeledContent(app.name) { Text(app.tasks, format: .number).monospacedDigit() }
                                .font(.subheadline.weight(.medium))
                            ProgressView(value: Double(app.tasks), total: Double(first.tasks))
                                .tint(.mercury)
                        }
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(index + 1). \(app.name)")
                    .accessibilityValue(app.tasks == 1 ? "1 task" : "\(app.tasks.formatted()) tasks")
                    .accessibilityIdentifier("profileApp-\(index)")
                }
            } else {
                Text("No app activity to show.").foregroundStyle(.secondary)
                    .accessibilityIdentifier("profileAppsEmpty")
            }
        }
    }

    private func devices(_ columns: AnyLayout) -> some View {
        card("Devices", symbol: "laptopcomputer.and.iphone") {
            columns {
                device("This iPhone", symbol: "iphone", status: remote.paired ? "Paired" : "Not paired",
                       active: remote.paired, id: "profilePhone")
                device(remote.paired ? remote.computer ?? "Mac" : "Mac", symbol: "laptopcomputer",
                       status: remote.connected ? "Connected" : remote.paired ? "Disconnected" : "Not paired",
                       active: remote.connected, id: "profileMac")
            }
        }
    }

    private func device(_ name: String, symbol: String, status: String, active: Bool, id: String) -> some View {
        HStack(spacing: 12) {
            Image(systemName: symbol).font(.title3).foregroundStyle(Color.mercury)
                .frame(width: 42, height: 42)
                .background(Color.mercury.opacity(0.12), in: .rect(cornerRadius: 13))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(name).font(.subheadline.weight(.semibold))
                HStack(spacing: 6) {
                    Circle().fill(active ? Color.mint : .orange).frame(width: 6, height: 6)
                    Text(status).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(id)
    }

    private func vocabulary(_ profile: MacProfile) -> some View {
        card("Personal vocabulary", symbol: "book.closed", note: profile.vocabularyCount.formatted()) {
            if profile.vocabularyCount == 0 {
                Text("Add terms and corrections in Haste on your Mac.")
                    .foregroundStyle(.secondary).accessibilityIdentifier("profileVocabularyEmpty")
            } else {
                if profile.vocabulary.count < profile.vocabularyCount {
                    Text("Showing \(profile.vocabulary.count) of \(profile.vocabularyCount). View and edit the full list on your Mac.")
                        .font(.footnote).foregroundStyle(.secondary)
                        .accessibilityIdentifier("profileVocabularyPartial")
                } else {
                    Text("Edit terms and corrections on your Mac.")
                        .font(.footnote).foregroundStyle(.secondary)
                        .accessibilityIdentifier("profileVocabulary")
                }
                let size: GridItem.Size = typeSize.isAccessibilitySize ? .flexible() : .adaptive(minimum: 132)
                LazyVGrid(columns: [GridItem(size, spacing: 8, alignment: .topLeading)], spacing: 8) {
                    ForEach(profile.vocabulary.indices, id: \.self) { index in
                        Text(profile.vocabulary[index].replacingOccurrences(of: "=", with: " → "))
                            .font(.subheadline.weight(.medium))
                            .padding(.horizontal, 12).padding(.vertical, 9)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.mercury.opacity(0.10), in: .rect(cornerRadius: 12))
                            .accessibilityIdentifier("profileTerm-\(index)")
                    }
                }
            }
        }
    }

    private func card<Content: View>(_ title: String, symbol: String, note: String? = nil,
                                     @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: symbol).foregroundStyle(Color.mercury).accessibilityHidden(true)
                Text(title).font(.headline)
                if let note {
                    Spacer(minLength: 0)
                    Text(note).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                }
            }
            .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(.white.opacity(0.055), in: .rect(cornerRadius: 20))
        .overlay { RoundedRectangle(cornerRadius: 20).strokeBorder(.white.opacity(0.08)) }
    }
}
