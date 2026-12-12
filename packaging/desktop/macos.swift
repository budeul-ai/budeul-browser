// AppKit owns the application, Dock menu and window. Profile IDs are the only targets
// passed to the Rust helper. The selected session renders inside this window.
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

private struct Frame: Decodable {
    let tab: String
    let document: UInt64
    let url: String
    let jpeg: Data?
    let width: Double?
    let height: Double?
    let token: String?
    let dialog: SiteDialog?
}

private struct SiteDialog: Decodable, Equatable {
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

// One private FIFO per selection. Closing a bridge also invalidates replies already
// dispatched to the main thread. Only the serial queue reads and writes the pipe.
private final class Bridge {
    let profile: String
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let queue = DispatchQueue(label: "ai.budeul.browser.bridge")
    var fetching = false

    init(_ profile: String) throws {
        self.profile = profile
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

    // On hand-back, finish the user's last committed text and clicks before releasing
    // control. Profile switches and closing the app instead stop the pipe immediately.
    func finishInput() {
        queue.sync { stop() }
    }

    func send(_ request: [String: Any], completion: @escaping (Data?) -> Void) {
        guard var data = try? JSONSerialization.data(withJSONObject: request) else { return }
        data.append(10)
        queue.async { [weak self, data] in
            guard let self, self.process.isRunning else {
                DispatchQueue.main.async { completion(nil) }
                return
            }
            do {
                try self.input.fileHandleForWriting.write(contentsOf: data)
                var line = Data()
                repeat {
                    // A persistent pipe has no EOF between messages. Read available bytes
                    // instead of waiting for a fixed-size block that may never fill.
                    let bytes = self.output.fileHandleForReading.availableData
                    guard !bytes.isEmpty else { throw CocoaError(.fileReadUnknown) }
                    line.append(bytes)
                } while line.last != 10
                DispatchQueue.main.async { [line] in completion(line) }
            } catch {
                DispatchQueue.main.async { completion(nil) }
            }
        }
    }
}

private struct PageView: NSViewRepresentable {
    let desktop: Desktop
    let frame: Frame?
    let enabled: Bool
    func makeNSView(context: Context) -> Page { Page() }
    func updateNSView(_ page: Page, context: Context) {
        page.desktop = desktop
        page.profile = desktop.selection
        page.enabled = enabled
        if !enabled || frame?.tab != page.frameTab || frame?.document != page.document { page.clearInput() }
        page.frameTab = frame?.tab
        page.document = frame?.document
        page.size = NSSize(width: frame?.width ?? 0, height: frame?.height ?? 0)
        page.image = desktop.image
        page.needsDisplay = true
        desktop.fitPage(page)
    }
}

// A flipped view keeps pointer and wheel positions in the same coordinate system as
// Chromium. Only committed text is forwarded, including composed Hangul input.
private final class Page: NSView, NSTextInputClient {
    weak var desktop: Desktop?
    var profile: String?
    var enabled = false
    var frameTab: String?
    var document: UInt64?
    var size = NSSize.zero
    var image: NSImage?
    private var pressed = false
    private var marked = ""
    private var cursor = NSPoint.zero
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { enabled }
    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        desktop?.fitPage(self)
    }
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { desktop?.fitPage(self) }
    }
    private var area: NSRect {
        guard size.width > 0 && size.height > 0 else { return .zero }
        let factor = min(bounds.width / size.width, bounds.height / size.height)
        let w = size.width * factor
        let h = size.height * factor
        return NSRect(x: (bounds.width - w) / 2, y: (bounds.height - h) / 2, width: w, height: h)
    }

