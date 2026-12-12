import AppKit
import SwiftUI

// Application-owned strings only. Web titles, prompts and help requests stay verbatim.
private let labels: [String: String] = {
    guard let preferred = Locale.preferredLanguages.first,
        Locale(identifier: preferred).language.languageCode?.identifier == "ko",
        let url = Bundle.main.url(forResource: "ko", withExtension: "json"),
        let data = try? Data(contentsOf: url)
    else { return [:] }
    return (try? JSONDecoder().decode([String: String].self, from: data)) ?? [:]
}()

func ui(_ text: String) -> String { labels[text] ?? text }

func ui(_ text: String, _ argument: String) -> String {
    ui(text).replacingOccurrences(of: "{0}", with: argument)
}

private func shellArgument(_ value: String) -> String {
    "'" + value.replacingOccurrences(of: "'", with: "'\\''") + "'"
}

struct Workspace: Decodable, Equatable, Identifiable {
    struct Tab: Decodable, Equatable, Identifiable {
        let id: String
        let title: String
        let active: Bool
        let kind: String?
        var label: String {
            switch kind {
            case "start": return ui("New tab")
            case "untitled": return ui("Untitled tab")
            default: return title
            }
        }
    }

    let profile: String
    let open: Bool
    let control: String?
    let help: String?
    let tabs: [Tab]
    let error: String?
    let mcpPort: UInt16?

    private enum CodingKeys: String, CodingKey {
        case profile, open, control, help, tabs, error
        case mcpPort = "mcp_port"
    }

    var id: String { profile }
    var activeTab: Tab? { tabs.first(where: { $0.active }) }
    var previewKey: PreviewKey? {
        guard open, error == nil, let control, control != "human", let tab = activeTab else { return nil }
        return PreviewKey(tab: tab, control: control)
    }
    var attention: Bool { control == "help_requested" }
    var tabCount: String { ui(tabs.count == 1 ? "{0} tab" : "{0} tabs", String(tabs.count)) }

    var command: String {
        let cli = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/budeul-browser")
        let home = ProcessInfo.processInfo.environment["BUDEUL_BROWSER_DESKTOP_HOME"]
        // A Finder installation does not put its executables in the shell's PATH.
        let prefix = home.map { "BUDEUL_BROWSER_DESKTOP_HOME=" + shellArgument($0) + " " } ?? ""
        return prefix + shellArgument(cli.path) + " --profile " + shellArgument(profile) + " mcp"
    }

    var status: (text: String, symbol: String, color: Color) {
        if error != nil { return (ui("Unavailable"), "exclamationmark.triangle.fill", .red) }
        if !open { return (ui("Browser closed"), "circle", .secondary) }
        switch control {
        case "help_requested": return (ui("Help requested"), "exclamationmark.bubble.fill", .orange)
        case "human": return (ui("You’re in control"), "person.fill", Palette.green)
        case "paused": return (ui("Agent paused"), "pause.circle.fill", .secondary)
        case "agent": return (ui("Agent in control"), "checkmark.circle.fill", Palette.green)
        default: return (ui("Unknown control state"), "questionmark.circle", .secondary)
        }
    }
}

// MARK: - Browser and workspace overview

private enum Palette {
    private static func adaptive(_ light: UInt32, _ dark: UInt32) -> Color {
        Color(
            nsColor: NSColor(name: nil) { appearance in
                let rgb = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
                return NSColor(
                    srgbRed: CGFloat(rgb >> 16) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                    blue: CGFloat(rgb & 255) / 255, alpha: 1)
            })
    }
    static let green = adaptive(0x087652, 0x6DE8B6)
    static let action = adaptive(0x087652, 0x107651)
    static let chrome = adaptive(0xF1F5F3, 0x1B2422)
    static let board = adaptive(0xF6F8F7, 0x151C1A)
    static let surface = adaptive(0xFFFFFF, 0x2D3835)
    static let border = adaptive(0xD8E2DD, 0x414F49)
}

struct PreviewKey: Equatable {
    let tab: Workspace.Tab
    let control: String
}

struct Thumbnail: Decodable {
    let id: String
    let title: String
    let jpeg: Data
}

