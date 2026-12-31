// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import AudioToolbox
import CoreAudio

/// Left and top edges own the shared pixel in the Y-down desktop.
func screenContaining(_ point: NSPoint, in screens: [NSScreen] = NSScreen.screens) -> NSScreen? {
    if let exact = screens.first(where: {
        let f = $0.frame
        return point.x >= f.minX && point.x < f.maxX && point.y > f.minY && point.y <= f.maxY
    }) {
        return exact
    }
    return screens.min(by: { a, b in
        func dist2(_ r: NSRect) -> CGFloat {
            let dx = max(r.minX - point.x, max(0, point.x - r.maxX))
            let dy = max(r.minY - point.y, max(0, point.y - r.maxY))
            return dx * dx + dy * dy
        }
        return dist2(a.frame) < dist2(b.frame)
    })
}

// Only read output-device properties. No audio capture or media-key hooks.
private struct OutputState {
    let device: AudioDeviceID
    let level: Float32?
    let mute: UInt32?

    init?() {
        func read<T>(
            _ object: AudioObjectID, _ selector: AudioObjectPropertySelector,
            _ value: T, scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeOutput,
            element: AudioObjectPropertyElement = kAudioObjectPropertyElementMain
        ) -> T? {
            var address = AudioObjectPropertyAddress(
                mSelector: selector, mScope: scope, mElement: element)
            var result = value
            var bytes = UInt32(MemoryLayout<T>.size)
            let code = withUnsafeMutableBytes(of: &result) {
                AudioObjectGetPropertyData(object, &address, 0, nil, &bytes, $0.baseAddress!)
            }
            return code == noErr ? result : nil
        }
        guard
            let output = read(
                AudioObjectID(kAudioObjectSystemObject),
                kAudioHardwarePropertyDefaultOutputDevice, AudioDeviceID(0),
                scope: kAudioObjectPropertyScopeGlobal), output != 0
        else { return nil }
        device = output
        level = read(output, kAudioHardwareServiceDeviceProperty_VirtualMainVolume, Float32(0))
            ?? read(output, kAudioDevicePropertyVolumeScalar, Float32(0), element: 1)
        // USB DACs often expose mute on channel 1 rather than element 0.
        mute = read(output, kAudioDevicePropertyMute, UInt32(0))
            ?? read(output, kAudioDevicePropertyMute, UInt32(0), element: 1)
    }

    func change(from previous: OutputState?) -> Int32 {
        guard let previous, previous.device == device else { return 0 }
        if let mute, let before = previous.mute, mute != before { return mute != 0 ? 2 : 3 }
        if let level, let before = previous.level, abs(level - before) > 0.001 { return level > before ? 1 : -1 }
        return 0
    }
}

private struct KnownCursor {
    let cursor: NSCursor
    let hotSpot: NSPoint
    let size: NSSize
    let tiff: Data?
    let role: UInt8
}

final class Input {
    private var lastOutput: OutputState?
    private var checkVolume = 0.0
    private var checkCursor = 0.0
    private var role: UInt8 = 0
    private let cursors: [KnownCursor]
    private var wheel: CGFloat = 0

    init() {
        let pairs: [(NSCursor, UInt8)] = [
            (.iBeam, 1), (.iBeamCursorForVerticalLayout, 1), (.pointingHand, 2),
            (.operationNotAllowed, 3), (.openHand, 4), (.closedHand, 4),
            (.resizeLeftRight, 5), (.resizeUpDown, 6),
        ]
        cursors = pairs.map { c, r in
            KnownCursor(
                cursor: c, hotSpot: c.hotSpot, size: c.image.size,
                tiff: c.image.tiffRepresentation, role: r)
        }
    }

    private var press: NSPoint?
    private var peak: CGFloat = 0
    private var token: Any?
    private var local: Any?
    var writing = false {
        didSet {
            if writing {
                wheel = 0
                peak = 0
                press = nil
                buttons = 0
            }
        }
    }
    var parked = false {
        didSet { if parked != oldValue { captured = 0 } }
    }
    private(set) var captured: UInt8 = 0
    var hover: ((NSPoint) -> Void)?
    private var lastTime = 0.0
    private var buttons: UInt8 = 0
    var loading = false
    var keepArrow = true
    var activity = true