    override func draw(_ dirtyRect: NSRect) {
        image?.draw(in: area, from: .zero, operation: .copy, fraction: 1, respectFlipped: true, hints: nil)
        if !marked.isEmpty {
            marked.draw(
                at: cursor,
                withAttributes: [
                    .backgroundColor: NSColor.controlBackgroundColor,
                    .foregroundColor: NSColor.labelColor, .underlineStyle: NSUnderlineStyle.single.rawValue,
                ])
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for old in trackingAreas { removeTrackingArea(old) }
        addTrackingArea(
            NSTrackingArea(rect: .zero, options: [.activeInKeyWindow, .inVisibleRect, .mouseMoved], owner: self))
    }

    private func send(_ op: String, _ fields: [String: Any]) {
        guard enabled, desktop?.selection == profile, frameTab == desktop?.frame?.tab,
            document == desktop?.frame?.document
        else { return }
        desktop?.send(op, fields)
    }

    private func pointer(_ event: NSEvent, _ kind: String) {
        let point = convert(event.locationInWindow, from: nil)
        let rect = area
        guard enabled, !rect.isEmpty, rect.contains(point) || (kind == "up" && pressed) else { return }
        let x = min(size.width - 1, max(0, (point.x - rect.minX) * size.width / rect.width))
        let y = min(size.height - 1, max(0, (point.y - rect.minY) * size.height / rect.height))
        if kind == "scroll" {
            let scale: CGFloat = event.hasPreciseScrollingDeltas ? -1 : -40
            send("scroll", ["x": x, "y": y, "dx": scale * event.scrollingDeltaX, "dy": scale * event.scrollingDeltaY])
            return
        }
        if kind == "down" {
            if hasMarkedText() {
                unmarkText()
                inputContext?.discardMarkedText()
            }
            window?.makeFirstResponder(self)
            cursor = point
            pressed = true
        }
        if kind == "up" {
            guard pressed else { return }
            pressed = false
        }
        send(
            "mouse",
            [
                "x": x, "y": y, "kind": kind, "buttons": pressed ? 1 : 0,
                "count": kind == "move" ? 1 : min(2, max(1, event.clickCount)),
            ])
    }

    override func mouseDown(with event: NSEvent) { pointer(event, "down") }
    override func mouseUp(with event: NSEvent) { pointer(event, "up") }
    override func mouseDragged(with event: NSEvent) { pointer(event, "move") }
    override func mouseMoved(with event: NSEvent) { pointer(event, "move") }
    override func scrollWheel(with event: NSEvent) { pointer(event, "scroll") }

    private static let keys: [UInt16: String] = [
        36: "Enter", 76: "Enter", 48: "Tab", 51: "Backspace", 53: "Escape", 117: "Delete",
        123: "ArrowLeft", 124: "ArrowRight", 125: "ArrowDown", 126: "ArrowUp",
        115: "Home", 119: "End", 116: "PageUp", 121: "PageDown",
    ]

    override func keyDown(with event: NSEvent) {
        guard enabled else { return }
        let flags = event.modifierFlags
        let modifiers =
            (flags.contains(.option) ? 1 : 0) + (flags.contains(.control) ? 2 : 0)
            + (flags.contains(.command) ? 4 : 0) + (flags.contains(.shift) ? 8 : 0)
        if !hasMarkedText(), let key = Self.keys[event.keyCode] {
            send("key", ["key": key, "modifiers": modifiers])
        } else if modifiers & 6 != 0, let key = event.charactersIgnoringModifiers {
            send("key", ["key": key, "modifiers": modifiers])
        } else {
            interpretKeyEvents([event])
        }
    }

    override func resignFirstResponder() -> Bool {
        if hasMarkedText() { unmarkText() }
        return super.resignFirstResponder()
    }

    // An input method may commit a syllable and deliver the key which ended the
    // composition as a separate command in the same keyDown.
    override func doCommand(by selector: Selector) {
        switch selector {
        case #selector(insertNewline(_:)): send("key", ["key": "Enter", "modifiers": 0])
        case #selector(insertTab(_:)): send("key", ["key": "Tab", "modifiers": 0])
        case #selector(deleteBackward(_:)): send("key", ["key": "Backspace", "modifiers": 0])
        default: super.doCommand(by: selector)
        }
    }

    @objc func paste(_ sender: Any?) {
        if let text = NSPasteboard.general.string(forType: .string) { send("text", ["text": text]) }
    }
    @objc override func selectAll(_ sender: Any?) { send("key", ["key": "a", "modifiers": 4]) }
    func clearInput() {
        pressed = false
        if !marked.isEmpty {
            marked = ""
            inputContext?.discardMarkedText()
        }
    }
    private func plain(_ value: Any) -> String {
        (value as? NSAttributedString)?.string ?? (value as? String ?? "")
    }
    func insertText(_ value: Any, replacementRange: NSRange) {
        marked = ""
        let text = plain(value)
        if !text.isEmpty { send("text", ["text": text]) }
        needsDisplay = true
    }
    func setMarkedText(_ value: Any, selectedRange: NSRange, replacementRange: NSRange) {
        marked = plain(value)
        needsDisplay = true
    }
    func unmarkText() { insertText(marked, replacementRange: markedRange()) }
    func hasMarkedText() -> Bool { !marked.isEmpty }
    func markedRange() -> NSRange { NSRange(location: marked.isEmpty ? NSNotFound : 0, length: marked.utf16.count) }
    func selectedRange() -> NSRange { NSRange(location: marked.utf16.count, length: 0) }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? {
        nil
    }
    func characterIndex(for point: NSPoint) -> Int { NSNotFound }
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        window?.convertToScreen(convert(NSRect(origin: cursor, size: NSSize(width: 1, height: 18)), to: nil)) ?? .zero
    }
}

