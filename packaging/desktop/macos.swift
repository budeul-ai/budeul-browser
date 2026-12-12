// AppKit owns the application, Dock menu and window. Profile IDs are the only targets
// passed to the Rust helper. The selected session renders inside this window.
import AppKit
import SwiftUI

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

struct Frame: Decodable {
    let tab: String
    let document: UInt64
    let url: String
    let jpeg: Data?
    let width: Double?
    let height: Double?
    let token: String?
    let dialog: SiteDialog?
    let start: Bool?
    var isStartPage: Bool { start == true }
    var address: String { isStartPage ? "" : url }
}

struct SiteDialog: Decodable, Equatable {
    enum Kind: String, Decodable { case alert, confirm, beforeunload, prompt }
    let id: UInt64
    let kind: Kind
    let message: String
}

private enum FrameReply: Decodable {
    case unchanged
    case updated(Frame)

    private enum CodingKeys: String, CodingKey { case unchanged }
    init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        if try fields.decodeIfPresent(Bool.self, forKey: .unchanged) == true {
            self = .unchanged
        } else {
            self = .updated(try Frame(from: decoder))
        }
    }
}

// Keep accepted input ordered even if the person switches away and back before
// the first helper has finished. A slow image is never ahead of a key in this FIFO.
private final class InputLane {
    let queue = DispatchQueue(label: "ai.budeul.browser.input")
    // Only touched on queue. A failed input is reported even if its UI has gone.
    private var unconfirmed = false

    func record(_ data: Data?) {
        let reply = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        // A later key-up must not erase a failed key-down in the same turn.
        if reply?["ok"] as? Bool != true { unconfirmed = true }
    }

    // Only the background session queue waits for this barrier.
    func finish() -> Bool {
        queue.sync {
            defer { unconfirmed = false }
            return !unconfirmed
        }
    }
}

// A dedicated pipe for frames and, on first input, a second pipe for the user.
private final class Bridge {
    let profile: String
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let queue: DispatchQueue
    private let lane: InputLane?
    private let lock = NSLock()
    private var retiring = false
    var fetching = false
    var dirty = false

    init(_ profile: String, lane: InputLane? = nil) throws {
        self.profile = profile
        self.lane = lane
        self.queue = lane?.queue ?? DispatchQueue(label: "ai.budeul.browser.frames")
        process.executableURL = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/budeul-browser-desktop")
        process.arguments = ["bridge", profile]
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
    }

    func stop() {
        try? input.fileHandleForWriting.close()
        if process.isRunning { process.terminate() }
    }

    // Drain already accepted text, keys and clicks against this helper's original
    // profile, tab and document. Discard pending hover, resize and navigation.
    func retire() {
        lock.withLock { retiring = true }
        queue.async { self.stop() }
    }

    func send(_ request: [String: Any], completion: @escaping (Data?) -> Void) {
        guard var data = try? JSONSerialization.data(withJSONObject: request) else { return }
        data.append(10)
        let op = request["op"] as? String
        let committed =
            op == "text" || op == "key" || op == "dialog"
            || (op == "mouse" && request["kind"] as? String != "move")
        queue.async { [self, data] in
            guard committed || !lock.withLock({ retiring }) else { return }
            let result = exchange(data)
            if committed { lane?.record(result) }
            DispatchQueue.main.async { completion(result) }
        }
    }

    private func exchange(_ data: Data) -> Data? {
        guard process.isRunning else { return nil }
        do {
            try input.fileHandleForWriting.write(contentsOf: data)
            var line = Data()
            repeat {
                // A persistent pipe has no EOF between messages. Read available bytes
                // instead of waiting for a fixed-size block that may never fill.
                let bytes = output.fileHandleForReading.availableData
                guard !bytes.isEmpty else { return nil }
                line.append(bytes)
            } while line.last != 10
            return line
        } catch {
            return nil
        }
    }
}

