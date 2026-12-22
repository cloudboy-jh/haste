import SwiftUI

struct Pairing: View {
    @EnvironmentObject private var remote: Remote
    @State private var showingDiscovery = false
    @StateObject private var microphone = Speech()
    @Environment(\.scenePhase) private var scenePhase
    let wide: Bool
    let height: CGFloat
    @Binding var reviewBeforeSending: Bool

    var body: some View {
        let layout = wide ? AnyLayout(HStackLayout(spacing: 36)) : AnyLayout(VStackLayout(spacing: 28))
        ScrollView {
            layout {
                VStack(spacing: 10) {
                    if !showingDiscovery {
                        VoicePill(speech: microphone, status: nil, width: wide ? 304 : 312, compact: height < 440)
                            .padding(.bottom, 12)
                        if let message = microphone.error {
                            Notice(message: message, identifier: "micCheck")
                        }
                    }
                    if wide || !showingDiscovery {
                        Wordmark(connected: showingDiscovery).frame(width: 152)
                        Text("Your voice remote for Mac")
                            .font(.title3).foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity)

                VStack(spacing: 18) {
                    if let notice = remote.notice { Notice(message: notice) }
                    if showingDiscovery {
                        if let computer = remote.computer {
                            confirm(computer)
                        } else {
                            discovery
                        }
                        Button("Cancel") {
                            remote.cancelPairing()
                            showingDiscovery = false
                        }
                        .buttonStyle(.glass)
                        .accessibilityIdentifier("cancelPairing")
                    } else {
                        VStack(alignment: .leading, spacing: 20) {
                            Label("Connect over Wi-Fi", systemImage: "wifi")
                            Label("Audio stays on your iPhone", systemImage: "lock")
                        }
                        .labelStyle(.titleAndIcon)
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 12)
                        Button {
                            microphone.cancel()
                            showingDiscovery = true
                            remote.start()
                        } label: {
                            Label("Pair a Mac", systemImage: "laptopcomputer")
                                .font(.headline).frame(maxWidth: .infinity).foregroundStyle(Color.obsidian)
                        }
                        .buttonStyle(.glassProminent).controlSize(.extraLarge)
                        .accessibilityIdentifier("startPairing")
                    }
                }
                .controlSize(.large)
                .frame(maxWidth: 340)
                .padding(wide ? 24 : 0)
                .background(.white.opacity(wide ? 0.05 : 0), in: .rect(cornerRadius: 32))
            }
            .multilineTextAlignment(.center)
            .padding(24)
            .padding(.top, showingDiscovery ? 0 : 36)
            .frame(maxWidth: wide ? 920 : 480, minHeight: height)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .overlay(alignment: .topTrailing) {
            if !showingDiscovery {
                SettingsButton(reviewBeforeSending: $reviewBeforeSending)
                    .disabled(microphone.listening || microphone.finalizing)
                    .padding(.horizontal, wide ? 24 : 18)
                    .padding(.top, height < 440 ? 4 : 10)
            }
        }
        .onDisappear { microphone.cancel() }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background { microphone.cancel() }
        }
    }

    @ViewBuilder private var discovery: some View {
        VStack(spacing: 8) {
            Text("Pair a Mac").font(.title2.weight(.semibold))
            Text("On your Mac, open Haste → Settings → iPhone. Turn on Share this Mac and choose Pair iPhone.")
                .font(.subheadline).foregroundStyle(.secondary)
        }
        if remote.computers.isEmpty {
            if remote.discovering && remote.notice == nil {
                ProgressView("Looking on this Wi-Fi…")
            }
            Button("Search Again", systemImage: "arrow.clockwise") { remote.reconnect() }
                .buttonStyle(.glass).accessibilityIdentifier("reconnect")
        }
        ForEach(remote.computers, id: \.self) { name in
            Button { remote.pair(name) } label: {
                Label(name, systemImage: "laptopcomputer").frame(maxWidth: .infinity)
            }
            .buttonStyle(.glass)
            .accessibilityLabel("Pair with \(name)")
            .accessibilityIdentifier("pair")
        }
        VStack(alignment: .leading, spacing: 12) {
            #if targetEnvironment(simulator)
            Label("You’re pairing Simulator, not a physical iPhone. Each has its own pairing and permissions.",
                  systemImage: "iphone.gen3")
            #endif
            Label("Testing Haste Dev? Start pairing there, not in Haste. A Simulator pairing doesn’t connect your iPhone. Check existing pairings in Settings → iPhone on your Mac.",
                  systemImage: "laptopcomputer.and.iphone")
            if remote.notice == nil {
                Label(Remote.networkHelp, systemImage: "wifi")
            }
        }
        .multilineTextAlignment(.leading)
        .font(.footnote).foregroundStyle(.secondary)
        .padding(14).inventoryTile()
        .accessibilityIdentifier("pairingHelp")
    }

    @ViewBuilder private func confirm(_ computer: String) -> some View {
        Label(computer, systemImage: "laptopcomputer").font(.headline)
        if let code = remote.pairingCode {
            Text(code)
                .font(.title.monospaced().weight(.medium)).lineLimit(1).minimumScaleFactor(0.55)
                .padding(.horizontal, 18).padding(.vertical, 12)
                .background(.white.opacity(0.06), in: .rect(cornerRadius: 16))
                .privacySensitive().accessibilityIdentifier("pairingCode")
            if remote.confirming {
                ProgressView("Confirm on your Mac")
            } else {
                Text("Confirm only if both codes match.").font(.subheadline).foregroundStyle(.secondary)
                Button("Codes Match") {
                    if remote.pairingCode == code { remote.confirm() }
                }
                .foregroundStyle(Color.obsidian).buttonStyle(.glassProminent)
                .accessibilityIdentifier("confirmPairing")
            }
        } else {
            ProgressView()
        }
    }
}