// A local field editor keeps selection and composition intact when frames arrive.
// The browser menu can also select the full address when the field already has focus.
private struct AddressBar: NSViewRepresentable {
    let desktop: Desktop
    let url: String
    let enabled: Bool

    func makeNSView(context: Context) -> NSTextField {
        let field = NSTextField()
        field.placeholderString = "Enter a web address"
        field.setAccessibilityLabel("Address")
        field.bezelStyle = .roundedBezel
        field.usesSingleLineMode = true
        field.lineBreakMode = .byTruncatingTail
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.target = desktop
        field.action = #selector(Desktop.navigate)
        desktop.addressField = field
        return field
    }

    func updateNSView(_ field: NSTextField, context: Context) {
        field.isEnabled = enabled
        if field.currentEditor() == nil, field.stringValue != url { field.stringValue = url }
        if enabled { desktop.focusNewTabAddress(field) }
    }
}

// Keep the site's words inside the page, separate from the app's alerts. A prompt
// is local to this profile, tab and dialog number, even across repeated frame reads.
private struct SiteDialogView: View {
    @ObservedObject var desktop: Desktop
    let profile: String
    let tab: String
    let document: UInt64
    let dialog: SiteDialog

    private func respond(_ accept: Bool) {
        guard desktop.selection == profile, desktop.frame?.tab == tab,
            desktop.frame?.document == document, desktop.frame?.dialog == dialog
        else { return }
        var fields: [String: Any] = ["id": dialog.id, "accept": accept]
        if accept && dialog.kind == .prompt { fields["text"] = desktop.promptResponse }
        desktop.send("dialog", fields)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("Website dialog", systemImage: "globe").font(.headline)
            if dialog.kind == .beforeunload {
                Text("Leave this page? Unsaved changes may be lost.")
            }
            if !dialog.message.isEmpty {
                ScrollView {
                    Text(verbatim: dialog.message).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }.frame(maxHeight: 110)
            }
            if desktop.ownsControl {
                if dialog.kind == .prompt {
                    TextField("Response", text: $desktop.promptResponse).textFieldStyle(.roundedBorder)
                }
                HStack {
                    Spacer()
                    if dialog.kind != .alert {
                        Button(dialog.kind == .beforeunload ? "Stay" : "Cancel") { respond(false) }
                    }
                    Button(dialog.kind == .beforeunload ? "Leave Page" : "OK") { respond(true) }
                        .buttonStyle(.borderedProminent)
                }
            } else {
                Text("Take control to respond to this site.").foregroundStyle(.secondary)
            }
        }
        .padding(20)
        .frame(maxWidth: 440)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color(nsColor: .separatorColor)))
    }
}

private struct WorkspacesView: View {
    @ObservedObject var desktop: Desktop

