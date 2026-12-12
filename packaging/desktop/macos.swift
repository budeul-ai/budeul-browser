// AppKit owns the application, Dock menu and window. Profile IDs are the only targets
// passed to the Rust helper, even when another Chromium window has focus.
import AppKit
import SwiftUI

private struct Workspace: Decodable, Equatable, Identifiable {
    struct Tab: Decodable, Equatable, Identifiable {
        let id: String
        let title: String
        let active: Bool
    }

    let profile: String
    let open: Bool
    let control: String?
    let help: String?
    let tabs: [Tab]
    let error: String?

    var id: String { profile }
    var command: String { "budeul-browser --profile \(profile) mcp" }
    var status: (text: String, symbol: String, color: Color) {
        if error != nil { return ("Unavailable", "exclamationmark.triangle.fill", .red) }
        if !open { return ("Browser closed", "circle", .secondary) }
        switch control {
        case "help_requested": return ("Help requested", "exclamationmark.bubble.fill", .orange)
        case "human": return ("You’re in control", "person.fill", .accentColor)
        case "paused": return ("Agent paused", "pause.circle.fill", .secondary)
        default: return ("Agent in control", "checkmark.circle.fill", .green)
        }
    }
}

private struct HelperError: LocalizedError {
    let errorDescription: String?
}

@discardableResult
private func invoke(_ args: [String]) throws -> Data {
    let process = Process()
    process.executableURL = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/budeul-browser-desktop")
    process.arguments = args
    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = pipe
    try process.run()
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    guard process.terminationStatus == 0 else {
        throw HelperError(errorDescription: String(decoding: data, as: UTF8.self))
    }
    return data
}

private func readWorkspaces() throws -> [Workspace] {
    try JSONDecoder().decode([Workspace].self, from: invoke(["workspaces"]))
}

private struct WorkspacesView: View {
    @ObservedObject var desktop: Desktop