// Option-letter combinations can be sent directly to the input method, without
// a menu key equivalent. Match physical keys before the page or field editor sees
// them, including when a Korean input source is active.
private final class WorkspaceWindow: NSWindow {
    private func shortcut(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown, attachedSheet == nil, NSApp.modalWindow == nil,
            let desktop = delegate as? Desktop
        else { return false }
        let flags = event.modifierFlags.intersection([.option, .shift, .command, .control, .function])
        if flags.isEmpty && event.keyCode == 53 && desktop.showingOverview {
            desktop.leaveOverview()
            return true
        }
        if flags.isEmpty && event.keyCode == 53 && desktop.cancelNewTabAddress() {
            return true
        }
        if flags == .command && event.keyCode == 18 {
            if !event.isARepeat { desktop.toggleOverview() }
            return true
        }
        if flags == .option && event.keyCode == 1 {
            if !event.isARepeat { desktop.nextProfile() }
            return true
        }
        if flags == [.command, .shift] && event.keyCode == 1 {
            if !event.isARepeat { desktop.toggleSidebar() }
            return true
        }
        if flags == [.command, .shift] && event.keyCode == 0 {
            if !event.isARepeat { desktop.searchTabs() }
            return true
        }
        if event.keyCode == 48 && (flags == .control || flags == [.control, .shift]) && desktop.canInteract {
            desktop.cycleTab(backward: flags.contains(.shift))
            return true
        }
        guard flags == .command else { return false }
        let action: String
        switch event.keyCode {
        case 37: action = "address"
        case 17: action = "new"
        case 13: action = "close"
        case 15: action = "reload"
        case 33: action = "back"
        case 30: action = "forward"
        default: return false
        }
        if !event.isARepeat { desktop.browserCommand(action) }
        return true
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        shortcut(event) || super.performKeyEquivalent(with: event)
    }

    override func sendEvent(_ event: NSEvent) {
        if !shortcut(event) { super.sendEvent(event) }
    }
}

final class Desktop: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuItemValidation, ObservableObject {
    private let window = WorkspaceWindow(
        contentRect: NSRect(x: 0, y: 0, width: 1180, height: 800),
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
    @Published private(set) var showingOverview = false
    @Published private(set) var loadingPreviews = false
    @Published private(set) var previews: [String: NSImage] = [:]
    private var eligible: [String: PreviewKey] = [:]
    private var overviewGeneration = 0

    var current: Workspace? { workspaces.first { $0.id == selection } }
    var otherHelpCount: Int {
        workspaces.lazy.filter { $0.id != self.selection && $0.attention && $0.open && $0.error == nil }.count
    }
    var busy: Bool { activity != nil }

    @Published private(set) var frame: Frame?
    @Published private(set) var pageError: String?
    @Published var actionError: String?
    @Published var navigating = false
    @Published var editingAddress = false
    private(set) var pendingAddress: String?
    @Published var sidebarVisible = true
    @Published var searchProfile: String?
    @Published var promptResponse = ""
    weak var addressField: NSTextField?
    private var addressClick: (number: Int, draft: String)?
    private(set) var image: NSImage?
    private var bridge: Bridge?
    private var inputBridge: Bridge?
    private var inputLanes: [String: InputLane] = [:]
    private var lastFrame = -Double.infinity
    private var awaitingNavigationAck = false
    private var actionNumber = 0
    private var frameMissingSince: TimeInterval?
    private var epoch = 0
    private var moving = false
    private var nextMove: [String: Any]?
    // The native field owns unsubmitted text. Until the helper confirms the new
    // tab, no keystroke or URL is sent to the old page or any intervening popup.
    private struct NewTabAddress {
        let profile: String
        var createdTab: String?
        var submitted: String?
        var needsFocus = true
    }
    @Published private var newTabAddress: NewTabAddress?
    private var focusCreatedTab: String?
    private var focusAfterTake = false
    private weak var pageView: Page?
    private var pendingResize: DispatchWorkItem?
    private var pendingSize: NSSize?
    private var sentSize: NSSize?
    private var visible: Bool { window.isVisible && !window.isMiniaturized && !NSApp.isHidden }
    var ownsControl: Bool {
        !busy && current?.control == "human" && current?.open == true && frame != nil && bridge != nil
    }
    var canInteract: Bool { ownsControl && frame?.dialog == nil }
    var canEditAddress: Bool {
        canInteract
            || (newTabAddress != nil && newTabAddress?.profile == selection && current?.control == "human" && !busy)
    }

    private func cancelResize() {
        pendingResize?.cancel()
        pendingResize = nil
        pendingSize = nil
    }

    // Compare the last request, not Chromium's client width. A scrollbar may reduce
    // the reported viewport even after a successful resize.
    func fitPage(_ page: Page) {
        guard page.window === window, page.profile == selection, page.frameTab == frame?.tab,
            page.document == frame?.document
        else { return }
        if pageView !== page {
            cancelResize()
            pageView = page
        }
        guard canInteract, page.enabled, visible, window.isKeyWindow, !page.bounds.isEmpty else {
            cancelResize()
            return
        }
        // A keyboard-only navigation replaces the NSView. Focus the new page
        // once, after installation, without taking focus from an editor.
        if page.needsInitialFocus {
            page.needsInitialFocus = false
            DispatchQueue.main.async { [weak self, weak page, epoch] in
                guard let self, let page, self.epoch == epoch, self.pageView === page,
                    page.window === self.window, self.canInteract, self.window.isKeyWindow,
                    !self.editingAddress, self.window.attachedSheet == nil
                else { return }
                let focused = self.window.firstResponder
                if focused == nil || focused === self.window || focused is Page {
                    self.window.makeFirstResponder(page)
                }
            }
        }
        let size = NSSize(
            width: min(2560, max(360, page.bounds.width.rounded())),
            height: min(1600, max(240, page.bounds.height.rounded())))
        guard pendingSize != size else { return }
        cancelResize()
        guard sentSize != size else { return }
        pendingSize = size
        let work = DispatchWorkItem { [weak self, weak page, epoch] in
            guard let self, let page, self.epoch == epoch, self.pendingSize == size else { return }
            self.pendingSize = nil
            self.pendingResize = nil
            guard self.canInteract, self.visible, self.window.isKeyWindow, page.window === self.window,
                self.pageView === page, page.profile == self.selection, page.frameTab == self.frame?.tab,
                page.document == self.frame?.document
            else { return }
            self.sentSize = size
            self.send("resize", ["width": Int(size.width), "height": Int(size.height)])
        }
        pendingResize = work
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(140), execute: work)
    }

