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
    var activeTab: Tab? { tabs.first(where: { $0.active }) }
    var previewKey: PreviewKey? {
        guard open, error == nil, let control, control != "human", let tab = activeTab else { return nil }
        return PreviewKey(tab: tab, control: control)
    }
    var attention: Bool { control == "help_requested" }
    var tabCount: String { tabs.count == 1 ? "1 tab" : "\(tabs.count) tabs" }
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
    let start: Bool?
    var isStartPage: Bool { start == true }
    var address: String { isStartPage ? "" : url }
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

// Keep accepted input ordered even if the person switches away and back before
// the first helper has finished. A slow image is never ahead of a key in this FIFO.
private final class InputLane {
    let queue = DispatchQueue(label: "ai.budeul.browser.input")
    // Only touched on queue. A failed input is reported even if its UI has gone.
    private var unconfirmed = false

    func record(_ data: Data?) {
        let reply = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        unconfirmed = reply?["ok"] as? Bool != true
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
        let committed = op == "text" || op == "key" || op == "dialog"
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

    final class Coordinator: NSObject, NSTextFieldDelegate {
        weak var desktop: Desktop?

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard let desktop, control === desktop.addressField else { return false }
            switch selector {
            case #selector(NSResponder.cancelOperation(_:)):
                control.window?.makeFirstResponder(nil)
                control.stringValue = desktop.frame?.address ?? ""
            case #selector(NSResponder.insertNewline(_:)):
                desktop.navigate()
            default: return false
            }
            return true
        }

        func controlTextDidEndEditing(_ notification: Notification) {
            guard let field = notification.object as? NSTextField,
                let desktop, field === desktop.addressField
            else { return }
            desktop.endAddressEditing(field)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSTextField {
        let field = NSTextField()
        context.coordinator.desktop = desktop
        field.delegate = context.coordinator
        field.placeholderString = "Enter a web address"
        field.setAccessibilityLabel("Address")
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = .systemFont(ofSize: 13)
        field.usesSingleLineMode = true
        field.lineBreakMode = .byTruncatingTail
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.target = desktop
        field.action = #selector(Desktop.navigate)
        desktop.addressField = field
        return field
    }

    func updateNSView(_ field: NSTextField, context: Context) {
        // Reapplying these AppKit flags can interrupt the field editor when a
        // viewport resize causes the next frame to arrive during typing.
        if field.isEditable != enabled { field.isEditable = enabled }
        if !field.isSelectable { field.isSelectable = true }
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
    static let chrome = adaptive(0xE8F1ED, 0x1C2825)
    static let board = adaptive(0xF2F7F5, 0x141D1B)
    static let surface = adaptive(0xFFFFFF, 0x2D3835)
    static let border = adaptive(0xCFDED8, 0x475A53)
}

private struct PreviewKey: Equatable {
    let tab: Workspace.Tab
    let control: String
}

private struct Thumbnail: Decodable {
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
                .foregroundColor(workspace.attention ? .orange : workspace.open ? Palette.green : .secondary)
                .accessibilityHidden(true)
            Text(workspace.status.text).font(.system(size: 12, weight: .medium))
        }
        .fixedSize()
        .padding(.horizontal, workspace.attention ? 9 : 0)
        .padding(.vertical, workspace.attention ? 5 : 0)
        .background(workspace.attention ? Color.orange.opacity(0.14) : .clear, in: Capsule())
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
        if let error = workspace.error { return ("exclamationmark.triangle", error) }
        if !workspace.open { return ("rectangle.on.rectangle", "Browser closed") }
        if workspace.control == "human" { return ("eye.slash", "Private while you’re in control") }
        if workspace.attention { return ("bubble.left", "Help requested") }
        if workspace.activeTab == nil || workspace.activeTab?.title == "Untitled tab"
            || workspace.activeTab?.title == "New tab"
        {
            return ("plus.square", "New tab")
        }
        return ("globe", loading ? "Loading preview…" : "Preview unavailable")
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
                                Text(tab.title)
                            }
                        } else {
                            Text(workspace.error ?? "Open browser")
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
                Text("Budeul").font(.system(size: 20, weight: .bold, design: .rounded)).foregroundColor(Palette.green)
                Divider().frame(height: 25)
                Text("Workspaces").font(.system(size: 23, weight: .semibold, design: .rounded))
                Text("\(desktop.workspaces.count)").font(.headline)
                    .padding(.horizontal, 9).padding(.vertical, 3)
                    .foregroundColor(Palette.green)
                    .background(Palette.green.opacity(0.11), in: Capsule())
                Spacer()
                Button(action: desktop.leaveOverview) {
                    HStack(spacing: 9) {
                        Text("Back to browser")
                        Text("esc").font(.caption).padding(.horizontal, 6).padding(.vertical, 2)
                            .background(Palette.surface, in: RoundedRectangle(cornerRadius: 4))
                    }
                }.buttonStyle(.plain)
            }
            .padding(.horizontal, 38).padding(.top, 20).padding(.bottom, 14)
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 365, maximum: 610), spacing: 22)], spacing: 22) {
                    ForEach(desktop.workspaces) { workspace in
                        Button {
                            desktop.selectProfile(workspace.id)
                        } label: {
                            WorkspaceCard(
                                workspace: workspace, preview: desktop.previews[workspace.id],
                                loading: desktop.loadingPreviews, selected: desktop.selection == workspace.id)
                        }
                        .buttonStyle(.plain)
                        .help(workspace.error ?? workspace.help ?? workspace.activeTab?.title ?? workspace.id)
                    }
                    Button(action: desktop.createProfile) {
                        VStack(spacing: 0) {
                            Color.clear.aspectRatio(16.0 / 9, contentMode: .fit).padding([.horizontal, .top], 6)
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
                                Text("New Profile").font(.system(size: 15, weight: .semibold))
                            }.foregroundColor(Palette.green)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("New Profile")
                }
                .padding(.horizontal, 40).padding(.top, 9).padding(.bottom, 18)
            }
        }
    }
}

