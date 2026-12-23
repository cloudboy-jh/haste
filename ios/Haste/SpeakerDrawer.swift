import SwiftUI

struct SpeakerDrawer: View {
    @EnvironmentObject private var remote: Remote
    @Binding var bounds: CGRect
    @State private var drag: Double?

    var body: some View {
        let volume = remote.speakers?.volume
        let muted = remote.speakers?.muted
        VStack(spacing: 6) {
            HStack(spacing: 10) {
                if let muted {
                    Button(muted ? "Unmute Mac" : "Mute Mac",
                           systemImage: muted ? "speaker.slash.fill" : "speaker.wave.2.fill",
                           action: remote.toggleMute)
                        .buttonStyle(HeaderButtonStyle())
                        .disabled(remote.busy)
                        .accessibilityIdentifier("toggleMute")
                }
                Text(muted == true ? "Mac muted" : "Mac volume")
                    .font(.headline)
                Spacer(minLength: 0)
                if let volume {
                    Text("\(drag.map { Int($0.rounded()) } ?? volume)%")
                        .font(.title3.weight(.semibold)).monospacedDigit()
                        .foregroundStyle(Color.mercury)
                        .accessibilityIdentifier("volumePercent")
                }
                Button("Close volume", systemImage: "xmark", action: remote.closeSpeakers)
                    .buttonStyle(HeaderButtonStyle())
                    .accessibilityIdentifier("closeVolume")
            }
            if let volume {
                HStack(spacing: 4) {
                    Button("Volume down", systemImage: "minus") { step(volume, -10) }
                        .disabled(volume == 0)
                    Slider(value: Binding(get: { drag ?? Double(volume) }, set: { drag = $0 }),
                           in: 0...100, step: 1) { Text("Mac volume") } onEditingChanged: { editing in
                        if !editing, let drag {
                            self.drag = nil
                            remote.setVolume(Int(drag.rounded()))
                        }
                    }
                    .labelsHidden()
                    .tint(muted == true ? Color.secondary : Color.mercury)
                    .accessibilityAdjustableAction { direction in
                        step(volume, direction == .increment ? 10 : -10)
                    }
                    .accessibilityIdentifier("macVolume")
                    Button("Volume up", systemImage: "plus") { step(volume, 10) }
                        .disabled(volume == 100)
                }
                .font(.title3.weight(.medium)).labelStyle(.iconOnly).buttonStyle(ShortcutStyle())
            }
            if let error = remote.speakerError {
                Text(error).font(.footnote).foregroundStyle(.secondary)
            } else if remote.speakers == nil {
                ProgressView().controlSize(.small).frame(height: 44)
            } else if volume == nil {
                Text("This output doesn’t support volume changes.").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 18).padding(.top, 12).padding(.bottom, 16)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { bounds = $0 }
        .accessibilityAction(.escape) { remote.closeSpeakers() }
    }

    private func step(_ volume: Int, _ delta: Int) {
        remote.setVolume(min(100, max(0, volume + delta)))
    }
}