    var body: some View {
        HStack(spacing: 0) {
            sidebar.frame(width: 208).background(.bar)
            Divider()
            VStack(alignment: .leading, spacing: 16) {
                if let workspace = desktop.current {
                    details(workspace)
                } else {
                    Text(desktop.failure ?? desktop.activity ?? "Create a profile to open a workspace.")
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            .padding(22)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(minWidth: 704, minHeight: 420)
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Profiles").font(.headline).foregroundStyle(.secondary)
                .padding(.horizontal, 18).padding(.vertical, 14)
            ScrollViewReader { scroll in
                List(desktop.workspaces, selection: desktop.profileSelection) { workspace in
                    let status = workspace.status
                    HStack(spacing: 10) {
                        Image(systemName: status.symbol)
                            .font(.title3).foregroundStyle(status.color)
                            .frame(width: 20).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(workspace.id).fontWeight(.medium)
                                .lineLimit(1).truncationMode(.middle)
                            Text(status.text).font(.caption)
                                .fontWeight(workspace.control == "help_requested" ? .bold : .regular)
                                .foregroundStyle(workspace.control == "help_requested" ? .primary : .secondary)
                        }
                    }
                    .padding(.vertical, 5)
                    .help(workspace.id)
                    .accessibilityElement(children: .combine)
                    .tag(workspace.id)
                }
                .listStyle(.sidebar)
                .scrollContentBackground(.hidden)
                .accessibilityLabel("Profiles")
                .disabled(desktop.busy)
                .onChange(of: desktop.selection) { id in
                    if let id { scroll.scrollTo(id) }
                }
            }
            Divider()
            Button(action: desktop.createProfile) {
                Label("New Profile…", systemImage: "plus")
                    .frame(maxWidth: .infinity)
            }
            .disabled(desktop.busy || desktop.failure != nil)
            .padding(14)
        }
    }

    @ViewBuilder private func details(_ workspace: Workspace) -> some View {
        let status = workspace.status
        VStack(alignment: .leading, spacing: 6) {
            Text(workspace.id).font(.title).fontWeight(.semibold)
                .lineLimit(1).truncationMode(.middle).help(workspace.id)
                .accessibilityLabel("Workspace \(workspace.id)")
            HStack(spacing: 6) {
                if desktop.busy {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: status.symbol).foregroundStyle(status.color)
                        .accessibilityHidden(true)
                }
                Text(desktop.activity ?? status.text).foregroundStyle(.secondary)
                    .lineLimit(1).truncationMode(.middle)
            }
        }
        if let message = workspace.error ?? workspace.help {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: workspace.error == nil ? "bubble.left.fill" : "exclamationmark.triangle.fill")
                    .foregroundStyle(workspace.error == nil ? Color.orange : Color.red)
                    .accessibilityHidden(true)
                ScrollView {
                    Text(message).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 52)
                .id(message)
            }
            .padding(10)
            .background((workspace.error == nil ? Color.orange : Color.red).opacity(0.10),
                        in: RoundedRectangle(cornerRadius: 8))
        }
        HStack(spacing: 10) {
            Button(workspace.open ? "Show Browser" : "Open Browser") {
                desktop.execute(workspace.open ? "focus" : "open", workspace.id)
            }
            .buttonStyle(.borderedProminent)
            Button(workspace.control == "human" ? "Return to Agent" : "Take Control") {
                desktop.execute(workspace.control == "human" ? "release" : "take", workspace.id)
            }
            .disabled(!workspace.open)
            Spacer(minLength: 0)
            Button("Close Browser") { desktop.execute("quit", workspace.id) }
                .disabled(!workspace.open)
        }
        .disabled(desktop.busy || workspace.error != nil)

        VStack(alignment: .leading, spacing: 8) {
            Text("Open tabs").font(.headline)
            tabs(workspace)
                .id(workspace.id)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Color(nsColor: .controlBackgroundColor))
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color(nsColor: .separatorColor)))
        }
        HStack(spacing: 10) {
            Text(workspace.command).font(.system(.caption, design: .monospaced))
                .lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                .help(workspace.command)
            Spacer(minLength: 0)
            let copied = desktop.copied == workspace.id
            Button { desktop.copyCommand(workspace) } label: {
                Label("Copy MCP Command", systemImage: copied ? "checkmark" : "doc.on.doc")
            }
            .accessibilityValue(copied ? "Copied" : "")
            .fixedSize()
            .disabled(desktop.busy || workspace.error != nil)
        }
    }

    @ViewBuilder private func tabs(_ workspace: Workspace) -> some View {
        if workspace.tabs.isEmpty {
            Text(workspace.error == nil ? "No open tabs" : "Tabs unavailable").foregroundStyle(.secondary)
        } else {
            List(workspace.tabs) { tab in
                HStack(spacing: 10) {
                    Image(systemName: "globe").foregroundStyle(.secondary).accessibilityHidden(true)
                    Text(tab.title.isEmpty ? "Untitled" : tab.title)
                        .lineLimit(1).truncationMode(.tail)
                    Spacer(minLength: 0)
                    if tab.active {
                        Text("Active").font(.caption).fontWeight(.semibold)
                            .foregroundColor(.accentColor).fixedSize()
                    }
                }
                .padding(.vertical, 4)
                .help(tab.title)
                .accessibilityElement(children: .combine)
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .accessibilityLabel("Open tabs")
        }
    }
}