private struct StartPage: View {
    @ObservedObject var desktop: Desktop
    let workspace: Workspace

    var body: some View {
        ZStack {
            CardBackdrop()
            VStack(spacing: 28) {
                HStack(spacing: 13) {
                    Image(nsImage: NSApp.applicationIconImage)
                        .resizable().frame(width: 80, height: 80).accessibilityHidden(true)
                    Text("Budeul").font(.system(size: 54, weight: .bold, design: .rounded))
                        .tracking(-1.6).foregroundColor(Palette.green)
                }
                Button {
                    if desktop.canInteract {
                        desktop.browserCommand("address")
                    } else {
                        desktop.execute("take", workspace.id)
                    }
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: desktop.canInteract ? "globe" : "hand.raised.fill")
                        Text(desktop.canInteract ? "Enter a web address" : "Take Control")
                            .fontWeight(.semibold)
                        if desktop.canInteract {
                            Text("⌘L").font(.callout)
                                .padding(.horizontal, 6).padding(.vertical, 3)
                                .background(.white.opacity(0.15), in: RoundedRectangle(cornerRadius: 5))
                        }
                    }
                    .font(.system(size: 15))
                    .foregroundColor(.white)
                    .frame(width: 268, height: 46)
                    .background(Palette.action, in: RoundedRectangle(cornerRadius: 12))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                HStack(spacing: 20) {
                    Button(action: desktop.showWorkspaces) {
                        Label("Workspaces", systemImage: "square.grid.2x2")
                    }
                    Divider().frame(height: 16)
                    Button {
                        desktop.copyCommand(workspace)
                    } label: {
                        Label(
                            desktop.copied == workspace.id ? "Copied" : "Copy MCP Command",
                            systemImage: desktop.copied == workspace.id ? "checkmark" : "doc.on.doc")
                    }.help(workspace.command)
                }
                .buttonStyle(.plain)
                .foregroundColor(.primary.opacity(0.74))
            }
            .disabled(desktop.busy)
        }
    }
}

private struct WorkspacesView: View {
    @ObservedObject var desktop: Desktop

    var body: some View {
        Group {
            if desktop.showingOverview {
                Overview(desktop: desktop)
            } else if let workspace = desktop.current {
                VStack(spacing: 0) {
                    chrome(workspace)
                    Divider()
                    if let message = workspace.error ?? workspace.help ?? desktop.pageError {
                        HStack(spacing: 10) {
                            Image(
                                systemName: workspace.help == nil ? "exclamationmark.triangle.fill" : "bubble.left.fill"
                            )
                            .foregroundColor(.orange)
                            ScrollView {
                                Text(message).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                            }.frame(maxHeight: 36).id(message)
                        }
                        .padding(.horizontal, 18).padding(.vertical, 8)
                        .background(Color.orange.opacity(0.09))
                    }
                    browser(workspace)
                }
            } else {
                VStack(spacing: 14) {
                    if desktop.failure == nil { ProgressView() }
                    Text(desktop.failure ?? desktop.activity ?? "Opening browser…")
                    Button("Workspaces", action: desktop.showWorkspaces).disabled(desktop.busy)
                }
            }
        }
        .frame(minWidth: 864, maxWidth: .infinity, minHeight: 540, maxHeight: .infinity)
        .tint(Palette.green)
    }