    var body: some View {
        HStack(spacing: 0) {
            sidebar.frame(width: 208).background(.bar)
            Divider()
            VStack(alignment: .leading, spacing: 10) {
                if let workspace = desktop.current {
                    details(workspace)
                } else {
                    Text(desktop.failure ?? desktop.activity ?? "Create a profile to open a workspace.")
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(minWidth: 864, minHeight: 540)
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Profiles").font(.headline).foregroundStyle(.secondary)
                Spacer()
                Button("⌥S", action: desktop.nextProfile)
                    .font(.callout.monospaced()).buttonStyle(.borderless)
                    .disabled(desktop.busy || desktop.nextOpen == nil)
                    .help("Switch to the next open profile (⌥S)")
                    .accessibilityLabel("Next Open Profile")
            }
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
        let human = workspace.control == "human"
        HStack(spacing: 12) {
            Text(workspace.id).font(.title2.weight(.semibold))
                .lineLimit(1).truncationMode(.middle).help(workspace.id)
            HStack(spacing: 5) {
                if desktop.busy {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: workspace.status.symbol)
                        .foregroundStyle(workspace.status.color).accessibilityHidden(true)
                }
                Text(desktop.activity ?? workspace.status.text)
                    .font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle)
            }
            .padding(.horizontal, 9).padding(.vertical, 4)
            .background(workspace.status.color.opacity(0.11), in: Capsule())
            Spacer(minLength: 0)
            if workspace.open {
                Button(human ? "Return to Agent" : "Take Control") {
                    desktop.execute(human ? "release" : "take", workspace.id)
                }
                .buttonStyle(.borderedProminent)
                Button("Close Browser") { desktop.execute("quit", workspace.id) }
            } else {
                Button("Open Browser") { desktop.execute("open", workspace.id) }
                    .buttonStyle(.borderedProminent)
            }
        }
        .disabled(desktop.busy || workspace.error != nil)
        if let message = workspace.error ?? workspace.help {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: workspace.error == nil ? "bubble.left.fill" : "exclamationmark.triangle.fill")
                    .foregroundStyle(workspace.error == nil ? Color.orange : Color.red)
                ScrollView {
                    Text(message).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 48).id(message)
            }
            .padding(10)
            .background(Color.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
        }
        if workspace.open {
            tabBar(workspace)
            HStack(spacing: 12) {
                navigationButton("Back", "chevron.left", "back")
                navigationButton("Forward", "chevron.right", "forward")
                navigationButton("Reload", "arrow.clockwise", "reload")
                AddressBar(desktop: desktop, url: desktop.frame?.url ?? "", enabled: desktop.canInteract)
                    .id(workspace.id)
                    .frame(maxWidth: .infinity)
                Button("Go", action: desktop.navigate)
            }
            .disabled(!desktop.canInteract)
            ZStack {
                if let frame = desktop.frame, let dialog = frame.dialog {
                    SiteDialogView(
                        desktop: desktop, profile: workspace.id, tab: frame.tab,
                        document: frame.document, dialog: dialog
                    )
                    .id("\(workspace.id)/\(frame.tab)/\(frame.document)/\(dialog.id)")
                } else if let frame = desktop.frame {
                    PageView(desktop: desktop, frame: frame, enabled: desktop.canInteract)
                        .id("\(workspace.id)/\(frame.tab)/\(frame.document)")
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .accessibilityLabel(human ? "Interactive browser page" : "Browser preview")
                } else {
                    Text(desktop.pageError ?? "Loading page…").foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color(nsColor: .underPageBackgroundColor))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color(nsColor: .separatorColor)))
            if desktop.frame?.dialog == nil {
                Text(
                    desktop.pageError
                        ?? (human
                            ? "Click the page to type, or enter an address above."
                            : "Take control to type, navigate, or switch tabs.")
                )
                .font(.callout).foregroundColor(desktop.pageError == nil ? .secondary : .red)
                .lineLimit(2)
            }
        } else {
            Text(workspace.error == nil ? "Open Browser to start this workspace." : "Workspace unavailable")
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        Divider()
        HStack(spacing: 10) {
            Text(workspace.command).font(.system(.caption, design: .monospaced))
                .lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                .help(workspace.command)
            Spacer(minLength: 0)
            let copied = desktop.copied == workspace.id
            Button {
                desktop.copyCommand(workspace)
            } label: {
                Label("Copy MCP Command", systemImage: copied ? "checkmark" : "doc.on.doc")
            }
            .accessibilityValue(copied ? "Copied" : "")
            .fixedSize()
            .disabled(desktop.busy || workspace.error != nil)
        }
    }

    private func navigationButton(_ title: String, _ symbol: String, _ op: String) -> some View {
        Button {
            desktop.send(op)
        } label: {
            Image(systemName: symbol).frame(width: 18, height: 20)
        }.buttonStyle(.plain).help(title).accessibilityLabel(title)
    }

    private func tabBar(_ workspace: Workspace) -> some View {
        let active = desktop.frame?.tab ?? workspace.tabs.first(where: { $0.active })?.id
        return HStack {
            ScrollViewReader { reader in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 5) {
                        ForEach(workspace.tabs) { tab in
                            HStack(spacing: 6) {
                                Button {
                                    desktop.send("focus", ["target": tab.id])
                                } label: {
                                    Text(tab.title).fontWeight(tab.id == active ? .semibold : .regular)
                                        .lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                                        .contentShape(Rectangle())
                                }.help(tab.title)
                                Button {
                                    desktop.send("close", ["target": tab.id])
                                } label: {
                                    Image(systemName: "xmark").font(.caption)
                                }.accessibilityLabel("Close \(tab.title)")
                            }
                            .buttonStyle(.plain)
                            .padding(.horizontal, 10)
                            .frame(width: 168, height: 30)
                            .background(
                                tab.id == active ? Color.accentColor.opacity(0.15) : Color.secondary.opacity(0.07),
                                in: RoundedRectangle(cornerRadius: 7)
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 7)
                                    .strokeBorder(tab.id == active ? Color.accentColor.opacity(0.55) : .clear)
                            )
                            .accessibilityAddTraits(tab.id == active ? .isSelected : [])
                            .id(tab.id)
                        }
                    }
                }
                .onChange(of: active) { tab in if let tab { reader.scrollTo(tab) } }
            }
            navigationButton("New Tab", "plus", "new")
        }
        .frame(height: 31)
        .disabled(!desktop.canInteract)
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
        if flags == .option && event.keyCode == 1 {
            if !event.isARepeat { desktop.nextProfile() }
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

private final class Desktop: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuItemValidation, ObservableObject {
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

    var current: Workspace? { workspaces.first { $0.id == selection } }
    var busy: Bool { activity != nil }

    @Published private(set) var frame: Frame?
    @Published private(set) var pageError: String?
    @Published var promptResponse = ""
    weak var addressField: NSTextField?
    private(set) var image: NSImage?
    private var bridge: Bridge?
    private var lastFrame = -Double.infinity
    private var epoch = 0
    private var moving = false
    private var nextMove: [String: Any]?
    private var newTabFrom: String?
    private weak var pageView: Page?
    private var pendingResize: DispatchWorkItem?
    private var pendingSize: NSSize?
    private var sentSize: NSSize?
    private var visible: Bool { window.isVisible && !window.isMiniaturized && !NSApp.isHidden }
    var ownsControl: Bool {
        !busy && current?.control == "human" && current?.open == true && frame != nil && bridge != nil
    }
    var canInteract: Bool { ownsControl && frame?.dialog == nil }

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

    private func clearPage() {
        cancelResize()
        sentSize = nil
        pageView = nil
        epoch += 1
        nextMove = nil
        moving = false
        image = nil
        frame = nil
        promptResponse = ""
        pageError = nil
        if let editor = addressField?.currentEditor(), editor === window.firstResponder {
            window.makeFirstResponder(nil)
        }
        lastFrame = -Double.infinity
    }

    private func disconnect() {
        newTabFrom = nil
        bridge?.stop()
        bridge = nil
        clearPage()
    }

    private func syncBridge() {
        guard visible, let workspace = current, workspace.open, workspace.error == nil, !busy else {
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
        guard visible, !busy, let bridge, !bridge.fetching,
            afterInput
                || ProcessInfo.processInfo.systemUptime - lastFrame >= (current?.control == "human" ? 0.08 : 0.48)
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
            guard epoch == self.epoch else { return }
            guard let data else {
                self.connectionLost()
                return
            }
            let reply = try? JSONDecoder().decode(FrameReply.self, from: data)
            if case .unchanged = reply, previous != nil { return }
            if case .updated(let page) = reply, let dialog = page.dialog {
                if self.frame?.dialog != dialog || self.frame?.tab != page.tab || self.frame?.document != page.document
                {
                    self.clearPage()
                    self.frame = page
                }
                return
            }
            guard case .updated(let page) = reply, let jpeg = page.jpeg,
                let image = NSImage(data: jpeg), (page.width ?? 0) > 0, (page.height ?? 0) > 0
            else {
                self.clearPage()
                self.pageError = "Waiting for a browser frame…"
                self.lastFrame = ProcessInfo.processInfo.systemUptime
                return
            }
            if self.pageError == "Waiting for a browser frame…" { self.pageError = nil }
            if self.frame?.tab != page.tab || self.frame?.document != page.document || self.frame?.dialog != nil {
                self.clearPage()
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

    @objc func navigate() {
        var url = addressField?.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard canInteract, !url.isEmpty else { return }
        if !url.contains("://") && url != "about:blank" { url = "https://" + url }
        window.makeFirstResponder(nil)
        send("navigate", ["url": url])
    }

    func focusNewTabAddress(_ field: NSTextField) {
        guard let old = newTabFrom, let tab = frame?.tab, old != tab, canInteract else { return }
        newTabFrom = nil
        DispatchQueue.main.async { [weak self, weak field, epoch] in
            guard let self, let field, self.epoch == epoch, self.addressField === field,
                self.canInteract, self.window.isKeyWindow
            else { return }
            field.selectText(nil)
        }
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
        if !move { nextMove = nil }
        if move { moving = true }
        if ["navigate", "new", "focus", "close", "back", "forward", "reload", "dialog"].contains(op) {
            newTabFrom = nil
            clearPage()
        }
        var request = fields
        request["op"] = op
        request["tab"] = frame.tab
        request["document"] = frame.document
        bridge.send(request) { [weak self, weak bridge, epoch] data in
            guard let self, let bridge, bridge === self.bridge, self.epoch == epoch else { return }
            guard let data else {
                self.connectionLost()
                return
            }
            if let reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                let message = reply["error"] as? String
            {
                self.pageError = message
            } else if !move {
                if op == "new" { self.newTabFrom = frame.tab }
                self.pageError = nil
            }
            if move {
                self.moving = false
                if let next = self.nextMove {
                    self.nextMove = nil
                    self.send("mouse", next)
                }
            } else {
                if self.frame == nil { self.refresh() }
                // The pipe is FIFO. A frame already enqueued after this input will
                // include it, and typing a run of text must not queue a frame per key.
                self.requestFrame(afterInput: true)
            }
        }
    }

    // Ignore transient deselection when the list updates or the user clicks its empty area.
    var profileSelection: Binding<String?> {
        Binding(
            get: { self.selection },
            set: { id in
                if !self.busy, let id, self.workspaces.contains(where: { $0.id == id }) {
                    if self.selection != id { self.disconnect() }
                    self.selection = id
                    self.syncBridge()
                }
            })
    }

    var nextOpen: String? {
        let available = workspaces.filter { $0.open && $0.error == nil && $0.id != selection }
        return (available.first { $0.id > (selection ?? "") } ?? available.first)?.id
    }

    @objc func nextProfile() {
        guard !busy, let id = nextOpen else { return }
        profileSelection.wrappedValue = id
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        if item.action == #selector(nextProfile) { return window.isKeyWindow && !busy && nextOpen != nil }
        if item.action == #selector(browserAction(_:)) { return window.isKeyWindow && canInteract }
        return true
    }

    @objc private func browserAction(_ item: NSMenuItem) {
        if let op = item.representedObject as? String { browserCommand(op) }
    }

    func browserCommand(_ op: String) {
        guard canInteract else { return }
        switch op {
        case "address": addressField?.selectText(nil)
        case "close":
            if let tab = frame?.tab { send("close", ["target": tab]) }
        default: send(op)
        }
    }

    private func browserMenu() -> NSMenu {
        let browser = NSMenu(title: "Browser")
        for (name, key, op) in [
            ("Open Location…", "l", "address"), ("New Tab", "t", "new"), ("Close Tab", "w", "close"),
            ("Reload", "r", "reload"), ("Back", "[", "back"), ("Forward", "]", "forward"),
        ] {
            let item = browser.addItem(withTitle: name, action: #selector(browserAction(_:)), keyEquivalent: key)
            item.target = self
            item.representedObject = op
        }
        browser.addItem(.separator())
        let next = browser.addItem(withTitle: "Next Open Profile", action: #selector(nextProfile), keyEquivalent: "s")
        next.keyEquivalentModifierMask = .option
        next.target = self
        return browser
    }

    func applicationDidFinishLaunching(_ notice: Notification) {
        let menu = NSMenu()
        let item = NSMenuItem()
        menu.addItem(item)
        let appMenu = NSMenu()
        item.submenu = appMenu
        appMenu.addItem(withTitle: "Show Workspaces", action: #selector(showWorkspaces), keyEquivalent: "1").target =
            self
        appMenu.addItem(.separator())
        appMenu.addItem(
            withTitle: "Quit Budeul Browser", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let edit = NSMenu(title: "Edit")
        menu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        menu.addItem(withTitle: "Browser", action: nil, keyEquivalent: "").submenu = browserMenu()
        NSApp.mainMenu = menu
        window.title = "Budeul Browser — Workspaces"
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

    @objc private func showWorkspaces() {
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        refresh()
    }

    func windowWillClose(_ notification: Notification) { disconnect() }
    func windowWillMiniaturize(_ notification: Notification) { cancelResize() }
    func windowDidResignKey(_ notification: Notification) { cancelResize() }
    func windowDidBecomeKey(_ notification: Notification) {
        if let pageView { fitPage(pageView) }
    }
    func windowDidDeminiaturize(_ notification: Notification) { refresh() }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showWorkspaces()
        return false
    }

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let show = menu.addItem(withTitle: "Show Workspaces…", action: #selector(showWorkspaces), keyEquivalent: "")
        show.target = self
        menu.addItem(.separator())
        for workspace in workspaces {
            let item = menu.addItem(
                withTitle: "Open " + workspace.id, action: #selector(openFromDock(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = workspace.id
            item.isEnabled = !busy && workspace.error == nil
        }
        return menu
    }

    @objc private func openFromDock(_ sender: NSMenuItem) {
        showWorkspaces()
        if let profile = sender.representedObject as? String {
            profileSelection.wrappedValue = profile
            if current?.open == false { execute("open", profile) }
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
            workspaces = []
            failure = error.localizedDescription
        case .success(let rows):
            if failure != nil { failure = nil }
            let held = current?.control == "human"
            if workspaces != rows { workspaces = rows }
            let target = rows.contains { $0.id == preferred } ? preferred : rows.first?.id
            if selection != target { selection = target }
            if held && current?.control != "human" { promptResponse = "" }
        }
    }

    func execute(_ action: String, _ profile: String, create: Bool = false) {
        guard !busy else { return }
        if !create && workspaces.contains(where: { $0.id == profile && $0.error != nil }) { return }
        let outgoing = action == "release" ? bridge : nil
        if outgoing != nil {
            if let page = window.firstResponder as? Page, page.hasMarkedText() { page.unmarkText() }
            bridge = nil
        }
        disconnect()
        let previous = selection
        activity = action == "open" ? "Opening \(profile)…" : "Updating \(profile)…"
        queue.async {
            outgoing?.finishInput()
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
        dialog.informativeText =
            "Use 1–40 lowercase letters, numbers, dashes or underscores. Start with a letter or number."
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
        disconnect()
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

signal(SIGPIPE, SIG_IGN)
let application = NSApplication.shared
private let desktop = Desktop()
application.delegate = desktop
application.setActivationPolicy(.regular)
application.run()
