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
                    .background(.white.opacity(0.09), in: .rect(cornerRadius: size * 0.2))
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
                    if track?.playing != false {
                        commandButton("Pause", symbol: "pause.fill", command: "Pause \(player)", run: runCommand)
                    }
                    if track?.playing != true {
                        commandButton("Resume", symbol: "play.fill", command: "Resume \(player)", run: runCommand)
                    }
                    commandButton("Next track", symbol: "forward.end.fill", command: "Next track in \(player)", run: runCommand)
                }
                .buttonStyle(.glass).controlSize(.large).labelStyle(.iconOnly)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onAppear { remote.showPlayer(player, visible: true) }
        .onDisappear { remote.showPlayer(player, visible: false) }
        .id(player)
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