    private func chrome(_ workspace: Workspace) -> some View {
        let requests = desktop.otherHelpCount
        let help = requests == 0 ? "" : ", \(requests) other \(requests == 1 ? "profile needs" : "profiles need") help"
        return VStack(spacing: 3) {
            HStack(spacing: 12) {
                Button(action: desktop.showWorkspaces) {
                    HStack(spacing: 7) {
                        Image(systemName: "square.grid.2x2.fill").foregroundColor(Palette.green)
                        Text(workspace.id).lineLimit(1).truncationMode(.middle).fontWeight(.semibold)
                        if requests > 0 {
                            Text("\(requests)").font(.system(size: 11, weight: .bold)).monospacedDigit()
                                .fixedSize().foregroundColor(.white)
                                .padding(.horizontal, 5).frame(minWidth: 18, minHeight: 18)
                                .background(Color(red: 0.78, green: 0.30, blue: 0.025), in: Capsule())
                        }
                        Image(systemName: "chevron.down").font(.caption2)
                    }
                    .padding(.horizontal, 9).frame(maxWidth: 150, minHeight: 30)
                    .background(Palette.green.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                }
                .accessibilityLabel("Workspaces").accessibilityValue(workspace.id + help)
                .help("Workspaces (⌘1)\(help) · Next open profile (⌥S)")
                Divider().frame(height: 20)
                if workspace.open {
                    tabBar(workspace)
                }
                Spacer(minLength: 0)
                if desktop.busy {
                    ProgressView().controlSize(.small)
                } else {
                    ProfileStatus(workspace: workspace)
                }
                if workspace.open {
                    let human = workspace.control == "human"
                    Button(human ? "Return to Agent" : "Take Control") {
                        desktop.execute(human ? "release" : "take", workspace.id)
                    }.buttonStyle(ChromeButton(prominent: true))
                } else {
                    Button("Open Browser") { desktop.execute("open", workspace.id) }
                        .buttonStyle(ChromeButton(prominent: true)).disabled(workspace.error != nil)
                }
                Menu {
                    Button("New Profile…", action: desktop.createProfile)
                    Button("Copy MCP Command") { desktop.copyCommand(workspace) }.disabled(workspace.error != nil)
                    Divider()
                    Button("Close Browser") { desktop.execute("quit", workspace.id) }.disabled(!workspace.open)
                } label: {
                    Image(systemName: desktop.copied == workspace.id ? "checkmark" : "ellipsis")
                        .frame(width: 26, height: 30)
                }
                .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                .accessibilityLabel("Workspace menu")
            }
            .frame(height: 34)
            if workspace.open {
                HStack(spacing: 6) {
                    navigationButton("Back", "chevron.left", "back")
                    navigationButton("Forward", "chevron.right", "forward")
                    navigationButton("Reload", "arrow.clockwise", "reload")
                    HStack(spacing: 9) {
                        Image(systemName: "globe").foregroundStyle(.secondary)
                        AddressBar(desktop: desktop, url: desktop.frame?.address ?? "", enabled: desktop.canInteract)
                            .id(workspace.id).frame(maxWidth: .infinity)
                        navigationButton("Go", "arrow.right", "navigate")
                    }
                    .padding(.leading, 12).padding(.trailing, 3)
                    .frame(height: 32)
                    .background(Palette.surface, in: Capsule())
                    .overlay(Capsule().strokeBorder(Palette.border))
                }.frame(height: 36)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 7)
        .buttonStyle(ChromeButton()).disabled(desktop.busy)
        .background(Palette.chrome)
    }

    @ViewBuilder private func browser(_ workspace: Workspace) -> some View {
        ZStack {
            if !workspace.open {
                Button("Workspaces", action: desktop.showWorkspaces)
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
                    .accessibilityLabel(desktop.canInteract ? "Interactive browser page" : "Browser preview")
            } else if desktop.pageError == nil {
                ProgressView().controlSize(.small)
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
        .help(desktop.canInteract ? title : "Take control to use \(title)")
        .accessibilityLabel(title)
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
                                        Text(tab.title).font(
                                            .system(size: 12, weight: tab.id == active ? .semibold : .regular)
                                        )
                                        .lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                                    }
                                }.help(tab.title)
                                Button {
                                    desktop.send("close", ["target": tab.id])
                                } label: {
                                    Image(systemName: "xmark").font(.system(size: 10, weight: .medium)).frame(width: 18)
                                        .opacity(desktop.canInteract ? 1 : 0.5)
                                }.accessibilityLabel("Close \(tab.title)")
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
                .onAppear { if let active { reader.scrollTo(active) } }
            }
            navigationButton("New Tab", "plus", "new")
        }
        .frame(height: 32)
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
    @Published var sidebarVisible = true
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
    private var newTabFrom: String?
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
        newTabFrom = nil
        focusAfterTake = false
        awaitingNavigationAck = false
        navigating = false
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
            if reply != nil, self.navigating { self.navigating = false }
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
                    self.clearPage(keepAddress: self.frame?.tab == page.tab)
                    self.frame = page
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

    func endAddressEditing(_ field: NSTextField) {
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
        guard canInteract, !url.isEmpty else { return }
        if !url.contains("://") && url != "about:blank" { url = "https://" + url }
        window.makeFirstResponder(nil)
        send("navigate", ["url": url])
    }

    func focusNewTabAddress(_ field: NSTextField) {
        guard let tab = frame?.tab, canInteract else { return }
        let old = newTabFrom
        if focusAfterTake && frame?.isStartPage != true { focusAfterTake = false }
        guard focusAfterTake || (old != nil && old != tab) else { return }
        DispatchQueue.main.async { [weak self, weak field] in
            guard let self, let field, self.focusAfterTake || (old != nil && self.newTabFrom == old),
                self.frame?.tab == tab, self.addressField === field,
                self.canInteract, self.window.isKeyWindow
            else { return }
            field.selectText(nil)
            self.newTabFrom = nil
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
            if actionError != nil { actionError = nil }
        }
        if !move { nextMove = nil }
        if move { moving = true }
        let transition = ["navigate", "new", "focus", "close", "back", "forward", "reload", "dialog"].contains(op)
        if transition {
            newTabFrom = nil
            focusAfterTake = false
            clearPage()
            navigating = true
            awaitingNavigationAck = true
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
                if transition { self.navigating = false }
                if self.actionNumber == actionNumber && !move && op != "resize" {
                    self.actionError = reply?["error"] as? String ?? "The last browser action could not be confirmed."
                }
            } else if op == "new" {
                self.newTabFrom = frame.tab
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
        sidebarVisible.toggle()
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
        if item.action == #selector(toggleSidebar) { return window.isKeyWindow && !showingOverview && !busy }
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
        let sidebar = browser.addItem(withTitle: "Toggle Sidebar", action: #selector(toggleSidebar), keyEquivalent: "s")
        sidebar.keyEquivalentModifierMask = [.command, .shift]
        sidebar.target = self
        return browser
    }

    func applicationDidFinishLaunching(_ notice: Notification) {
        let menu = NSMenu()
        let item = NSMenuItem()
        menu.addItem(item)
        let appMenu = NSMenu()
        item.submenu = appMenu
        appMenu.addItem(withTitle: "Show Workspaces", action: #selector(toggleOverview), keyEquivalent: "1").target =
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

    private func bringWindowForward() {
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
    func windowDidResignKey(_ notification: Notification) { cancelResize() }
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
        activity = action == "open" ? "Opening \(profile)…" : "Updating \(profile)…"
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
                    self.actionError = "\(profile): The last input could not be confirmed. Check the page before continuing."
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
        alert.messageText = "Budeul Browser"
        alert.informativeText = message
        alert.runModal()
    }

    private func creationIssue(_ id: String) -> String? {
        guard id.range(of: #"\A[a-z0-9][a-z0-9_-]{0,39}\z"#, options: .regularExpression) != nil else {
            return "Start with a lowercase letter or digit. Use up to 40 lowercase letters, digits, dashes or underscores."
        }
        if workspaces.contains(where: { $0.id == id }) { return "This profile ID is already in use." }
        return nil
    }

    func createProfile() {
        let dialog = NSAlert()
        dialog.messageText = "New Profile"
        dialog.informativeText = creationIssue("") ?? ""
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 270, height: 24))
        field.placeholderString = "Profile ID, e.g. work"
        field.setAccessibilityLabel("Profile ID")
        dialog.accessoryView = field
        dialog.window.initialFirstResponder = field
        let submit = dialog.addButton(withTitle: "Create and Open")
        submit.isEnabled = false
        dialog.addButton(withTitle: "Cancel")
        let observer = NotificationCenter.default.addObserver(
            forName: NSControl.textDidChangeNotification, object: field, queue: .main
        ) { _ in
            let issue = self.creationIssue(field.stringValue)
            submit.isEnabled = issue == nil
            dialog.informativeText = issue ?? "This profile will have its own tabs and sign-ins."
        }
        defer { NotificationCenter.default.removeObserver(observer) }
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
        clearOverview()
        disconnect()
        activity = "Closing browser windows…"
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

signal(SIGPIPE, SIG_IGN)
let application = NSApplication.shared
private let desktop = Desktop()
application.delegate = desktop
application.setActivationPolicy(.regular)
application.run()