private struct ChromeButton: ButtonStyle {
    var prominent = false
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundColor(prominent ? .white : .primary)
            .padding(.horizontal, prominent ? 13 : 0)
            .frame(height: 30)
            .background(prominent ? Palette.action : Color.clear, in: RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.70 : 1)
    }
}

private struct ProfileStatus: View {
    let workspace: Workspace
    var body: some View {
        HStack(spacing: 5) {
            Image(systemName: workspace.status.symbol)
                .foregroundColor(workspace.status.color)
                .accessibilityHidden(true)
            Text(workspace.status.text).font(.system(size: 12, weight: .medium))
        }
        .fixedSize()
        .padding(.horizontal, 9)
        .padding(.vertical, 5)
        .background(workspace.status.color.opacity(workspace.attention ? 0.16 : 0.08), in: Capsule())
    }
}

private struct CardBackdrop: View {
    var body: some View {
        GeometryReader { size in
            let side = size.size.height * 1.55
            ZStack {
                Palette.board
                ForEach([false, true], id: \.self) { right in
                    Circle().fill(Palette.green.opacity(0.055))
                        .frame(width: side, height: side)
                        .overlay(Circle().stroke(Palette.green.opacity(0.065)).scaleEffect(1.18))
                        .position(x: right ? size.size.width : 0, y: right ? 0 : size.size.height)
                }
            }
            .clipped()
        }
    }
}

private struct WorkspaceCard: View {
    let workspace: Workspace
    let preview: NSImage?
    let loading: Bool
    let selected: Bool

    private var fallback: (icon: String, text: String) {
        if let error = workspace.error { return ("exclamationmark.triangle", ui(error)) }
        if !workspace.open { return ("rectangle.on.rectangle", ui("Browser closed")) }
        if workspace.control == "human" { return ("eye.slash", ui("Private while you’re in control")) }
        if workspace.attention { return ("bubble.left", ui("Help requested")) }
        if workspace.activeTab?.kind == "start" { return ("plus.square", ui("New tab")) }
        return ("globe", ui(loading ? "Loading preview…" : "No preview"))
    }