    private func clearPage(keepAddress: Bool = false) {
        cancelResize()
        addressClick = nil
        sentSize = nil
        pageView = nil
        epoch += 1
        nextMove = nil
        moving = false
        image = nil
        frame = nil
        promptResponse = ""
        pageError = nil
        if !keepAddress, let editor = addressField?.currentEditor(), editor === window.firstResponder {
            window.makeFirstResponder(nil)
        }
        frameMissingSince = nil
        lastFrame = -Double.infinity
    }

    private func disconnect() {
        searchProfile = nil
        cancelNewTabAddress()
        focusCreatedTab = nil
        focusAfterTake = false
        awaitingNavigationAck = false
        navigating = false
        pendingAddress = nil
        editingAddress = false
        inputBridge?.retire()
        inputBridge = nil
        bridge?.stop()
        bridge = nil
        clearPage()
    }

    private func syncBridge() {
        guard visible, !showingOverview, let workspace = current, workspace.open, workspace.error == nil, !busy else {
            if bridge != nil { disconnect() }
            return
        }
        guard bridge?.profile != workspace.id else { return }
        disconnect()
        do {
            bridge = try Bridge(workspace.id)
            requestFrame()
        } catch { pageError = "Could not connect to this workspace." }
    }

    private func requestFrame(afterInput: Bool = false) {
        guard visible, !busy, !awaitingNavigationAck, let bridge else { return }
        if bridge.fetching {
            if afterInput { bridge.dirty = true }
            return
        }
        guard
            afterInput
                || ProcessInfo.processInfo.systemUptime - lastFrame
                    >= (current?.control == "human" && frame?.isStartPage != true ? 0.08 : 0.48)
        else { return }
        bridge.fetching = true
        lastFrame = ProcessInfo.processInfo.systemUptime
        var request = ["op": "frame"]
        // Only a frame still on screen can be reused. Clearing it on a tab or profile
        // change also drops the token and invalidates older callbacks via epoch.
        let previous = image == nil ? nil : frame?.token
        request["previous"] = previous
        bridge.send(request) { [weak self, weak bridge, epoch] data in
            guard let self, let bridge, bridge === self.bridge else { return }
            bridge.fetching = false
            // Don't starve presentation during continuous input. Show frames for
            // the current document in order and follow up once for pending input.
            let dirty = bridge.dirty
            bridge.dirty = false
            defer {
                if dirty && bridge === self.bridge { self.requestFrame(afterInput: true) }
            }
            guard epoch == self.epoch else { return }
            guard let data else {
                self.connectionLost()
                return
            }
            let reply = try? JSONDecoder().decode(FrameReply.self, from: data)
            if reply != nil, self.navigating {
                self.pendingAddress = nil
                self.navigating = false
            }
            // An input acknowledgement alone does not authorize navigation.
            // Consume the draft once, only on the exact start page being drawn.
            var accepted: NewTabAddress?
            if let draft = self.newTabAddress {
                if case .updated(let page) = reply, page.isStartPage, page.dialog == nil,
                    draft.createdTab == page.tab, draft.profile == self.selection,
                    draft.profile == bridge.profile, self.current?.control == "human"
                {
                    accepted = draft
                    self.newTabAddress = nil
                } else {
                    self.cancelNewTabAddress()
                }
            }
            if case .unchanged = reply, previous != nil {
                self.frameMissingSince = nil
                return
            }
            if case .updated(let page) = reply, let dialog = page.dialog {
                if self.frame?.dialog != dialog || self.frame?.tab != page.tab || self.frame?.document != page.document
                {
                    self.clearPage()
                    self.frame = page
                }
                return
            }
            if case .updated(let page) = reply, page.isStartPage {
                self.frameMissingSince = nil
                if self.frame?.isStartPage != true || self.frame?.tab != page.tab
                    || self.frame?.document != page.document
                {
                    self.clearPage(keepAddress: accepted != nil || self.frame?.tab == page.tab)
                    self.frame = page
                }
                if let url = accepted?.submitted, self.window.isKeyWindow,
                    let editor = self.addressField?.currentEditor(), editor === self.window.firstResponder
                {
                    self.send("navigate", ["url": url])
                } else if let accepted, accepted.needsFocus || !self.window.isKeyWindow {
                    self.focusCreatedTab = page.tab
                }
                return
            }
            guard case .updated(let page) = reply, let jpeg = page.jpeg,
                let image = NSImage(data: jpeg), (page.width ?? 0) > 0, (page.height ?? 0) > 0
            else {
                // A tab can commit or resize while a frame is being captured.
                // Preserve the field editor for transient misses. Profile and tab
                // switches have already discarded the previous page.
                let now = ProcessInfo.processInfo.systemUptime
                let since = self.frameMissingSince ?? now
                if now - since >= 1.25 && (self.frame != nil || self.pageError == nil) {
                    let message = self.pageError ?? "The browser is not sending frames. Retrying…"
                    self.clearPage()
                    self.navigating = false
                    self.pendingAddress = nil
                    self.pageError = message
                }
                self.frameMissingSince = since
                self.lastFrame = now
                return
            }
            self.frameMissingSince = nil
            if self.frame?.tab != page.tab || self.frame?.document != page.document || self.frame?.dialog != nil {
                self.clearPage(keepAddress: self.frame?.tab == page.tab && self.frame?.dialog == nil)
                self.lastFrame = ProcessInfo.processInfo.systemUptime
            }
            self.image = image
            self.frame = page
        }
    }

