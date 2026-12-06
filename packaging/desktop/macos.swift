// Native window for choosing the profile and passing control between a person and an agent.
// The Rust helper is the single owner of profile paths and daemon lifetime on both platforms.
import AppKit

private struct BrowserState: Decodable {
    let open: Bool
    let control: String?
    let help: String?
}

private struct HelperError: LocalizedError {
    let errorDescription: String?
}

@discardableResult
private func invoke(_ args: [String]) throws -> Data {
    let process = Process()
    process.executableURL = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/nodeul-browser-desktop")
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

private final class Desktop: NSObject, NSApplicationDelegate {
    private let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 164),
                                  styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
    private let selector = NSPopUpButton()
    private let status = NSTextField(wrappingLabelWithString: "")
    private let queue = DispatchQueue(label: "ai.nodeul.browser.profiles")
    private var working = false
    private var polling = false
    private var quitting = false
    private var id: String { selector.titleOfSelectedItem ?? "default" }
    private lazy var add = button("New Profile…", #selector(createProfile))
    private lazy var open = button("Open Browser", #selector(openProfile))
    private lazy var control = button("Take Control", #selector(toggleControl))
    private lazy var close = button("Close Browser", #selector(closeProfile))
    private var human = false

    private func button(_ title: String, _ action: Selector) -> NSButton {
        NSButton(title: title, target: self, action: action)
    }

    func applicationDidFinishLaunching(_ notice: Notification) {
        let menu = NSMenu()
        let item = NSMenuItem()
        menu.addItem(item)
        let appMenu = NSMenu()
        item.submenu = appMenu
        appMenu.addItem(withTitle: "Show Profiles", action: #selector(showProfiles), keyEquivalent: "1").target = self
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit Nodeul Browser", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        NSApp.mainMenu = menu
        window.title = "Nodeul Browser — Profiles"
        window.isReleasedWhenClosed = false
        selector.target = self
        selector.action = #selector(selectionChanged)
        selector.setAccessibilityLabel("Browser profile")
        selector.addItem(withTitle: "default")
        let row = NSStackView(views: [NSTextField(labelWithString: "Profile"), selector, add])
        let actions = NSStackView(views: [open, control, close])
        let column = NSStackView(views: [row, status, actions])
        column.orientation = .vertical
        column.alignment = .leading
        column.spacing = 14
        status.maximumNumberOfLines = 2
        let view = window.contentView!
        column.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(column)
        NSLayoutConstraint.activate([
            column.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 20),
            column.trailingAnchor.constraint(lessThanOrEqualTo: view.trailingAnchor, constant: -20),
            column.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])
        window.center()
        execute("open", "default")
        _ = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            if self?.window.isVisible == true { self?.refresh() }
        }
    }

    @objc private func showProfiles() {
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        execute("open", id)
        return false
    }

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        let menu = NSMenu()
        let profiles = menu.addItem(withTitle: "Show Profiles…", action: #selector(showProfiles), keyEquivalent: "")
        profiles.target = self
        menu.addItem(.separator())
        for profile in selector.itemTitles {
            let item = menu.addItem(withTitle: "Open " + profile, action: #selector(openFromDock(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = profile
        }
        return menu
    }

    @objc private func openFromDock(_ sender: NSMenuItem) {
        if let profile = sender.representedObject as? String { execute("open", profile) }
    }

    private func enabled(_ idle: Bool, open isOpen: Bool) {
        selector.isEnabled = idle
        add.isEnabled = idle
        open.isEnabled = idle
        close.isEnabled = idle && isOpen
        control.isEnabled = idle && isOpen
    }

    @objc private func selectionChanged() {
        enabled(true, open: false)
        status.stringValue = "Reading profile…"
        refresh()
    }

    private func refresh() {
        guard !working && !polling && !quitting else { return }
        let profile = id
        polling = true
        queue.async {
            let result = Result { try JSONDecoder().decode(BrowserState.self, from: invoke(["state", profile])) }
            DispatchQueue.main.async {
                self.polling = false
                guard !self.working && !self.quitting && self.id == profile else { return }
                switch result {
                case .failure(let error):
                    self.enabled(true, open: false)
                    self.status.stringValue = error.localizedDescription
                case .success(let state):
                    self.human = state.control == "human"
                    self.control.title = self.human ? "Return to Agent" : "Take Control"
                    self.enabled(true, open: state.open)
                    let message = self.human ? "You’re in control" : state.control == "help_requested" ? "Agent requested help" :
                        state.control == "paused" ? "Agent paused" : "Agent in control"
                    self.status.stringValue = state.open ? message : "Browser closed"
                    if let help = state.help { self.status.stringValue += " — " + help }
                }
            }
        }
    }

    private func execute(_ action: String, _ profile: String, create: Bool = false) {
        guard !working && !quitting else { return }
        working = true
        enabled(false, open: false)
        status.stringValue = action == "open" ? "Opening \(profile)…" : "Updating \(profile)…"
        let previous = id
        queue.async {
            var selection = previous
            var errors: [String] = []
            do {
                if create { try invoke(["create", profile]) }
                selection = profile
                try invoke([action, profile])
            } catch { errors.append(error.localizedDescription) }
            var profiles: [String]?
            do { profiles = try JSONDecoder().decode([String].self, from: invoke(["list"])) }
            catch { errors.append(error.localizedDescription) }
            DispatchQueue.main.async { [profiles, selection, errors] in
                self.working = false
                guard !self.quitting else { return }
                if let profiles, !profiles.isEmpty {
                    self.selector.removeAllItems()
                    self.selector.addItems(withTitles: profiles)
                    self.selector.selectItem(withTitle: selection)
                }
                self.enabled(true, open: false)
                if !errors.isEmpty {
                    self.showProfiles()
                    self.alert(errors.joined(separator: "\n"))
                }
                self.refresh()
            }
        }
    }

    private func alert(_ message: String) {
        let alert = NSAlert()
        alert.messageText = "Nodeul Browser"
        alert.informativeText = message
        alert.runModal()
    }

    @objc private func openProfile() { execute("open", id) }
    @objc private func closeProfile() { execute("quit", id) }
    @objc private func toggleControl() { execute(human ? "release" : "take", id) }
    @objc private func createProfile() {
        let dialog = NSAlert()
        dialog.messageText = "Create a browser profile"
        dialog.informativeText = "Profile ID (lowercase letters, numbers, dashes or underscores)"
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 270, height: 24))
        dialog.accessoryView = field
        dialog.window.initialFirstResponder = field
        dialog.addButton(withTitle: "Create and Open")
        dialog.addButton(withTitle: "Cancel")
        if dialog.runModal() == .alertFirstButtonReturn { execute("open", field.stringValue, create: true) }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if quitting { return .terminateLater }
        quitting = true
        queue.async {
            let result = Result { try invoke(["quit-all"]) }
            DispatchQueue.main.async {
                switch result {
                case .success:
                    sender.reply(toApplicationShouldTerminate: true)
                case .failure(let error):
                    self.quitting = false
                    self.alert(error.localizedDescription)
                    sender.reply(toApplicationShouldTerminate: false)
                    self.refresh()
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
