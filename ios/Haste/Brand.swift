import SwiftUI

struct Wordmark: View {
    let connected: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var swept = false

    var body: some View {
        let mark = Image("Wordmark").renderingMode(.template).resizable().scaledToFit().foregroundStyle(Color.porcelain)
        mark.overlay {
            if !reduced {
                GeometryReader { proxy in
                    LinearGradient(colors: [.clear, .white.opacity(0.7), .clear],
                                   startPoint: .leading, endPoint: .trailing)
                        .frame(width: proxy.size.width * 0.32)
                        .rotationEffect(.degrees(15))
                        .offset(x: proxy.size.width * (swept ? 1.1 : -0.42))
                }
                .mask(mark)
                .onChange(of: connected, initial: true) { _, on in
                    if on { withAnimation(.easeInOut(duration: 0.85)) { swept = true } }
                    else { swept = false }
                }
            }
        }
        .accessibilityLabel("Haste")
    }
}