    private func connectionLost() {
        disconnect()
        pageError = "Browser connection interrupted. Reconnecting…"
    }

    private var currentClick: Int? {
        guard let event = NSApp.currentEvent,
            event.type == .leftMouseDown || event.type == .leftMouseUp
        else { return nil }
        return event.eventNumber
    }

    @discardableResult
    func cancelNewTabAddress() -> Bool {
        guard newTabAddress != nil else { return false }
        newTabAddress = nil
        addressClick = nil
        if let field = addressField {
            field.abortEditing()
            field.stringValue = ""
        }
        editingAddress = false
        return true
    }

    func addressChanged() {
        // Editing after Enter supersedes the pending submission.
        if newTabAddress?.submitted != nil { newTabAddress?.submitted = nil }
    }

    private func focusOpeningAddress() {
        guard newTabAddress?.needsFocus == true, canEditAddress, window.isKeyWindow, let field = addressField else {
            return
        }
        field.stringValue = ""
        if !field.isEditable { field.isEditable = true }
        field.selectText(nil)
        if field.currentEditor() != nil { newTabAddress?.needsFocus = false }
    }

    func endAddressEditing(_ field: NSTextField) {
        if newTabAddress != nil {
            if !window.isKeyWindow && field.stringValue.isEmpty && newTabAddress?.submitted == nil {
                newTabAddress?.needsFocus = true
            } else {
                newTabAddress = nil
                field.stringValue = ""
            }
            return
        }
        // A Go click may end editing on mouse-down and invoke the action on
        // mouse-up. Only the matching click can consume that draft.
        addressClick = currentClick.map { ($0, field.stringValue) }
        field.stringValue = frame?.address ?? ""
    }

    @objc func navigate() {
        guard let field = addressField else { return }
        let draft = addressClick.flatMap { currentClick == $0.number ? $0.draft : nil }
        var url = (field.currentEditor()?.string ?? draft ?? field.stringValue)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        addressClick = nil
        guard canEditAddress, !url.isEmpty else { return }
        if !url.contains("://") && url != "about:blank" { url = "https://" + url }
        if newTabAddress != nil {
            newTabAddress?.submitted = url
            return
        }
        window.makeFirstResponder(nil)
        send("navigate", ["url": url])
    }

