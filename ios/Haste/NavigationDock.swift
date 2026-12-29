import SwiftUI

enum DockPlacement: String, CaseIterable {
    case automatic = "Automatic"
    case bottom = "Bottom"
    case side = "Side"
}

struct NavigationDock: View {
    @EnvironmentObject private var fleet: MachineFleet
    @EnvironmentObject private var remote: Remote
    @Environment(\.accessibilityReduceMotion) private var reduced
    let side: Bool
    let wide: Bool
    let destination: Destination
    @Binding var expanded: Bool
    let navigate: (Destination) -> Void
    let newTask: () -> Void
    let profile: () -> Void
    let settings: () -> Void
    let dictate: () -> Void

    var body: some View {
        let stack = side ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 2))
        stack {
            tab(.home)
            tab(.activity)
            // A swipe must not also toggle the compact remote on release.
            icon("Machines", symbol: remote.hostSymbol, active: expanded || destination == .machines)
                .gesture(DragGesture(minimumDistance: 18).exclusively(before: TapGesture()).onEnded { gesture in
                    switch gesture {
                    case .first(let drag):
                        if drag.translation.height < -32 && -drag.translation.height > abs(drag.translation.width) {
                            navigate(.machines)
                        }
                    case .second: expanded.toggle()
                    }
                })
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Machines")
                .accessibilityIdentifier("machines")
                .accessibilityAddTraits(expanded || destination == .machines ? [.isButton, .isSelected] : .isButton)
                .accessibilityAction { expanded.toggle() }
                .accessibilityHint("Tap for the remote or swipe up for all machine controls")
                .accessibilityAction(named: "Open Machines") { navigate(.machines) }
            Menu {
                if destination != .home {
                    Button("New task", systemImage: "plus", action: newTask)
                        .accessibilityIdentifier("newTask")
                }
                if remote.connected && remote.dictation {
                    Button("Dictate on Mac", systemImage: "text.cursor", action: dictate)
                        .disabled(remote.busy)
                        .accessibilityIdentifier("dictate")
                }
                Button("History", systemImage: Destination.history.symbol) { navigate(.history) }
                    .accessibilityIdentifier("history")
                Button("Discover", systemImage: Destination.discover.symbol) { navigate(.discover) }
                    .accessibilityIdentifier("discover")
                Divider()
                if !remote.isPC {
                    Button("Profile", systemImage: "person.crop.circle", action: profile)
                        .accessibilityIdentifier("profile")
                }
                Button("Settings", systemImage: "gearshape", action: settings)
                    .accessibilityIdentifier("voiceSettings")
            } label: {
                let active = !expanded && (destination == .history || destination == .discover)
                icon(active ? destination.title : "More", symbol: active ? destination.symbol : "ellipsis", active: active)
            }
            .accessibilityLabel("More")
            .accessibilityIdentifier("navigation")
            .disabled(expanded)
        }
        .buttonStyle(.plain)
        .padding(.horizontal, side ? 4 : 5)
        .padding(.vertical, side ? 11 : 5)
        .frame(maxWidth: side ? 54 : 510)
        .background(Color.workSurface, in: .capsule)
        .shadow(color: .black.opacity(0.07), radius: 9, y: 4)
        .animation(reduced ? nil : .snappy(duration: 0.22), value: destination)
    }

    private func tab(_ page: Destination) -> some View {
        let count = page == .activity ? fleet.machines.reduce(0) { $0 + ($1.workGroups[.needsYou]?.count ?? 0) } : 0
        let active = !expanded && page == destination
        return Button {
            navigate(page)
        } label: {
            icon(page.title, symbol: page == .home && active ? "house.fill" : page.symbol, active: active)
                .overlay(alignment: .topTrailing) {
                    if count > 0 {
                        Circle().fill(Color.lilac).frame(width: 7, height: 7)
                            .padding(.trailing, side ? 5 : wide ? 10 : 23).padding(.top, 5)
                    }
                }
        }
        .accessibilityLabel(page.title)
        .accessibilityValue(count > 0 ? "Needs you: \(count)" : "")
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier(page.rawValue)
    }

    private func icon(_ title: String, symbol: String, active: Bool) -> some View {
        let layout = wide || side ? AnyLayout(HStackLayout(spacing: 8)) : AnyLayout(VStackLayout(spacing: 3))
        return layout {
            Image(systemName: symbol).font(.system(size: side ? 20 : 18, weight: .medium))
                .frame(height: 22)
            if !side {
                Text(title).font((wide ? Font.subheadline : .caption2).weight(active ? .semibold : .medium))
                    .lineLimit(1).minimumScaleFactor(0.75)
            }
        }
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
        .foregroundStyle(active ? Color.lilac : .porcelain.opacity(0.82))
        .frame(maxWidth: side ? 46 : .infinity, minHeight: side ? 46 : wide ? 44 : 54)
        .background(Color.mercury.opacity(active ? 0.14 : 0), in: .capsule)
        .contentShape(.rect)
    }
}

struct DockRemote: View {
    let side: Bool
    let openMachines: () -> Void
    let openApps: () -> Void
    let typeRequest: () -> Void
    let runCommand: (String) -> Void
    let dismiss: () -> Void
    @State private var contentHeight: CGFloat?

    var body: some View {
        ZStack(alignment: side ? .bottomTrailing : .bottom) {
            Color.black.opacity(0.18).ignoresSafeArea().contentShape(.rect)
                .onTapGesture(perform: dismiss)
                .accessibilityHidden(true)
            ScrollView {
                MachineRemote(compact: true, openMachines: openMachines, openApps: openApps,
                              typeRequest: typeRequest, runCommand: runCommand)
                    .padding(18)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(maxWidth: 390, maxHeight: contentHeight)
            .background(.regularMaterial, in: .rect(cornerRadius: 30))
            .overlay { RoundedRectangle(cornerRadius: 30).strokeBorder(Color.porcelain.opacity(0.12)) }
            .shadow(color: .black.opacity(0.15), radius: 18, y: 8)
            .padding(.horizontal, 12).padding(.top, 8)
            .padding(.bottom, 10)
            .accessibilityAction(.escape, dismiss)
        }
    }
}
