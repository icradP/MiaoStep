// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import Carbon

// Register only the configured combinations. No event tap or permission
// to observe other applications' keystrokes is needed.
final class DesktopHotkeys {
    private static let signature: OSType = 0x4D69616F
    private var refs: [EventHotKeyRef] = []
    private var handler: EventHandlerRef?
    private var last: [UInt32: UInt64] = [:]
    private var pressed = Set<UInt32>()
    var onCommand: ((UInt32) -> Void)?

    init() {
        var types = [
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased))
        ]
        InstallEventHandler(GetApplicationEventTarget(), { _, event, context in
            guard let event, let context else { return OSStatus(eventNotHandledErr) }
            var code = EventHotKeyID()
            guard GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout<EventHotKeyID>.size, nil, &code) == noErr,
                  code.signature == DesktopHotkeys.signature else { return OSStatus(eventNotHandledErr) }
            let keys = Unmanaged<DesktopHotkeys>.fromOpaque(context).takeUnretainedValue()
            if GetEventKind(event) == UInt32(kEventHotKeyReleased) {
                keys.pressed.remove(code.id)
            } else if keys.pressed.insert(code.id).inserted {
                keys.onCommand?(code.id)
            }
            return noErr
        }, 2, &types, Unmanaged.passUnretained(self).toOpaque(), &handler)
    }

    private func clear() {
        for ref in refs { UnregisterEventHotKey(ref) }
        refs.removeAll()
        pressed.removeAll()
    }

    deinit {
        clear()
        if let handler { RemoveEventHandler(handler) }
    }

    func refresh() {
        var entries = Array(repeating: MiaoBinding(), count: miaostep_binding_capacity())
        let count = entries.withUnsafeMutableBufferPointer { miaostep_bindings($0.baseAddress, $0.count) }
        var current: [UInt32: UInt64] = [:]
        for item in entries.prefix(count) {
            current[item.action] = (UInt64(item.modifiers) << 32) | UInt64(item.key)
        }
        guard current != last else { return }
        if current.isEmpty && !last.isEmpty {
            // A suspended web view might not deliver its recording timeout.
            DispatchQueue.main.asyncAfter(deadline: .now() + 21) { [weak self] in self?.refresh() }
        }
        clear()
        last = current
        var failed: [UInt32] = []
        for item in entries.prefix(count) {
            var modifiers: UInt32 = 0
            if item.modifiers & 1 != 0 { modifiers |= UInt32(optionKey) }
            if item.modifiers & 2 != 0 { modifiers |= UInt32(controlKey) }
            if item.modifiers & 4 != 0 { modifiers |= UInt32(shiftKey) }
            if item.modifiers & 8 != 0 { modifiers |= UInt32(cmdKey) }
            let id = EventHotKeyID(signature: Self.signature, id: item.action)
            var ref: EventHotKeyRef?
            if handler != nil,
               RegisterEventHotKey(item.key, modifiers, id, GetApplicationEventTarget(), 0, &ref) == noErr,
               let ref {
                refs.append(ref)
            } else {
                failed.append(item.action)
            }
        }
        failed.withUnsafeBufferPointer { miaostep_report_keys($0.baseAddress, $0.count) }
    }
}