    func focusNewTabAddress(_ field: NSTextField) {
        if newTabAddress?.needsFocus == true {
            DispatchQueue.main.async { [weak self] in self?.focusOpeningAddress() }
            return
        }
        guard let tab = frame?.tab, canInteract else { return }
        if focusAfterTake && frame?.isStartPage != true { focusAfterTake = false }
        guard focusAfterTake || focusCreatedTab == tab else { return }
        DispatchQueue.main.async { [weak self, weak field] in
            guard let self, let field, self.focusAfterTake || self.focusCreatedTab == tab,
                self.frame?.tab == tab, self.addressField === field,
                self.canInteract, self.window.isKeyWindow
            else { return }
            field.selectText(nil)
            self.focusCreatedTab = nil
            self.focusAfterTake = false
        }
    }

    private func inputPipe(for profile: String) throws -> Bridge {
        if let inputBridge { return inputBridge }
        let lane = inputLanes[profile] ?? InputLane()
        inputLanes[profile] = lane
        let pipe = try Bridge(profile, lane: lane)
        inputBridge = pipe
        return pipe
    }

    func send(_ op: String, _ fields: [String: Any] = [:]) {
        guard ownsControl, let bridge, let frame else { return }
        if op == "dialog" {
            guard let id = fields["id"] as? UInt64, frame.dialog?.id == id else { return }
        } else if !canInteract {
            return
        }
        let move = fields["kind"] as? String == "move"
        if move && moving {
            nextMove = fields
            return
        }
        let pipe: Bridge
        do {
            pipe = try inputPipe(for: bridge.profile)
        } catch {
            actionError = "Could not start browser input."
            return
        }
        let explicit = !move && op != "resize" && fields["kind"] as? String != "up"
        if explicit {
            actionNumber += 1
            if actionError != nil && op != "mouse" && op != "scroll" { actionError = nil }
        }
        if !move { nextMove = nil }
        if move { moving = true }
        let transition = ["navigate", "new", "focus", "close", "back", "forward", "reload", "dialog"].contains(op)
        if transition {
            focusCreatedTab = nil
            focusAfterTake = false
            clearPage()
            pendingAddress = fields["url"] as? String
            navigating = true
            awaitingNavigationAck = true
            if op == "new" {
                searchProfile = nil
                newTabAddress = NewTabAddress(profile: bridge.profile)
                // This must happen inside the key or button event, not on the
                // next main-queue turn after another key may have arrived.
                focusOpeningAddress()
            }
        }
        var request = fields
        request["op"] = op
        request["tab"] = frame.tab
        request["document"] = frame.document
        pipe.send(request) { [weak self, weak pipe, epoch, actionNumber] data in
            guard let self, let pipe, pipe === self.inputBridge, self.epoch == epoch else { return }
            if transition { self.awaitingNavigationAck = false }
            guard let data else {
                self.actionError = "The last browser action could not be confirmed."
                self.connectionLost()
                return
            }
            let reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            if reply?["ok"] as? Bool != true {
                if transition {
                    self.cancelNewTabAddress()
                    self.pendingAddress = nil
                    self.navigating = false
                }
                if self.actionNumber == actionNumber && !move && op != "resize" {
                    self.actionError = reply?["error"] as? String ?? "The last browser action could not be confirmed."
                }
            } else if op == "new" {
                if let created = reply?["created_tab"] as? String, !created.isEmpty, created != frame.tab {
                    self.newTabAddress?.createdTab = created
                } else {
                    self.cancelNewTabAddress()
                }
            }
            if move {
                self.moving = false
                if let next = self.nextMove {
                    self.nextMove = nil
                    self.send("mouse", next)
                }
            } else {
                if self.frame == nil { self.refresh() }
                self.requestFrame(afterInput: true)
            }
        }
    }

    // The card grid is immediately usable. Only this explicit transition asks for
    // pictures. A slow or missing preview never delays a profile action.
    @objc func showWorkspaces() {
        guard !busy else { return }
        bringWindowForward()
        guard !showingOverview else { return }
        disconnect()
        showingOverview = true
        overviewGeneration += 1
        for workspace in workspaces { eligible[workspace.id] = workspace.previewKey }
        guard !eligible.isEmpty else { return }
        loadingPreviews = true
        let generation = overviewGeneration
        DispatchQueue.global(qos: .userInitiated).async {
            let shots = try? JSONDecoder().decode([String: Thumbnail].self, from: invoke(["overview"]))
            let live = try? readWorkspaces()
            DispatchQueue.main.async {
                guard self.showingOverview, self.overviewGeneration == generation else { return }
                self.loadingPreviews = false
                guard let shots, let live else { return }
                var images: [String: NSImage] = [:]
                for workspace in live {
                    guard let key = self.eligible[workspace.id], key == workspace.previewKey,
                        let shot = shots[workspace.id], key.tab.id == shot.id, key.tab.title == shot.title
                    else { continue }
                    images[workspace.id] = NSImage(data: shot.jpeg)
                }
                self.previews = images
            }
        }
    }