    @ViewBuilder private var thumbnail: some View {
        if let preview, workspace.previewKey != nil {
            GeometryReader { size in
                Image(nsImage: preview).resizable().scaledToFill()
                    .frame(width: size.size.width, height: size.size.height, alignment: .top)
                    .clipped()
            }
        } else {
            ZStack {
                CardBackdrop()
                VStack(spacing: 13) {
                    Image(systemName: fallback.icon).font(.system(size: 26, weight: .medium)).foregroundColor(
                        Palette.green
                    )
                    .frame(width: 54, height: 54).background(Palette.surface, in: RoundedRectangle(cornerRadius: 15))
                    Text(fallback.text).font(.system(size: 14, weight: .medium)).foregroundStyle(.secondary).lineLimit(
                        2)
                }
                .padding(18)
            }
            .clipped()
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            Color.clear.aspectRatio(16.0 / 9, contentMode: .fit)
                .frame(maxHeight: 220)
                .overlay(thumbnail)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .padding([.top, .horizontal], 6)
            HStack(spacing: 12) {
                Text(workspace.id.prefix(1).uppercased())
                    .font(.system(size: 16, weight: .semibold, design: .rounded))
                    .frame(width: 36, height: 36)
                    .foregroundColor(selected ? .white : Palette.green)
                    .background(selected ? Palette.action : Palette.green.opacity(0.10), in: Circle())
                VStack(alignment: .leading, spacing: 4) {
                    Text(workspace.id).font(.system(size: 15, weight: .semibold)).truncationMode(.middle)
                    HStack(spacing: 6) {
                        if workspace.open {
                            Text(workspace.tabCount).fixedSize()
                            if let tab = workspace.activeTab {
                                Text("·")
                                Text(verbatim: tab.label)
                            }
                        } else {
                            Text(ui(workspace.error ?? "Open browser"))
                        }
                    }.font(.system(size: 12)).foregroundStyle(.secondary)
                }
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                ProfileStatus(workspace: workspace)
            }
            .padding(.horizontal, 16)
            .frame(height: 60)
        }
        .background(Palette.surface)
        .clipShape(RoundedRectangle(cornerRadius: 15))
        .overlay(
            RoundedRectangle(cornerRadius: 15)
                .strokeBorder(
                    selected ? Palette.green : workspace.attention ? .orange : Palette.border,
                    lineWidth: selected || workspace.attention ? 2 : 1)
        )
        .shadow(color: Color.black.opacity(0.05), radius: 5, y: 2)
        .contentShape(RoundedRectangle(cornerRadius: 15))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct Overview: View {
    @ObservedObject var desktop: Desktop
    var body: some View {
        GeometryReader { area in
            // Fit the 2 × 2 overview at the default window size. Larger collections
            // can use extra columns as the window gets wider.
            let twoColumns = max(864, (area.size.height - 250) * 16 / 9 + 102)
            board
                .frame(maxWidth: desktop.workspaces.count > 3 ? .infinity : twoColumns)
                .frame(maxWidth: .infinity)
        }
        .background(Palette.board)
        .disabled(desktop.busy)
    }

    private var board: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 36, height: 36)
                    .accessibilityHidden(true)
                Text("budeul").font(.system(size: 20, weight: .bold, design: .rounded)).foregroundColor(Palette.green)
                Divider().frame(height: 25)
                Text(ui("Workspaces")).font(.system(size: 23, weight: .semibold, design: .rounded))
                Text("\(desktop.workspaces.count)").font(.headline)
                    .padding(.horizontal, 9).padding(.vertical, 3)
                    .foregroundColor(Palette.green)
                    .background(Palette.green.opacity(0.11), in: Capsule())
                Spacer()
                Button(action: desktop.leaveOverview) {
                    HStack(spacing: 9) {
                        Text(ui("Back to browser"))
                        Text("esc").font(.caption).padding(.horizontal, 6).padding(.vertical, 2)
                            .background(Palette.surface, in: RoundedRectangle(cornerRadius: 4))
                    }
                }.buttonStyle(.plain)
            }
            .padding(.horizontal, 38).padding(.top, 20).padding(.bottom, 14)
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 330, maximum: 610), spacing: 22)], spacing: 22) {
                    ForEach(desktop.workspaces) { workspace in
                        Button {
                            desktop.selectProfile(workspace.id)
                        } label: {
                            WorkspaceCard(
                                workspace: workspace, preview: desktop.previews[workspace.id],
                                loading: desktop.loadingPreviews, selected: desktop.selection == workspace.id)
                        }
                        .buttonStyle(.plain)
                        .help(workspace.error.map(ui) ?? workspace.help ?? workspace.activeTab?.label ?? workspace.id)
                    }
                    Button(action: desktop.createProfile) {
                        VStack(spacing: 0) {
                            Color.clear.aspectRatio(16.0 / 9, contentMode: .fit).frame(maxHeight: 220).padding(
                                [.horizontal, .top], 6)
                            Color.clear.frame(height: 60)
                        }
                        .background(CardBackdrop())
                        .background(Palette.green.opacity(0.035))
                        .clipShape(RoundedRectangle(cornerRadius: 15))
                        .overlay(
                            RoundedRectangle(cornerRadius: 15).strokeBorder(
                                Palette.green.opacity(0.85),
                                style: StrokeStyle(lineWidth: 1.5, dash: [6, 5]))
                        )
                        .overlay {
                            VStack(spacing: 12) {
                                Image(systemName: "plus").font(.system(size: 24, weight: .medium))
                                    .frame(width: 54, height: 54)
                                    .background(Palette.surface, in: RoundedRectangle(cornerRadius: 15))
                                Text(ui("New Profile")).font(.system(size: 15, weight: .semibold))
                            }.foregroundColor(Palette.green)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(ui("New Profile"))
                }
                .padding(.horizontal, 40).padding(.top, 9).padding(.bottom, 18)
            }
        }
    }
}

// Use the property wrapper on macOS 13 and toolchains without SwiftUI macro plug-ins.
private typealias ViewState<Value> = SwiftUI.State<Value>

private struct RailButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        HoverRow(content: configuration.label, pressed: configuration.isPressed)
    }

    private struct HoverRow<Content: View>: View {
        let content: Content
        let pressed: Bool
        @ViewState private var hover = false
        @Environment(\.isEnabled) private var enabled
        var body: some View {
            content
                .background(
                    Color.primary.opacity(pressed ? 0.10 : hover && enabled ? 0.055 : 0),
                    in: RoundedRectangle(cornerRadius: 7)
                )
                .contentShape(Rectangle())
                .onHover { hover = $0 }
        }
    }
}

