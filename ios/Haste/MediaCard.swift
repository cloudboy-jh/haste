import ImageIO
import SwiftUI

func thumbnail(_ data: Data, size: Int) -> UIImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil),
          let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
              kCGImageSourceCreateThumbnailFromImageAlways: true,
              kCGImageSourceThumbnailMaxPixelSize: size,
              kCGImageSourceCreateThumbnailWithTransform: true
          ] as CFDictionary) else { return nil }
    return UIImage(cgImage: image)
}

struct AppIcon: View {
    @EnvironmentObject private var remote: Remote
    let app: MacSnapshot.App
    let size: CGFloat

    var body: some View {
        Group {
            if let image = remote.icons[app.pid] {
                Image(uiImage: image).resizable().scaledToFit()
            } else {
                Text(String(app.name.prefix(1)).uppercased())
                    .font(.system(size: size * 0.42, weight: .semibold, design: .rounded))
                    .foregroundStyle(Color.porcelain)
                    .frame(width: size * 0.84, height: size * 0.84)
                    .background(Color.porcelain.opacity(0.09), in: .rect(cornerRadius: size * 0.2))
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

extension MacSnapshot.App {
    var playerName: String? {
        switch name {
        case "Spotify": "Spotify"
        case "Music", "Apple Music": "Apple Music"
        default: nil
        }
    }
}

struct PlaybackCommands: View {
    let player: String
    let playing: Bool?
    let runCommand: (String) -> Void

    var body: some View {
        commandButton("Previous track", symbol: "backward.fill", command: "Previous track in \(player)", run: runCommand)
        if playing != false {
            commandButton("Pause", symbol: "pause.fill", command: "Pause \(player)", run: runCommand)
                .imageScale(.large)
        }
        if playing != true {
            commandButton("Resume", symbol: "play.fill", command: "Resume \(player)", run: runCommand)
                .imageScale(.large)
        }
        commandButton("Next track", symbol: "forward.fill", command: "Next track in \(player)", run: runCommand)
    }
}

private struct TransportLabel: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.icon.font(.body.weight(.semibold))
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            .frame(minWidth: 44, minHeight: 44).contentShape(.rect)
    }
}

private struct PlayerVisibility: ViewModifier {
    @EnvironmentObject private var remote: Remote
    let player: String

    func body(content: Content) -> some View {
        content
            .onAppear { remote.showPlayer(player, visible: true) }
            .onDisappear { remote.showPlayer(player, visible: false) }
            .id(player)
    }
}

struct PlaybackReceipt: View {
    @EnvironmentObject private var remote: Remote
    let player: String
    let runCommand: (String) -> Void

    var body: some View {
        VStack(spacing: 2) {
            if let track = remote.tracks[player] {
                Text(track.title).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
                    .accessibilityIdentifier("trackTitle")
                let action = track.playing ? "Pause" : "Resume"
                commandButton(action, symbol: track.playing ? "pause.fill" : "play.fill",
                              command: "\(action) \(player)", run: runCommand)
                    .frame(minHeight: 44).tint(.lilac)
                    .disabled(!remote.connected || !remote.expanded || remote.busy)
            }
        }
        .modifier(PlayerVisibility(player: player))
    }
}

// Use the Mac's app icon in the remote. Only the detail card requests cover art.
struct MachinePlayer: View {
    @EnvironmentObject private var remote: Remote
    @Environment(\.dynamicTypeSize) private var typeSize
    let player: String
    let runCommand: (String) -> Void

    var body: some View {
        let track = remote.tracks[player]
        let stacked = typeSize > .xLarge || track == nil
        let layout = stacked ? AnyLayout(VStackLayout(spacing: 4)) : AnyLayout(HStackLayout(spacing: 4))
        layout {
            HStack(spacing: 6) {
                if let app = remote.snapshot?.apps.first(where: { $0.playerName == player }) {
                    AppIcon(app: app, size: 52).padding(-4)
                }
                VStack(alignment: .leading, spacing: 2) {
                    if let track {
                        Text(track.title).font(.body.weight(.semibold)).accessibilityIdentifier("trackTitle")
                            .accessibilityValue(track.playing ? "Playing in \(player)" : "Paused in \(player)")
                        Text(track.artist.isEmpty ? player : track.artist).font(.subheadline).foregroundStyle(.secondary)
                    } else {
                        Text(player).font(.headline)
                        Text("Track details unavailable").font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                .lineLimit(stacked ? nil : 1).minimumScaleFactor(0.8)
                .multilineTextAlignment(.leading)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .privacySensitive()
            HStack(spacing: 0) {
                PlaybackCommands(player: player, playing: track?.playing, runCommand: runCommand)
            }
            .labelStyle(TransportLabel())
            .disabled(remote.busy)
            .padding(.trailing, stacked ? 0 : -6)
        }
        .modifier(PlayerVisibility(player: player))
    }
}

struct MediaCard: View {
    @EnvironmentObject private var remote: Remote
    let player: String
    let runCommand: (String) -> Void
    @State private var artwork: UIImage?

    var body: some View {
        let track = remote.tracks[player]
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                Group {
                    if let artwork {
                        Image(uiImage: artwork).resizable().scaledToFill()
                    } else if let app = remote.snapshot?.apps.first(where: { $0.playerName == player }) {
                        AppIcon(app: app, size: 56)
                    }
                }
                .frame(width: 56, height: 56).clipShape(.rect(cornerRadius: 11))
                .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(.white.opacity(0.12)))
                .shadow(color: .black.opacity(0.28), radius: 5, y: 3)
                .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    if let track {
                        Text(track.playing ? "Playing · \(player)" : "Paused · \(player)")
                            .font(.caption.weight(.medium)).foregroundStyle(Color.mercury)
                        Text(track.title).font(.headline).accessibilityIdentifier("trackTitle")
                        if !track.artist.isEmpty { Text(track.artist).font(.subheadline).foregroundStyle(.secondary) }
                    } else {
                        Text(player).font(.headline)
                        Text("Track details unavailable").font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                .multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
            }
            .privacySensitive()
            GlassEffectContainer(spacing: 6) {
                HStack(spacing: 8) {
                    PlaybackCommands(player: player, playing: track?.playing, runCommand: runCommand)
                }
                .buttonStyle(.glass).controlSize(track == nil ? .regular : .large).labelStyle(.iconOnly)
                .disabled(!remote.connected || !remote.expanded || remote.busy)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .modifier(PlayerVisibility(player: player))
        .task(id: track?.artID) {
            artwork = nil
            guard let track else { return }
            if let data = track.artwork { artwork = thumbnail(data, size: 192) }
            else if player == "Spotify", let url = track.artworkURL,
                    let data = try? await CoverLoader.fetch(url), !Task.isCancelled {
                artwork = thumbnail(data, size: 192)
            }
        }
    }
}

// Spotify exposes cover URLs, not image bytes. Never follow a redirect or
// let a paired computer turn this into an arbitrary network request.
private final class CoverLoader: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest) async -> URLRequest? { nil }

    static func fetch(_ source: String) async throws -> Data? {
        guard source.wholeMatch(of: #/https:\/\/i\.scdn\.co\/image\/[0-9a-f]{40}/#) != nil,
              let url = URL(string: source) else { return nil }
        let session = URLSession(configuration: .ephemeral, delegate: CoverLoader(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let (bytes, response) = try await session.bytes(for: URLRequest(url: url, timeoutInterval: 5))
        let limit = 1_048_576
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              response.expectedContentLength <= limit, response.mimeType?.hasPrefix("image/") == true else { return nil }
        var data = Data()
        for try await byte in bytes {
            guard data.count < limit else { return nil }
            data.append(byte)
        }
        return data
    }
}