    private func clearOverview() {
        guard showingOverview else { return }
        showingOverview = false
        loadingPreviews = false
        overviewGeneration += 1
        eligible.removeAll()
        previews.removeAll()
    }

    func leaveOverview() {
        clearOverview()
        syncBridge()
    }

    @objc func toggleOverview() {
        if showingOverview { leaveOverview() } else { showWorkspaces() }
    }

    func selectProfile(_ id: String) {
        guard !busy, let row = workspaces.first(where: { $0.id == id }) else { return }
        clearOverview()
        if selection != id {
            actionError = nil
            disconnect()
        }
        selection = id
        if !row.open && row.error == nil { execute("open", id) } else { syncBridge() }
    }

    var nextOpen: String? {
        let available = workspaces.filter { $0.open && $0.error == nil && $0.id != selection }
        return (available.first { $0.id > (selection ?? "") } ?? available.first)?.id
    }

    @objc func nextProfile() {
        guard !busy, let id = nextOpen else { return }
        selectProfile(id)
    }

    @objc func toggleSidebar() {
        guard !showingOverview, !busy else { return }
        searchProfile = nil
        sidebarVisible.toggle()
    }

    @objc func searchTabs() {
        guard !showingOverview, !busy, current != nil else { return }
        sidebarVisible = true
        searchProfile = selection
    }