private struct Sidebar: View {
    @ObservedObject var desktop: Desktop
    let workspace: Workspace
    @ViewState private var search = ""
    @FocusState private var editing: Bool

    private var active: String? { desktop.frame?.tab ?? workspace.activeTab?.id }
    private var matches: [Workspace.Tab] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        return query.isEmpty
            ? workspace.tabs : workspace.tabs.filter { $0.label.localizedCaseInsensitiveContains(query) }
    }

    private func activate(_ tab: Workspace.Tab) {
        guard desktop.canInteract, desktop.current?.id == workspace.id else { return }
        editing = false
        search = ""
        if tab.id != active { desktop.send("focus", ["target": tab.id]) }
    }

    private func focusSearch() {
        guard desktop.searchProfile == workspace.id else { return }
        // A hidden sidebar has no field editor until the new view has joined
        // the window. Setting FocusState during onAppear can select the address.
        DispatchQueue.main.async {
            guard desktop.sidebarVisible, desktop.searchProfile == workspace.id,
                desktop.selection == workspace.id, !desktop.showingOverview
            else { return }
            desktop.searchProfile = nil
            editing = true
        }
    }

    private var searchField: some View {
        HStack(spacing: 7) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField(ui("Search tabs"), text: $search)
                .textFieldStyle(.plain)
                .focused($editing)
                .help(ui("Search tabs") + " (⌘⇧A)")
                .onAppear { focusSearch() }
                .onChange(of: desktop.searchProfile) { _ in focusSearch() }
                .onSubmit { if let tab = matches.first { activate(tab) } }
                .onExitCommand {
                    if search.isEmpty { editing = false } else { search = "" }
                }
            if !search.isEmpty {
                Button {
                    search = ""
                    editing = true
                } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                }.buttonStyle(.plain).accessibilityLabel(ui("Clear search"))
            }
        }
        .padding(.horizontal, 10).frame(height: 32)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: 9))
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(editing ? Palette.green : Palette.border))
    }

    private func row(_ tab: Workspace.Tab) -> some View {
        let selected = tab.id == active
        return HStack(spacing: 2) {
            Button {
                activate(tab)
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: tab.kind == "start" ? "square.dashed" : "globe")
                        .foregroundColor(selected ? Palette.green : .secondary).frame(width: 17)
                    Text(verbatim: tab.label).lineLimit(1)
                        .font(.system(size: 13, weight: selected ? .semibold : .regular))
                        .frame(maxWidth: .infinity, alignment: .leading)
                }.padding(.leading, 9).frame(height: 35)
            }
            .accessibilityAddTraits(selected ? .isSelected : [])
            .help(tab.label)
            Button {
                guard desktop.current?.id == workspace.id else { return }
                desktop.send("close", ["target": tab.id])
            } label: {
                Image(systemName: "xmark").font(.system(size: 10, weight: .medium))
                    .frame(width: 24, height: 24).foregroundStyle(.secondary)
            }
            .accessibilityLabel(ui("Close tab, {0}", tab.label))
            .help(ui("Close tab, {0}", tab.label))
            .padding(.trailing, 5)
        }
        .foregroundColor(selected ? Palette.green : .primary)
        .background(selected ? Palette.green.opacity(0.105) : .clear, in: RoundedRectangle(cornerRadius: 9))
        .disabled(!desktop.canInteract)
    }

    private var tabs: some View {
        let rows = matches
        return ScrollViewReader { reader in
            ScrollView {
                LazyVStack(spacing: 3) {
                    if rows.isEmpty {
                        Text(ui(workspace.tabs.isEmpty ? "No open tabs" : "No matching tabs"))
                            .font(.callout).foregroundStyle(.secondary).padding(.top, 14)
                    }
                    ForEach(rows) { tab in row(tab).id(tab.id) }
                }
            }
            // An active frame and the list containing its tab may arrive in either order.
            .onAppear { if let active { reader.scrollTo(active) } }
            .onChange(of: active) { id in if let id { reader.scrollTo(id) } }
            .onChange(of: rows.map(\.id)) { ids in
                if let active, ids.contains(active) { reader.scrollTo(active) }
            }
        }
    }

    private func profile(_ item: Workspace) -> some View {
        Button {
            desktop.selectProfile(item.id)
        } label: {
            HStack(spacing: 10) {
                Text(item.id.prefix(1).uppercased()).font(.system(size: 13, weight: .bold, design: .rounded))
                    .foregroundColor(item.status.color).frame(width: 30, height: 30)
                    .background(item.status.color.opacity(0.12), in: RoundedRectangle(cornerRadius: 9))
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.id).fontWeight(.medium).truncationMode(.middle)
                    Text(item.status.text).font(.system(size: 11, weight: .medium))
                        .foregroundColor(item.attention ? item.status.color : .secondary)
                }
                .lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                if item.mcpPort != nil {
                    Text("MCP").font(.caption2).foregroundStyle(.secondary)
                }
                Image(systemName: item.attention ? item.status.symbol : "chevron.right")
                    .font(.caption).foregroundColor(item.attention ? .orange : .secondary)
            }.padding(.horizontal, 8).frame(height: 46)
        }
        .help(item.id + " · " + item.status.text)
    }

    var body: some View {
        let others = desktop.workspaces.filter { $0.id != workspace.id }
        return GeometryReader { bounds in
            VStack(spacing: 10) {
                HStack(spacing: 6) {
                    Text(ui("Tabs")).foregroundStyle(.secondary)
                    Text(String(workspace.tabs.count)).monospacedDigit()
                        .foregroundColor(Palette.green).padding(.horizontal, 6).padding(.vertical, 1)
                        .background(Palette.green.opacity(0.09), in: Capsule())
                    Spacer()
                    Button {
                        search = ""
                        desktop.send("new")
                    } label: {
                        Label(ui("New Tab"), systemImage: "plus").padding(.horizontal, 7).frame(height: 26)
                    }.disabled(!desktop.canInteract)
                        .help(
                            desktop.canInteract ? ui("New Tab") + " (⌘T)" : ui("Take control to use {0}", ui("New Tab"))
                        )
                        .foregroundColor(desktop.canInteract ? Palette.green : .secondary)
                }.font(.system(size: 12, weight: .semibold)).padding(.leading, 6)
                searchField
                tabs.frame(maxHeight: .infinity)
                Divider()
                if !others.isEmpty {
                    Text(ui("Other profiles")).font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                        .padding(.leading, 7).frame(maxWidth: .infinity, alignment: .leading)
                    ScrollView {
                        LazyVStack(spacing: 2) {
                            ForEach(others) { item in profile(item) }
                        }
                    }.frame(height: min(CGFloat(others.count * 48), bounds.size.height * 0.32))
                }
                Button(action: desktop.createProfile) {
                    Label(ui("New Profile…"), systemImage: "plus")
                        .frame(maxWidth: .infinity, minHeight: 32)
                }
                .foregroundColor(Palette.green).fontWeight(.medium)
            }
            .buttonStyle(RailButton())
            .padding(.horizontal, 11).padding(.vertical, 12)
            .disabled(desktop.busy)
        }
        .frame(width: 222)
        .background(Palette.chrome)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(ui("Sidebar"))
    }
}