    func start() {
        stop()
        buttons = parked ? 0 : UInt8(NSEvent.pressedMouseButtons & 7)
        lastTime = ProcessInfo.processInfo.systemUptime - 1.0 / 60
        activity = true
        let mask: NSEvent.EventTypeMask = [
            .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
            .otherMouseDown, .otherMouseUp, .leftMouseDragged, .rightMouseDragged,
            .otherMouseDragged, .scrollWheel, .mouseMoved,
        ]
        token = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] event in
            guard let self else { return }
            if event.type == .mouseMoved {
                if self.parked { self.hover?(event.locationInWindow) }
            } else if !self.parked || self.captured != 0 {
                self.receive(event)
            }
        }
        // Global monitoring excludes events delivered to our own windows.
        // Consume only a press on a pet surface and its matching drag/up.
        local = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            guard let self, self.parked else { return event }
            if event.type == .mouseMoved {
                self.hover?(NSEvent.mouseLocation)
                return event
            }
            guard event.type != .scrollWheel, event.buttonNumber <= 2 else { return event }
            let bit = UInt8(1 << event.buttonNumber)
            guard event.window is PetPanel || self.captured & bit != 0 else { return event }
            if [.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(event.type) {
                self.captured |= bit
            }
            self.receive(event)
            return nil
        }
    }

    func stop() {
        if let token { NSEvent.removeMonitor(token) }
        if let local { NSEvent.removeMonitor(local) }
        local = nil
        captured = 0
        token = nil
        press = nil
        lastOutput = nil
        peak = 0
        wheel = 0
        miaostep_reset()
    }

    private func receive(_ event: NSEvent) {
        if FencePicker.active || writing { return }
        let point = event.window?.convertPoint(toScreen: event.locationInWindow) ?? event.locationInWindow
        if event.type == .scrollWheel {
            guard miaostep_roll_enabled() != 0 else {
                wheel = 0
                return
            }
            // Inertial events continue long after the fingers lift.
            // The pet has its own coast. Leave system scrolling untouched.
            guard event.momentumPhase.isEmpty, !event.phase.contains(.cancelled) else { return }
            let mode = miaostep_roll_mode()
            let amount = event.scrollingDeltaY
            guard amount.isFinite, amount != 0,
                  !(mode == 1 && amount < 0), !(mode == 2 && amount > 0) else { return }
            // Preserve accelerated detents and every packet coalesced
            // before the next display tick. Rust uses distance for speed
            // only. Opposite directions never cancel a fresh reversal.
            let delta = amount * (event.hasPreciseScrollingDeltas ? 3 : 120)
            if wheel.sign != delta.sign { wheel = 0 }
            wheel = min(1920, max(-1920, wheel + delta))
            if abs(wheel) >= 1 { activity = true }
            return
        }
        if let press {
            peak = max(peak, hypot(point.x - press.x, point.y - press.y))
        }
        if [.leftMouseDragged, .rightMouseDragged, .otherMouseDragged].contains(event.type)
            || event.buttonNumber > 2 { return }
        let bit = UInt8(1 << event.buttonNumber)
        let down = [.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(event.type)
        if parked && captured & bit == 0 { return }
        if !down { captured &= ~bit }
        let updated = down ? buttons | bit : buttons & ~bit
        guard updated != buttons else { return }
        _ = sample(at: point, time: max(lastTime, event.timestamp), buttons: updated, screen: nil)
        activity = true
    }

    func volume(at time: Double) -> Int32 {
        guard miaostep_volume_enabled() != 0 else {
            lastOutput = nil
            return 0
        }
        guard time >= checkVolume else { return 0 }
        checkVolume = time + 0.15
        let state = OutputState()
        defer { lastOutput = state }
        return state?.change(from: lastOutput) ?? 0
    }

    private func pointer(at time: Double, force: Bool) -> UInt8 {
        if force || time >= checkCursor {
            checkCursor = time + 0.075
            role = 0
            if let current = NSCursor.currentSystem {
                let hot = current.hotSpot
                let sz = current.image.size
                var currentTiff: Data?
                for known in cursors {
                    if current == known.cursor {
                        role = known.role
                        break
                    }
                    if hot == known.hotSpot && sz == known.size {
                        if currentTiff == nil { currentTiff = current.image.tiffRepresentation }
                        if currentTiff != nil && currentTiff == known.tiff {
                            role = known.role
                            break
                        }
                    }
                }
            }
        }
        return role
    }

    func sample(at point: NSPoint, time: Double, buttons next: UInt8, screen: NSScreen?, volume: Int32 = 0, renderScale: CGFloat? = nil)
        -> MiaoFrame
    {
        var input = MiaoInput()
        let dt = time - lastTime
        // Reset only tracking on a frame hitch; preserve active button holds so we
        // do not synthesize a phantom paw strike mid-drag.
        if dt > 0.25 { miaostep_reset_tracking() }
        input.dt = Float(min(0.1, max(0.0001, dt)))
        lastTime = max(lastTime, time)
        input.x = Float(point.x)
        input.y = -Float(point.y)
        input.role = pointer(at: time, force: next != buttons)
        input.buttons = next
        input.volume = volume
        input.wheel = Int32(wheel)
        wheel -= CGFloat(input.wheel)
        let display = screen ?? screenContaining(point)
        let size = display?.frame.size ?? NSSize(width: 1080, height: 1080)
        input.peak = Float(peak)
        input.loading = loading ? 1 : 0
        if next != 0 && buttons == 0 { press = point }
        if next == 0 { press = nil }
        peak = 0
        buttons = next
        if screen != nil { captured &= next }
        if let screen {
            input.paint = 1
            input.scale = Float(renderScale ?? screen.backingScaleFactor)
            let frame = screen.frame
            input.left = Float(point.x - frame.minX)
            input.right = Float(frame.maxX - point.x)
            input.top = Float(frame.maxY - point.y)
            input.bottom = Float(point.y - frame.minY)
            // Rust uses the complete layout to place the delayed body.
            activity = false
        } else {
            input.scale = Float(display?.backingScaleFactor ?? 1)
        }
        return miaostep_frame(input, Float(min(size.width, size.height)), keepArrow ? 1 : 0)
    }
}
