import SwiftUI

struct MachineArtwork: View {
    enum Kind { case mac, pc, server }
    let kind: Kind

    var body: some View {
        Canvas { context, size in
            context.scaleBy(x: size.width / 100, y: size.height / 64)
            let metal = Color(red: 0.53, green: 0.55, blue: 0.60)
            let face = Color(red: 0.14, green: 0.16, blue: 0.20)
            func part(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat, _ radius: CGFloat, _ fill: Color) {
                let rect = CGRect(x: x, y: y, width: width, height: height)
                context.fill(Path(roundedRect: rect, cornerRadius: radius), with: .color(fill))
            }
            switch kind {
            case .mac:
                part(8, 3, 84, 56, 5, metal)
                part(9, 4, 82, 55, 4, .black)
                part(11, 6, 78, 50, 3, face)
                part(43, 5, 14, 4, 2, .black)
                part(1, 58, 98, 4, 2, metal)
                part(1, 58, 98, 2, 1, Color(white: 0.83))
                part(40, 58, 20, 2, 1, metal)
            case .pc:
                part(43, 48, 14, 12, 1, metal)
                part(23, 59, 54, 3, 1, metal)
                part(2, 1, 96, 51, 3, metal)
                part(3, 2, 94, 49, 2, face)
            case .server:
                for y: CGFloat in [3, 23, 43] {
                    part(3, y, 94, 18, 4, metal)
                    part(4, y + 1, 92, 16, 3, face)
                    for x in stride(from: 10, through: 58, by: 4) { part(CGFloat(x), y + 4, 2, 10, 1, .black) }
                    part(71, y + 7, 4, 4, 2, .mint)
                    part(79, y + 7, 10, 4, 1, .indigo)
                }
            }
        }.aspectRatio(100 / 64, contentMode: .fit).accessibilityHidden(true)
    }
}

#if DEBUG
#Preview("Machines") {
    HStack {
        MachineArtwork(kind: .mac)
        MachineArtwork(kind: .pc)
        MachineArtwork(kind: .server)
    }.padding()
}
#endif