private final class Desktop: NSObject, NSApplicationDelegate, ObservableObject {
    private let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 740, height: 450),
                                  styleMask: [.titled, .closable, .miniaturizable, .resizable],
                                  backing: .buffered, defer: false)
    private let queue = DispatchQueue(label: "ai.budeul.browser.profiles")
    private var polling = false
    private var quitting = false
    @Published private(set) var workspaces: [Workspace] = []
    @Published private(set) var activity: String?
    @Published private(set) var failure: String?
    @Published private(set) var copied: String?
    @Published private(set) var selection: String? = "default"

    var current: Workspace? { workspaces.first { $0.id == selection } }
    var busy: Bool { activity != nil }

    // Ignore transient deselection when the list updates or the user clicks its empty area.
    var profileSelection: Binding<String?> {
        Binding(get: { self.selection }, set: { id in
            if !self.busy, let id, self.workspaces.contains(where: { $0.id == id }) {
                self.selection = id
            }
        })
    }

    func applicationDidFinishLaunching(_ notice: Notification) {
        let menu = NSMenu()
        let item = NSMenuItem()
        menu.addItem(item)
        let appMenu = NSMenu()
        item.submenu = appMenu
        appMenu.addItem(withTitle: "Show Workspaces", action: #selector(showWorkspaces), keyEquivalent: "1").target = self
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit Budeul Browser", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let edit = NSMenu(title: "Edit")
        menu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        NSApp.mainMenu = menu
        window.title = "Budeul Browser — Workspaces"
        window.isReleasedWhenClosed = false
        let content = NSHostingView(rootView: WorkspacesView(desktop: self))
        content.sizingOptions = [.minSize]
        window.contentView = content
        window.center()
        window.orderFront(nil)
        execute("open", "default")
        _ = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            if self?.window.isVisible == true { self?.refresh() }
        }
    }

    @objc private func showWorkspaces() {
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        refresh()
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if let current, current.error == nil {
            execute("open", current.id)
        } else {
            showWorkspaces()
        }
        return false
    }

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let show = menu.addItem(withTitle: "Show Workspaces…", action: #selector(showWorkspaces), keyEquivalent: "")
        show.target = self
        menu.addItem(.separator())
        for workspace in workspaces {
            let item = menu.addItem(withTitle: "Open " + workspace.id, action: #selector(openFromDock(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = workspace.id
            item.isEnabled = !busy && workspace.error == nil
        }
        return menu
    }

    @objc private func openFromDock(_ sender: NSMenuItem) {
        if let profile = sender.representedObject as? String { execute("open", profile) }
    }

    private func refresh() {
        guard !busy && !polling else { return }
        polling = true
        queue.async {
            let result = Result { try readWorkspaces() }
            DispatchQueue.main.async {
                self.polling = false
                // An action queued after this read supplies its own newer snapshot.
                guard !self.busy else { return }
                self.update(result, preferred: self.selection)
            }
        }
    }

    private func update(_ result: Result<[Workspace], Error>, preferred: String?) {
        switch result {
        case .failure(let error):
            workspaces = []
            failure = error.localizedDescription
        case .success(let rows):
            if failure != nil { failure = nil }
            if workspaces != rows { workspaces = rows }
            let target = rows.contains { $0.id == preferred } ? preferred : rows.first?.id
            if selection != target { selection = target }
        }
    }

    func execute(_ action: String, _ profile: String, create: Bool = false) {
        guard !busy else { return }
        if !create && workspaces.contains(where: { $0.id == profile && $0.error != nil }) { return }
        let previous = selection
        activity = action == "open" ? "Opening \(profile)…" : "Updating \(profile)…"
        queue.async {
            var selection = previous
            var failure: String?
            do {
                if create { try invoke(["create", profile]) }
                selection = profile
                try invoke([action, profile])
                if action == "take" { try invoke(["focus", profile]) }
            } catch { failure = error.localizedDescription }
            let result = Result { try readWorkspaces() }
            DispatchQueue.main.async { [selection, failure] in
                guard !self.quitting else { return }
                self.update(result, preferred: selection)
                self.activity = nil
                if let failure {
                    self.showWorkspaces()
                    self.alert(failure)
                }
            }
        }
    }

    private func alert(_ message: String) {
        let alert = NSAlert()
        alert.messageText = "Budeul Browser"
        alert.informativeText = message
        alert.runModal()
    }

    func createProfile() {
        let dialog = NSAlert()
        dialog.messageText = "Create a browser profile"
        dialog.informativeText = "Use 1–40 lowercase letters, numbers, dashes or underscores. Start with a letter or number."
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 270, height: 24))
        field.placeholderString = "Profile ID, e.g. work"
        field.setAccessibilityLabel("Profile ID")
        dialog.accessoryView = field
        dialog.window.initialFirstResponder = field
        dialog.addButton(withTitle: "Create and Open")
        dialog.addButton(withTitle: "Cancel")
        if dialog.runModal() == .alertFirstButtonReturn { execute("open", field.stringValue, create: true) }
    }

    func copyCommand(_ workspace: Workspace) {
        let board = NSPasteboard.general
        board.clearContents()
        guard board.setString(workspace.command, forType: .string) else { return }
        copied = workspace.id
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            if self.copied == workspace.id { self.copied = nil }
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if quitting { return .terminateLater }
        quitting = true
        activity = "Closing browser windows…"
        queue.async {
            let result = Result { try invoke(["quit-all"]) }
            DispatchQueue.main.async {
                switch result {
                case .success:
                    sender.reply(toApplicationShouldTerminate: true)
                case .failure(let error):
                    self.quitting = false
                    self.activity = nil
                    sender.reply(toApplicationShouldTerminate: false)
                    self.showWorkspaces()
                    self.alert(error.localizedDescription)
                }
            }
        }
        return .terminateLater
    }
}

let application = NSApplication.shared
private let desktop = Desktop()
application.delegate = desktop
application.setActivationPolicy(.regular)
application.run()