private struct StartPage: View {
    @ObservedObject var desktop: Desktop
    let workspace: Workspace

    var body: some View {
        ZStack {
            CardBackdrop()
            VStack(spacing: 18) {
                HStack(spacing: 10) {
                    Image(nsImage: NSApp.applicationIconImage)
                        .resizable().frame(width: 62, height: 62).accessibilityHidden(true)
                    Text("budeul").font(.system(size: 46, weight: .bold, design: .rounded))
                        .tracking(-1.4).foregroundColor(Palette.green)
                }
                Label(workspace.id, systemImage: "person.crop.circle")
                    .font(.system(size: 13, weight: .medium)).lineLimit(1).truncationMode(.middle)
                    .foregroundColor(.secondary).padding(.horizontal, 13).padding(.vertical, 6)
                    .background(Palette.surface, in: Capsule())
                    .overlay(Capsule().strokeBorder(Palette.border))
                    .accessibilityLabel(ui("Current profile") + " " + workspace.id)
                Button {
                    if desktop.canInteract {
                        desktop.browserCommand("address")
                    } else {
                        desktop.execute("take", workspace.id)
                    }
                } label: {
                    HStack(spacing: 10) {
                        if desktop.canInteract {
                            Label(ui("Enter a web address"), systemImage: "globe")
                            Spacer()
                            Text("⌘L").font(.callout).padding(.horizontal, 6).padding(.vertical, 3)
                                .background(Palette.chrome, in: RoundedRectangle(cornerRadius: 5))
                        } else {
                            Label(ui("Take Control"), systemImage: "hand.raised.fill").fontWeight(.semibold)
                        }
                    }
                    .font(.system(size: 15))
                    .foregroundColor(desktop.canInteract ? .primary : .white)
                    .padding(.horizontal, 16).frame(maxWidth: desktop.canInteract ? 370 : 240).frame(height: 46)
                    .background(
                        desktop.canInteract ? Palette.surface : Palette.action, in: RoundedRectangle(cornerRadius: 13)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 13).strokeBorder(desktop.canInteract ? Palette.border : .clear)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(RailButton())
                .padding(.top, 6)
                HStack(spacing: 7) {
                    Button(action: desktop.showWorkspaces) {
                        Label(ui("Workspaces"), systemImage: "square.grid.2x2").padding(8)
                    }.help(ui("Workspaces (⌘1)"))
                    Divider().frame(height: 16)
                    Button {
                        desktop.copyCommand(workspace)
                    } label: {
                        Label(
                            ui(desktop.copied == workspace.id ? "Copied" : "Copy MCP Command"),
                            systemImage: desktop.copied == workspace.id ? "checkmark" : "doc.on.doc"
                        )
                        .padding(8)
                    }.help(ui("Copy the local MCP command for {0}", workspace.id))
                }.buttonStyle(RailButton()).foregroundColor(.primary.opacity(0.78))
            }.frame(maxWidth: 390).padding(24).disabled(desktop.busy)
        }
    }
}

private struct Notice: View {
    let message: String
    var help = false
    var dismiss: (() -> Void)?

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: help ? "bubble.left.fill" : "exclamationmark.triangle.fill")
                .foregroundColor(help ? .orange : .red)
                .accessibilityHidden(true)
            ScrollView {
                Text(verbatim: message).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }.frame(maxHeight: 36).id(message)
            if let dismiss {
                Button(action: dismiss) {
                    Image(systemName: "xmark").frame(width: 23, height: 23)
                }.buttonStyle(RailButton()).accessibilityLabel(ui("Dismiss"))
            }
        }
        .padding(.horizontal, 15).padding(.vertical, 7)
        .background((help ? Color.orange : Color.red).opacity(0.085))
    }
}

