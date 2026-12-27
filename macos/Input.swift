// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import AudioToolbox
import CoreAudio

// Only read output-device properties. No audio capture or media-key hooks.
private struct OutputState {
    let device: AudioDeviceID
    let level: Float32?
    let mute: UInt32?

    init?() {
        func read<T>(
            _ object: AudioObjectID, _ selector: AudioObjectPropertySelector,
            _ value: T, scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeOutput
        ) -> T? {
            var address = AudioObjectPropertyAddress(
                mSelector: selector, mScope: scope,
                mElement: kAudioObjectPropertyElementMain)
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
        mute = read(output, kAudioDevicePropertyMute, UInt32(0))
    }

    func change(from previous: OutputState?) -> Int32 {
        guard let previous, previous.device == device else { return 0 }
        if let mute, let before = previous.mute, mute != before { return mute != 0 ? 2 : 3 }
        if let level, let before = previous.level, abs(level - before) > 0.001 { return level > before ? 1 : -1 }
        return 0
    }
}

final class Input {
    private var lastOutput: OutputState?
    private var checkVolume = 0.0
    private var checkCursor = 0.0
    private var role: UInt8 = 0
    private let cursors: [(NSCursor, UInt8)] = [
        (.iBeam, 1), (.iBeamCursorForVerticalLayout, 1), (.pointingHand, 2),
        (.operationNotAllowed, 3), (.openHand, 4), (.closedHand, 4),
        (.resizeLeftRight, 5), (.resizeUpDown, 6),
    ]
    private var wheel: CGFloat = 0
    private var wheelMode = 0
    private var reverseWheel = false
    private var wheelEnabled = true

    func configureWheel(enabled: Bool, direction: Int, reversed: Bool) {
        if wheelMode != direction || reverseWheel != reversed || wheelEnabled != enabled {
            wheel = 0
        }
        wheelMode = direction
        reverseWheel = reversed
        wheelEnabled = enabled
    }

    private var press: NSPoint?
    private var peak: CGFloat = 0
    private var token: Any?
    private var lastTime = 0.0
    private var buttons: UInt8 = 0
    var skin: UInt32 = 0
    var points: UInt32 = 224
    var loading = false
    var activity = true

    func start() {
        stop()
        buttons = UInt8(NSEvent.pressedMouseButtons & 7)
        lastTime = ProcessInfo.processInfo.systemUptime - 1.0 / 60
        activity = true
        let mask: NSEvent.EventTypeMask = [
            .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
            .otherMouseDown, .otherMouseUp, .leftMouseDragged, .rightMouseDragged,
            .otherMouseDragged, .scrollWheel,
        ]
        token = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] event in
            self?.receive(event)
        }
    }

    func stop() {
        if let token { NSEvent.removeMonitor(token) }
        token = nil
        press = nil
        lastOutput = nil
        peak = 0
        wheel = 0
        miaostep_reset()
    }

    private func receive(_ event: NSEvent) {
        let point = event.window?.convertPoint(toScreen: event.locationInWindow) ?? event.locationInWindow
        if event.type == .scrollWheel {
            // Trackpads send fractional points and momentum packets, while
            // notched mice send lines. Keep the fractional part across ticks.
            let delta = event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 3 : 120)
            guard wheelEnabled, delta != 0,
                  !(wheelMode == 1 && delta < 0), !(wheelMode == 2 && delta > 0) else { return }
            wheel = min(480, max(-480, wheel + (reverseWheel ? -delta : delta)))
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
        let updated = down ? buttons | bit : buttons & ~bit
        guard updated != buttons else { return }
        // Advance state at the actual press and release times even when both
        // are between two refreshes. Rasterize only the final visible frame.
        _ = sample(at: point, time: max(lastTime, event.timestamp), buttons: updated, screen: nil)
        activity = true
    }

    func volume(at time: Double) -> Int32 {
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
                for (known, value) in cursors
                where current == known
                    || (current.hotSpot == known.hotSpot && current.image.size == known.image.size
                        && current.image.tiffRepresentation == known.image.tiffRepresentation)
                {
                    role = value
                    break
                }
            }
        }
        return role
    }

    func sample(at point: NSPoint, time: Double, buttons next: UInt8, screen: NSScreen?, volume: Int32 = 0)
        -> MiaoFrame
    {
        var input = MiaoInput()
        let dt = time - lastTime
        if dt > 0.25 { miaostep_reset() }
        input.dt = Float(min(0.1, max(0.0001, dt)))
        lastTime = max(lastTime, time)
        input.x = Float(point.x)
        input.y = -Float(point.y)
        input.role = pointer(at: time, force: next != buttons)
        input.buttons = next
        input.volume = volume
        input.wheel = Int32(wheel)
        wheel -= CGFloat(input.wheel)
        input.skin = skin
        input.points = Float(points)
        input.peak = Float(peak)
        input.loading = loading ? 1 : 0
        // A chord is one drag, from the first press to the last release.
        if next != 0 && buttons == 0 { press = point }
        if next == 0 { press = nil }
        peak = 0
        buttons = next
        if let screen {
            input.paint = 1
            input.scale = Float(screen.backingScaleFactor.rounded())
            let frame = screen.frame
            input.left = Float(point.x - frame.minX)
            input.right = Float(frame.maxX - point.x)
            input.top = Float(frame.maxY - point.y)
            input.bottom = Float(point.y - frame.minY)
            // A shared display seam is not a wall. Only open the part where
            // the adjacent screen exists, including screens at negative x.
            if min(input.left, input.right, input.top, input.bottom) < Float(points) {
                for other in NSScreen.screens where other !== screen {
                    let f = other.frame
                    if point.y >= f.minY && point.y <= f.maxY {
                        if f.maxX == frame.minX { input.left += Float(f.width) }
                        if f.minX == frame.maxX { input.right += Float(f.width) }
                    }
                    if point.x >= f.minX && point.x <= f.maxX {
                        if f.maxY == frame.minY { input.bottom += Float(f.height) }
                        if f.minY == frame.maxY { input.top += Float(f.height) }
                    }
                }
            }
            activity = false
        } else {
            input.scale = Float(
                (NSScreen.screens.first { $0.frame.contains(point) }?.backingScaleFactor ?? 1).rounded())
        }
        return miaostep_frame(input)
    }
}
