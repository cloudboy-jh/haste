import SwiftUI

struct SpeakerDrawer: View {
    @EnvironmentObject private var remote: Remote
    @Binding var bounds: CGRect

    var body: some View {
        MachineVolume(inline: false)
            .padding(.horizontal, 18).padding(.top, 12).padding(.bottom, 16)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { bounds = $0 }
            .accessibilityAction(.escape) { remote.closeSpeakers() }
    }
}

// Both presentations share Remote's single coalesced volume stream. Only the
// drawer owns dismissal; expanding the inline steps never changes Home.
struct MachineVolume: View {
    @EnvironmentObject private var remote: Remote
    var inline = true
    @State private var drag: Double?
    @State private var showingSteps = false

    var body: some View {
        let volume = remote.speakers?.volume
        let muted = remote.speakers?.muted
        VStack(spacing: 6) {
            if !inline || (volume == nil && muted != nil) {
                HStack(spacing: 10) {
                    if let muted { muteButton(muted).buttonStyle(HeaderButtonStyle()) }
                    Text(muted == true ? "Mac muted" : "Mac volume").font(.headline)
                    Spacer(minLength: 0)
                    if let volume { percent(volume) }
                    if !inline {
                        Button("Close volume", systemImage: "xmark", action: remote.closeSpeakers)
                            .buttonStyle(HeaderButtonStyle())
                            .accessibilityIdentifier("closeVolume")
                    }
                }
            }
            if let volume {
                if inline {
                    HStack(spacing: 0) {
                        if let muted {
                            muteButton(muted)
                        } else {
                            down(volume)
                        }
                        slider(volume, muted: muted)
                        Button("Mac volume", systemImage: "speaker.wave.3.fill") { showingSteps.toggle() }
                            .accessibilityValue(showingSteps ? "Expanded" : "Collapsed")
                            .accessibilityHint("Toggle volume steps and percentage")
                            .accessibilityIdentifier("shortcut-speakers")
                    }
                    .padding(.horizontal, -8)
                    .foregroundStyle(.secondary)
                    if showingSteps {
                        HStack(spacing: 8) {
                            down(volume)
                            percent(volume)
                            up(volume)
                            Spacer(minLength: 0)
                            Button("Close volume", systemImage: "xmark") { showingSteps = false }
                                .accessibilityIdentifier("closeVolume")
                        }
                    }
                } else {
                    HStack(spacing: 4) {
                        down(volume)
                        slider(volume, muted: muted)
                        up(volume)
                    }
                }
            }
            if let error = remote.speakerError {
                Text(error).font(.footnote).foregroundStyle(.secondary)
            } else if remote.speakers == nil {
                if !remote.showingSpeakers && remote.busy {
                    Text("Volume is available after this request.").font(.footnote).foregroundStyle(.secondary)
                } else {
                    ProgressView().controlSize(.small).frame(height: 44).accessibilityLabel("Reading Mac volume")
                }
            } else if volume == nil {
                Text("This output doesn’t support volume changes.").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .font(.body.weight(.medium)).labelStyle(.iconOnly).buttonStyle(ShortcutStyle())
        .onChange(of: remote.showingSpeakers) { _, showing in
            if !showing { drag = nil; showingSteps = false }
        }
    }

    private func muteButton(_ muted: Bool) -> some View {
        Button(muted ? "Unmute Mac" : "Mute Mac",
               systemImage: muted ? "speaker.slash.fill" : (inline ? "speaker.wave.1.fill" : "speaker.wave.2.fill"),
               action: remote.toggleMute)
            .disabled(remote.busy)
            .accessibilityIdentifier("toggleMute")
    }

    private func percent(_ volume: Int) -> some View {
        Text("\(drag.map { Int($0.rounded()) } ?? volume)%")
            .font(.title3.weight(.semibold)).monospacedDigit()
            .foregroundStyle(Color.lilac)
            .accessibilityIdentifier("volumePercent")
    }

    private func slider(_ volume: Int, muted: Bool?) -> some View {
        Slider(value: Binding(get: { drag ?? Double(volume) }, set: { drag = $0 }),
               in: 0...100, step: 1) { Text("Mac volume") } onEditingChanged: { editing in
            if !editing, let drag {
                self.drag = nil
                remote.setVolume(Int(drag.rounded()))
            }
        }
        .labelsHidden()
        .tint(muted == true ? Color.secondary : Color.lilac)
        .disabled(!remote.canAdjustVolume)
        .accessibilityAdjustableAction { direction in
            step(volume, direction == .increment ? 10 : -10)
        }
        .accessibilityIdentifier("macVolume")
        .onDisappear { drag = nil }
    }

    private func down(_ volume: Int) -> some View {
        Button("Volume down", systemImage: "minus") { step(volume, -10) }
            .disabled(!remote.canAdjustVolume || volume == 0)
    }

    private func up(_ volume: Int) -> some View {
        Button("Volume up", systemImage: "plus") { step(volume, 10) }
            .disabled(!remote.canAdjustVolume || volume == 100)
    }

    private func step(_ volume: Int, _ delta: Int) {
        remote.setVolume(min(100, max(0, volume + delta)))
    }
}
