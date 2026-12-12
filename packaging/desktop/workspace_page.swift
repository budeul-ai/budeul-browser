import AppKit
import SwiftUI

struct PageView: NSViewRepresentable {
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
final class Page: NSView, NSTextInputClient {
    weak var desktop: Desktop?
    var needsInitialFocus = true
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
struct AddressBar: NSViewRepresentable {
    let desktop: Desktop
    let url: String
    let enabled: Bool

    final class Coordinator: NSObject, NSTextFieldDelegate {
        weak var desktop: Desktop?

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard let desktop, control === desktop.addressField else { return false }
            switch selector {
            case #selector(NSResponder.cancelOperation(_:)):
                desktop.cancelNewTabAddress()
                control.window?.makeFirstResponder(nil)
                control.stringValue = desktop.frame?.address ?? ""
            case #selector(NSResponder.insertNewline(_:)):
                desktop.navigate()
            default: return false
            }
            return true
        }

        func controlTextDidBeginEditing(_ notification: Notification) {
            desktop?.editingAddress = true
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTextField, field === desktop?.addressField else { return }
            desktop?.addressChanged()
        }

        func controlTextDidEndEditing(_ notification: Notification) {
            guard let field = notification.object as? NSTextField,
                let desktop, field === desktop.addressField
            else { return }
            desktop.editingAddress = false
            desktop.endAddressEditing(field)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSTextField {
        let field = NSTextField()
        context.coordinator.desktop = desktop
        field.delegate = context.coordinator
        field.placeholderString = ui("Enter a web address")
        field.setAccessibilityLabel(ui("Address"))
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
struct SiteDialogView: View {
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
            Label(ui("Website dialog"), systemImage: "globe").font(.headline)
            if dialog.kind == .beforeunload {
                Text(ui("Leave this page? Unsaved changes may be lost."))
            }
            if !dialog.message.isEmpty {
                ScrollView {
                    Text(verbatim: dialog.message).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }.frame(maxHeight: 110)
            }
            if desktop.ownsControl {
                if dialog.kind == .prompt {
                    TextField(ui("Reply to website"), text: $desktop.promptResponse).textFieldStyle(.roundedBorder)
                }
                HStack {
                    Spacer()
                    if dialog.kind != .alert {
                        Button(ui(dialog.kind == .beforeunload ? "Stay on page" : "Cancel")) { respond(false) }
                    }
                    Button(ui(dialog.kind == .beforeunload ? "Leave page" : "OK")) { respond(true) }
                        .buttonStyle(.borderedProminent)
                }
            } else {
                Text(ui("Take control to respond to this site.")).foregroundStyle(.secondary)
            }
        }
        .padding(20)
        .frame(maxWidth: 440)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color(nsColor: .separatorColor)))
    }
}