    func cycleTab(backward: Bool) {
        guard canInteract, let tabs = current?.tabs, tabs.count > 1,
            let index = tabs.firstIndex(where: { $0.id == frame?.tab })
        else { return }
        let next = (index + (backward ? tabs.count - 1 : 1)) % tabs.count
        send("focus", ["target": tabs[next].id])
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        if item.action == #selector(nextProfile) { return window.isKeyWindow && !busy && nextOpen != nil }
        if item.action == #selector(toggleSidebar) || item.action == #selector(searchTabs) {
            return window.isKeyWindow && !showingOverview && !busy
        }
        if item.action == #selector(browserAction(_:)) {
            let address = item.representedObject as? String == "address"
            return window.isKeyWindow && (address ? canEditAddress : canInteract)
        }
        return true
    }

    @objc private func browserAction(_ item: NSMenuItem) {
        if let op = item.representedObject as? String { browserCommand(op) }
    }

    func browserCommand(_ op: String) {
        if op == "address" && canEditAddress {
            addressField?.selectText(nil)
            return
        }
        guard canInteract else { return }
        switch op {
        case "close":
            if let tab = frame?.tab { send("close", ["target": tab]) }
        default: send(op)
        }
    }

    private func browserMenu() -> NSMenu {
        let browser = NSMenu(title: ui("Browser"))
        for (name, key, op) in [
            ("Open Location…", "l", "address"), ("New Tab", "t", "new"), ("Close Tab", "w", "close"),
            ("Reload", "r", "reload"), ("Back", "[", "back"), ("Forward", "]", "forward"),
        ] {
            let item = browser.addItem(withTitle: ui(name), action: #selector(browserAction(_:)), keyEquivalent: key)
            item.target = self
            item.representedObject = op
        }
        browser.addItem(.separator())
        let next = browser.addItem(
            withTitle: ui("Next Open Profile"), action: #selector(nextProfile), keyEquivalent: "s")
        next.keyEquivalentModifierMask = .option
        next.target = self
        let sidebar = browser.addItem(
            withTitle: ui("Toggle Sidebar"), action: #selector(toggleSidebar), keyEquivalent: "s")
        sidebar.keyEquivalentModifierMask = [.command, .shift]
        sidebar.target = self
        let search = browser.addItem(withTitle: ui("Search tabs"), action: #selector(searchTabs), keyEquivalent: "a")
        search.keyEquivalentModifierMask = [.command, .shift]
        search.target = self
        return browser
    }

    // Preserve AppKit's title-bar controls, including the system sharing
    // indicator. These commands also work when the controls are obscured.
    private func windowMenu() -> NSMenu {
        let menu = NSMenu(title: ui("Window"))
        menu.addItem(withTitle: ui("Minimize"), action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        menu.addItem(withTitle: ui("Zoom"), action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        let full = menu.addItem(
            withTitle: ui("Toggle Full Screen"), action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f")
        full.keyEquivalentModifierMask = [.control, .command]
        let close = menu.addItem(
            withTitle: ui("Close Window"), action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        close.keyEquivalentModifierMask = [.command, .shift]
        menu.addItem(.separator())
        menu.addItem(withTitle: ui("Show Browser Window"), action: #selector(bringWindowForward), keyEquivalent: "")
            .target = self
        return menu
    }

    func applicationDidFinishLaunching(_ notice: Notification) {
        let menu = NSMenu()
        let item = NSMenuItem()
        menu.addItem(item)
        let appMenu = NSMenu()
        item.submenu = appMenu
        appMenu.addItem(withTitle: ui("Show Workspaces"), action: #selector(toggleOverview), keyEquivalent: "1")
            .target =
            self
        appMenu.addItem(.separator())
        appMenu.addItem(
            withTitle: ui("Quit budeul Browser"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let edit = NSMenu(title: ui("Edit"))
        menu.addItem(withTitle: ui("Edit"), action: nil, keyEquivalent: "").submenu = edit
        edit.addItem(withTitle: ui("Cut"), action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: ui("Copy"), action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: ui("Paste"), action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: ui("Select All"), action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        menu.addItem(withTitle: ui("Browser"), action: nil, keyEquivalent: "").submenu = browserMenu()
        let windows = windowMenu()
        menu.addItem(withTitle: windows.title, action: nil, keyEquivalent: "").submenu = windows
        NSApp.mainMenu = menu
        NSApp.windowsMenu = windows
        window.title = "budeul Browser — Workspaces"
        window.delegate = self
        window.isReleasedWhenClosed = false
        let content = NSHostingView(rootView: WorkspacesView(desktop: self))
        content.sizingOptions = [.minSize]
        window.contentView = content
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        execute("open", "default")
        _ = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            if self?.visible == true { self?.refresh() }
        }
        _ = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            self?.requestFrame()
        }
    }

    @objc private func bringWindowForward() {
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        refresh()
    }

    func windowWillClose(_ notification: Notification) {
        clearOverview()
        disconnect()
    }
    func windowWillMiniaturize(_ notification: Notification) {
        clearOverview()
        cancelResize()
    }
    func windowDidResignKey(_ notification: Notification) {
        cancelResize()
        if newTabAddress != nil {
            let draft = addressField?.currentEditor()?.string ?? addressField?.stringValue ?? ""
            if draft.isEmpty && newTabAddress?.submitted == nil {
                newTabAddress?.needsFocus = true
            } else {
                cancelNewTabAddress()
            }
        }
    }
    func windowDidBecomeKey(_ notification: Notification) {
        // The first frame of a new tab can arrive while another window has focus.
        // An unchanged frame won't cause SwiftUI to update the address field again.
        if let addressField { focusNewTabAddress(addressField) }
        if let pageView { fitPage(pageView) }
    }
    func windowDidDeminiaturize(_ notification: Notification) { refresh() }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        bringWindowForward()
        return false
    }

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let show = menu.addItem(withTitle: ui("Show Workspaces…"), action: #selector(showWorkspaces), keyEquivalent: "")
        show.target = self
        menu.addItem(.separator())
        for workspace in workspaces {
            let item = menu.addItem(
                withTitle: ui("Open {0}", workspace.id), action: #selector(openFromDock(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = workspace.id
            item.isEnabled = !busy && workspace.error == nil
        }
        return menu
    }

    @objc private func openFromDock(_ sender: NSMenuItem) {
        bringWindowForward()
        if let profile = sender.representedObject as? String {
            selectProfile(profile)
        }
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
        defer { syncBridge() }
        switch result {
        case .failure(let error):
            eligible.removeAll()
            previews.removeAll()
            workspaces = []
            failure = error.localizedDescription
        case .success(let rows):
            if failure != nil { failure = nil }
            let held = current?.control == "human"
            if showingOverview {
                // Drop the image permanently on ownership or active-tab changes,
                // even if the profile comes back before the helper answers.
                for (id, key) in eligible where rows.first(where: { $0.id == id })?.previewKey != key {
                    eligible[id] = nil
                    previews[id] = nil
                }
            }
            if workspaces != rows { workspaces = rows }
            let target = rows.contains { $0.id == preferred } ? preferred : rows.first?.id
            if selection != target { selection = target }
            if newTabAddress != nil && (current?.control != "human" || current?.id != newTabAddress?.profile) {
                cancelNewTabAddress()
            }
            if held && current?.control != "human" { promptResponse = "" }
        }
    }

    func execute(_ action: String, _ profile: String, create: Bool = false) {
        guard !busy else { return }
        if create, let issue = creationIssue(profile) {
            alert(issue)
            return
        }
        if !create && workspaces.contains(where: { $0.id == profile && $0.error != nil }) { return }
        clearOverview()
        if action == "release", let page = window.firstResponder as? Page, page.hasMarkedText() {
            page.unmarkText()
        }
        let outgoing = action == "release" || action == "quit" ? inputLanes[profile] : nil
        actionError = nil
        disconnect()
        let previous = selection
        activity = action == "open" ? ui("Opening {0}…", profile) : ui("Updating {0}…", profile)
        queue.async {
            let confirmed = outgoing?.finish() ?? true
            var selection = previous
            var failure: String?
            do {
                if create { try invoke(["create", profile]) }
                selection = profile
                try invoke([action, profile])
            } catch { failure = error.localizedDescription }
            let result = Result { try readWorkspaces() }
            DispatchQueue.main.async { [selection, failure] in
                guard !self.quitting else { return }
                self.activity = nil
                self.update(result, preferred: selection)
                if !confirmed {
                    self.actionError =
                        profile + " · " + ui("Some input could not be confirmed. Check the page before continuing.")
                }
                if action == "take" && failure == nil && self.current?.control == "human" {
                    self.focusAfterTake = true
                }
                if let failure {
                    self.bringWindowForward()
                    self.alert(failure)
                }
            }
        }
    }

    private func alert(_ message: String) {
        let alert = NSAlert()
        alert.messageText = "budeul Browser"
        alert.informativeText = ui(message.trimmingCharacters(in: .whitespacesAndNewlines))
        alert.runModal()
    }

    private func creationIssue(_ id: String) -> String? {
        guard id.range(of: #"\A[a-z0-9][a-z0-9_-]{0,39}\z"#, options: .regularExpression) != nil else {
            return ui(
                "Start with a lowercase letter or digit. Use up to 40 lowercase letters, digits, dashes or underscores."
            )
        }
        if workspaces.contains(where: { $0.id == id }) { return ui("This profile ID is already in use.") }
        return nil
    }

    func createProfile() {
        let dialog = NSAlert()
        dialog.messageText = ui("New Profile")
        dialog.informativeText = creationIssue("") ?? ""
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 270, height: 24))
        field.placeholderString = ui("Profile ID, e.g. work")
        field.setAccessibilityLabel(ui("Profile ID"))
        dialog.accessoryView = field
        dialog.window.initialFirstResponder = field
        let submit = dialog.addButton(withTitle: ui("Create and Open"))
        submit.isEnabled = false
        dialog.addButton(withTitle: ui("Cancel"))
        let observer = NotificationCenter.default.addObserver(
            forName: NSControl.textDidChangeNotification, object: field, queue: .main
        ) { _ in
            let issue = self.creationIssue(field.stringValue)
            submit.isEnabled = issue == nil
            dialog.informativeText = issue ?? ui("This profile will have its own tabs and sign-ins.")
        }
        defer { NotificationCenter.default.removeObserver(observer) }
        if dialog.runModal() == .alertFirstButtonReturn { execute("open", field.stringValue, create: true) }
    }

    private var copyNumber = 0

    func copyCommand(_ workspace: Workspace) {
        let board = NSPasteboard.general
        board.clearContents()
        guard board.setString(workspace.command, forType: .string) else { return }
        copied = workspace.id
        copyNumber += 1
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self, copyNumber] in
            guard let self, self.copyNumber == copyNumber else { return }
            self.copied = nil
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if quitting { return .terminateLater }
        quitting = true
        clearOverview()
        disconnect()
        activity = ui("Closing browser windows…")
        let outgoing = Array(inputLanes.values)
        queue.async {
            for lane in outgoing { _ = lane.finish() }
            let result = Result { try invoke(["quit-all"]) }
            DispatchQueue.main.async {
                switch result {
                case .success:
                    sender.reply(toApplicationShouldTerminate: true)
                case .failure(let error):
                    self.quitting = false
                    self.activity = nil
                    sender.reply(toApplicationShouldTerminate: false)
                    self.bringWindowForward()
                    self.alert(error.localizedDescription)
                }
            }
        }
        return .terminateLater
    }
}

@main
private enum BudeulBrowser {
    static func main() {
        signal(SIGPIPE, SIG_IGN)
        let application = NSApplication.shared
        let desktop = Desktop()
        application.delegate = desktop
        application.setActivationPolicy(.regular)
        withExtendedLifetime(desktop) { application.run() }
    }
}