struct WorkspacesView: View {
    @ObservedObject var desktop: Desktop

    var body: some View {
        Group {
            if desktop.showingOverview {
                Overview(desktop: desktop)
            } else if let workspace = desktop.current {
                VStack(spacing: 0) {
                    chrome(workspace)
                    Divider()
                    HStack(spacing: 0) {
                        if desktop.sidebarVisible {
                            Sidebar(desktop: desktop, workspace: workspace).id(workspace.id)
                            Divider()
                        }
                        VStack(spacing: 0) {
                            if let message = workspace.help, !message.isEmpty {
                                Notice(message: message, help: true)
                            }
                            if let failure = workspace.error ?? desktop.pageError {
                                Notice(message: ui(failure))
                            }
                            if let error = desktop.actionError {
                                Notice(message: ui(error), dismiss: { desktop.actionError = nil })
                            }
                            browser(workspace)
                        }
                    }
                }
            } else {
                VStack(spacing: 14) {
                    if desktop.failure == nil { ProgressView() }
                    Text(desktop.failure ?? desktop.activity ?? ui("Opening browser…"))
                    Button(ui("Workspaces"), action: desktop.showWorkspaces).disabled(desktop.busy)
                }
            }
        }
        .frame(minWidth: 780, maxWidth: .infinity, minHeight: 500, maxHeight: .infinity)
        .tint(Palette.green)
    }

    private func profileButton(_ workspace: Workspace) -> some View {
        let requests = desktop.otherHelpCount
        let help =
            requests == 0
            ? ""
            : ", "
                + ui(
                    requests == 1 ? "{0} other profile needs help" : "{0} other profiles need help", String(requests))
        return Button(action: desktop.showWorkspaces) {
            HStack(spacing: 8) {
                Image(systemName: "square.grid.2x2.fill").foregroundColor(Palette.green)
                Text(workspace.id).lineLimit(1).truncationMode(.middle).fontWeight(.semibold)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if requests > 0 {
                    Text(String(requests)).font(.system(size: 11, weight: .bold)).monospacedDigit()
                        .fixedSize().foregroundColor(.white)
                        .padding(.horizontal, 5).frame(minWidth: 18, minHeight: 18)
                        .background(Color(red: 0.78, green: 0.30, blue: 0.025), in: Capsule())
                }
                Image(systemName: "chevron.down").font(.caption2).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 11).frame(height: 31)
            .background(Palette.green.opacity(0.075), in: RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(RailButton())
        .accessibilityLabel(ui("Workspaces")).accessibilityValue(workspace.id + help)
        .help(ui("Workspaces (⌘1)") + help + " · " + ui("Switch profile") + " (⌥S)")
    }

    private func navigation(_ workspace: Workspace) -> some View {
        HStack(spacing: 3) {
            navigationButton("Back", "chevron.left", "back")
            navigationButton("Forward", "chevron.right", "forward")
            navigationButton("Reload", "arrow.clockwise", "reload")
            HStack(spacing: 8) {
                if desktop.navigating {
                    ProgressView().controlSize(.small).accessibilityLabel(ui("Loading page"))
                } else {
                    Image(systemName: "globe").foregroundStyle(.secondary)
                }
                AddressBar(
                    desktop: desktop, url: desktop.frame?.address ?? desktop.pendingAddress ?? "",
                    enabled: desktop.canEditAddress
                )
                .id(workspace.id).frame(maxWidth: .infinity)
                .help(ui("Enter a web address (⌘L)"))
                navigationButton("Go", "arrow.right", "navigate")
            }
            .padding(.leading, 12).padding(.trailing, 3)
            .frame(height: 33)
            .background(Palette.surface, in: Capsule())
            .overlay(
                Capsule().strokeBorder(
                    desktop.editingAddress ? Palette.green : Palette.border,
                    lineWidth: desktop.editingAddress ? 1.5 : 1)
            )
            .padding(.leading, 4)
        }.frame(height: 36)
    }

    private func chrome(_ workspace: Workspace) -> some View {
        VStack(spacing: 3) {
            if workspace.open && !desktop.sidebarVisible {
                tabBar(workspace).frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack(spacing: 8) {
                HStack(spacing: 7) {
                    Button(action: desktop.toggleSidebar) {
                        Image(systemName: "sidebar.left").font(.system(size: 15, weight: .medium))
                            .frame(width: 30, height: 30)
                    }.help(ui("Toggle sidebar (⌘⇧S)")).accessibilityLabel(ui("Toggle Sidebar"))
                    profileButton(workspace)
                }
                .frame(width: 199)
                Divider().frame(height: 20)
                // Keep the field editor and its selection when toggling the sidebar.
                if workspace.open { navigation(workspace) } else { Spacer(minLength: 0) }
                controls(workspace)
            }
            .frame(height: 36)
        }
        .padding(.horizontal, 11).padding(.vertical, 7)
        .buttonStyle(ChromeButton()).disabled(desktop.busy)
        .background(Palette.chrome)
    }

    private func controls(_ workspace: Workspace) -> some View {
        HStack(spacing: 8) {
            if let port = workspace.mcpPort {
                Text("MCP · " + String(port)).font(.system(size: 11, weight: .medium)).monospacedDigit()
                    .padding(.horizontal, 7).padding(.vertical, 5)
                    .foregroundColor(Palette.green).background(Palette.green.opacity(0.09), in: Capsule())
                    .help(ui("MCP is available on 127.0.0.1:{0}", String(port)))
            }
            if desktop.busy {
                ProgressView().controlSize(.small)
            } else {
                ProfileStatus(workspace: workspace)
            }
            if workspace.open {
                let human = workspace.control == "human"
                Button(ui(human ? "Return to Agent" : "Take Control")) {
                    desktop.execute(human ? "release" : "take", workspace.id)
                }.buttonStyle(ChromeButton(prominent: true))
            } else {
                Button(ui("Open Browser")) { desktop.execute("open", workspace.id) }
                    .buttonStyle(ChromeButton(prominent: true)).disabled(workspace.error != nil)
            }
            Menu {
                Button(ui("New Profile…"), action: desktop.createProfile)
                Button(ui("Copy MCP Command")) { desktop.copyCommand(workspace) }.disabled(workspace.error != nil)
                Divider()
                Button(ui("Close Browser")) { desktop.execute("quit", workspace.id) }.disabled(!workspace.open)
            } label: {
                Image(systemName: desktop.copied == workspace.id ? "checkmark" : "ellipsis")
                    .frame(width: 26, height: 30)
            }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
            .accessibilityLabel(ui("Workspace menu"))
        }.fixedSize(horizontal: true, vertical: false)
    }

    @ViewBuilder private func browser(_ workspace: Workspace) -> some View {
        ZStack {
            if !workspace.open {
                Button(ui("Workspaces"), action: desktop.showWorkspaces)
            } else if let frame = desktop.frame, let dialog = frame.dialog {
                SiteDialogView(
                    desktop: desktop, profile: workspace.id, tab: frame.tab, document: frame.document, dialog: dialog
                )
                .id("\(workspace.id)/\(frame.tab)/\(frame.document)/\(dialog.id)")
            } else if desktop.frame?.isStartPage == true {
                StartPage(desktop: desktop, workspace: workspace)
            } else if let frame = desktop.frame {
                PageView(desktop: desktop, frame: frame, enabled: desktop.canInteract)
                    .id("\(workspace.id)/\(frame.tab)/\(frame.document)")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityLabel(ui(desktop.canInteract ? "Interactive browser page" : "Browser preview"))
            } else if desktop.pageError == nil {
                ProgressView(ui("Loading page…")).controlSize(.small)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.board)
    }

    private func navigationButton(_ title: String, _ symbol: String, _ op: String) -> some View {
        Button {
            if op == "navigate" { desktop.navigate() } else { desktop.send(op) }
        } label: {
            Image(systemName: symbol).font(.system(size: 14, weight: .medium))
                .frame(width: 28, height: 28)
        }
        .help(desktop.canInteract ? ui(title) : ui("Take control to use {0}", ui(title)))
        .accessibilityLabel(ui(title))
        .disabled(!desktop.canInteract)
        .opacity(desktop.canInteract ? 1 : 0.5)
    }

    private func tabBar(_ workspace: Workspace) -> some View {
        let active = desktop.frame?.tab ?? workspace.activeTab?.id
        return HStack(spacing: 3) {
            ScrollViewReader { reader in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        ForEach(workspace.tabs) { tab in
                            HStack(spacing: 5) {
                                Button {
                                    desktop.send("focus", ["target": tab.id])
                                } label: {
                                    HStack(spacing: 7) {
                                        Image(systemName: "globe").foregroundColor(
                                            tab.id == active ? Palette.green : .secondary)
                                        Text(verbatim: tab.label).font(
                                            .system(size: 12, weight: tab.id == active ? .semibold : .regular)
                                        )
                                        .lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                                    }
                                }.help(tab.label)
                                Button {
                                    desktop.send("close", ["target": tab.id])
                                } label: {
                                    Image(systemName: "xmark").font(.system(size: 10, weight: .medium)).frame(width: 18)
                                        .opacity(desktop.canInteract ? 1 : 0.5)
                                }.accessibilityLabel(ui("Close tab, {0}", tab.label))
                            }
                            .disabled(!desktop.canInteract)
                            .padding(.horizontal, 9)
                            .frame(width: 198, height: 31)
                            .background(
                                tab.id == active ? Palette.surface : Color.clear, in: RoundedRectangle(cornerRadius: 9)
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 9).strokeBorder(
                                    tab.id == active ? Palette.border : .clear)
                            )
                            .accessibilityAddTraits(tab.id == active ? .isSelected : [])
                            .id(tab.id)
                        }
                    }
                }
                .frame(maxWidth: CGFloat(workspace.tabs.count * 202))
                .onChange(of: active) { tab in if let tab { reader.scrollTo(tab) } }
                .onChange(of: workspace.tabs.map(\.id)) { ids in
                    if let active, ids.contains(active) { reader.scrollTo(active) }
                }
                .onAppear { if let active { reader.scrollTo(active) } }
            }
            navigationButton("New Tab", "plus", "new")
        }
        .frame(height: 32)
    }
}
