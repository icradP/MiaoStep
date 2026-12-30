// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import ScreenCaptureKit

/// Share each occupied display's small stream between gaze and lighting.
/// Lighting never enables the gaze detector, nor does gaze enable colour sampling.
final class ScreenFocus {
    private var feeds: [CGDirectDisplayID: DisplayFeed] = [:]
    private var nextScan: TimeInterval = 0

    func stop() {
        for feed in feeds.values { feed.stop() }
        feeds.removeAll()
        nextScan = 0
        miaostep_light_stop()
    }

    // Returning from Privacy & Security should not keep a failed display
    // in backoff. Leave any running capture and its colour history intact.
    func retryUnavailable() {
        nextScan = 0
        for feed in feeds.values { feed.retryUnavailable() }
    }

    func update(_ screens: [NSScreen], now: TimeInterval) {
        guard now >= nextScan else { return }
        nextScan = now + 0.10
        var x: Float = 0, y: Float = 0
        let mode = miaostep_screen_mode(&x, &y)
        if mode == 1 { miaostep_screen_access(CGPreflightScreenCaptureAccess() ? 1 : 0) }
        let gaze = mode == 2 ? screenContaining(NSPoint(x: CGFloat(x), y: -CGFloat(y)), in: screens) : nil
        var live = Set<CGDirectDisplayID>()
        for screen in screens {
            let r = screen.frame
            let bounds = MiaoDisplay(left: Float(r.minX), top: -Float(r.maxY),
                                     right: Float(r.maxX), bottom: -Float(r.minY))
            let observe = screen === gaze
            let rate = miaostep_light_rate(bounds)
            guard observe || rate != 0,
                  let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
            else { continue }
            let id = number.uint32Value
            live.insert(id)
            let feed = feeds[id] ?? DisplayFeed()
            feeds[id] = feed
            feed.update(id, bounds: bounds, observe: observe, lightRate: rate, now: now)
        }
        for id in feeds.keys.filter({ !live.contains($0) }) { feeds.removeValue(forKey: id)?.stop() }
    }
}

private final class DisplayFeed: NSObject, SCStreamOutput, SCStreamDelegate {
    private var observe = false
    private var light = false
    private var lightRate: UInt8 = 0
    private var compatibilitySize = false
    private var applied: CaptureFormat?
    private var configuring = false
    private let queue = DispatchQueue(label: "app.miaostep.display-grid", qos: .utility)
    private let gridLock = NSLock()
    private var sampling = GridRequest(observe: false, light: false)
    private let pending = DispatchSemaphore(value: 1)
    private var stream: SCStream?
    private var display: CGDirectDisplayID?
    private var bounds = MiaoDisplay()
    private var generation = 0
    private var retryAt: TimeInterval = 0
    private var firstFrameDue: TimeInterval?

    func retryUnavailable() {
        if display == nil { retryAt = 0 }
    }

    func stop() {
        if light { miaostep_light_remove(bounds, 0) }
        generation &+= 1
        gridLock.withLock { sampling = GridRequest(observe: false, light: false) }
        applied = nil
        configuring = false
        display = nil
        firstFrameDue = nil
        let old = stream
        stream = nil
        old?.stopCapture { _ in }
    }

    private var format: CaptureFormat {
        // Motion recognition needs the original luminance resolution. No
        // second stream is opened for lighting when gaze is already active.
        CaptureFormat(detailed: observe || compatibilitySize,
                      hz: observe || compatibilitySize ? 5 : max(1, lightRate))
    }

    private func failedCapture() {
        if !observe && !compatibilitySize && CGPreflightScreenCaptureAccess() {
            // Some displays or OS versions can decline a very small surface.
            // Try the previously supported format once before using fallback colour.
            compatibilitySize = true
            stop()
        } else {
            unavailable()
        }
    }

    private func unavailable() {
        stop()
        if observe { miaostep_screen_access(0) }
        if light { miaostep_light_remove(bounds, 1) }
        retryAt = ProcessInfo.processInfo.systemUptime + 4
    }

    func update(_ id: CGDirectDisplayID, bounds next: MiaoDisplay, observe: Bool,
                lightRate: UInt8, now: TimeInterval) {
        let light = lightRate != 0
        if bounds.left != next.left || bounds.top != next.top ||
            bounds.right != next.right || bounds.bottom != next.bottom {
            stop()
            bounds = next
        }
        if self.light && !light { miaostep_light_remove(bounds, 0) }
        self.light = light
        self.observe = observe
        self.lightRate = lightRate
        gridLock.withLock { sampling = GridRequest(observe: observe, light: light) }
        if let deadline = firstFrameDue, now > deadline {
            failedCapture()
            return
        }
        if display == id {
            updateFormat()
            return
        }
        guard now >= retryAt else { return }
        // Only an explicit click in Settings may request screen access.
        guard CGPreflightScreenCaptureAccess() else { unavailable(); return }
        if observe { miaostep_screen_access(1) }
        display = id
        firstFrameDue = now + 3
        let ticket = generation
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { [weak self] content, _ in
            DispatchQueue.main.async {
                guard let self, self.generation == ticket else { return }
                guard let content, let source = content.displays.first(where: { $0.displayID == id })
                else { self.unavailable(); return }
                self.start(source, excluding: content.applications.filter { $0.processID == getpid() })
            }
        }
    }

    private func updateFormat() {
        let desired = format
        guard !configuring, applied != desired, let stream else { return }
        configuring = true
        stream.updateConfiguration(desired.configuration()) { [weak self, weak stream] error in
            DispatchQueue.main.async {
                guard let self, let stream, self.stream === stream else { return }
                self.configuring = false
                if error != nil { self.failedCapture(); return }
                self.applied = desired
                self.updateFormat()
            }
        }
    }

    private func start(_ source: SCDisplay, excluding apps: [SCRunningApplication]) {
        let filter = SCContentFilter(display: source, excludingApplications: apps, exceptingWindows: [])
        let initial = format
        let capture = SCStream(filter: filter, configuration: initial.configuration(), delegate: self)
        do {
            try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
        } catch {
            unavailable()
            return
        }
        stream = capture
        configuring = true
        capture.startCapture { [weak self, weak capture] error in
            DispatchQueue.main.async {
                guard let self, let capture, self.stream === capture else { return }
                self.configuring = false
                if error != nil { self.failedCapture(); return }
                self.applied = initial
                self.updateFormat()
            }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            if self?.stream === stream { self?.unavailable() }
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        // Never queue video frames on the UI thread. Only one compact result
        // may be in flight, even while the settings window is being resized.
        guard type == .screen, pending.wait(timeout: .now()) == .success else { return }
        let plan = gridLock.withLock { sampling }
        guard let grid = plan.read(sampleBuffer) else { pending.signal(); return }
        DispatchQueue.main.async { [weak self, weak stream, pending] in
            defer { pending.signal() }
            guard let self, let stream, self.stream === stream else { return }
            self.firstFrameDue = nil
            if self.observe && !grid.luma.isEmpty {
                grid.luma.withUnsafeBufferPointer { miaostep_screen_grid(self.bounds, $0.baseAddress, $0.count) }
            }
            if self.light && !grid.colors.isEmpty {
                grid.colors.withUnsafeBufferPointer { miaostep_light_grid(self.bounds, $0.baseAddress, $0.count) }
            }
        }
    }
}

private struct CaptureFormat: Equatable {
    let detailed: Bool
    let hz: UInt8

    func configuration() -> SCStreamConfiguration {
        let cfg = SCStreamConfiguration()
        cfg.width = detailed ? 192 : 32
        cfg.height = detailed ? 108 : 18
        cfg.preservesAspectRatio = false
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(hz))
        cfg.queueDepth = 3
        cfg.pixelFormat = kCVPixelFormatType_32BGRA
        cfg.showsCursor = false
        cfg.capturesAudio = false
        return cfg
    }
}

private struct GridRequest {
    let observe: Bool
    let light: Bool

    func read(_ sample: CMSampleBuffer) -> (luma: [UInt8], colors: [UInt32])? {
        guard observe || light, sample.isValid else { return nil }
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
            as? [[SCStreamFrameInfo: Any]],
           let raw = attachments.first?[.status] as? Int, raw != SCFrameStatus.complete.rawValue {
            return nil
        }
        guard let image = sample.imageBuffer,
              CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(image, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(image) else { return nil }
        let w = CVPixelBufferGetWidth(image), h = CVPixelBufferGetHeight(image)
        let stride = CVPixelBufferGetBytesPerRow(image)
        guard w > 0, h > 0, stride >= w * 4 else { return nil }
        // A pending resize may finish after gaze turned on. Do not feed a
        // magnified colour palette to the motion detector as a new screen.
        let detailed = observe && w >= 96 && h >= 54
        guard light || detailed else { return nil }
        let width = detailed ? 96 : 32, height = detailed ? 54 : 18
        var grid = detailed ? [UInt8](repeating: 0, count: width * height) : []
        var colors = light ? [UInt32](repeating: 0, count: width * height) : []
        if !detailed && w == width && h == height {
            // BGRA on little-endian Macs is already 0xAARRGGBB. Skip padding.
            colors.withUnsafeMutableBytes { dst in
                for y in 0..<height {
                    dst.baseAddress!.advanced(by: y*width*4).copyMemory(
                        from: base.advanced(by: y*stride), byteCount: width*4)
                }
            }
            return (grid, colors)
        }
        for y in 0..<height {
            let row0 = base.advanced(by: (4*y+1)*h/(4*height) * stride).assumingMemoryBound(to: UInt8.self)
            let row1 = base.advanced(by: (4*y+3)*h/(4*height) * stride).assumingMemoryBound(to: UInt8.self)
            for x in 0..<width {
                let x0 = (4*x+1)*w/(4*width)*4
                let x1 = (4*x+3)*w/(4*width)*4
                func sum(_ k: Int) -> Int {
                    Int(row0[x0+k]) + Int(row1[x0+k]) + Int(row0[x1+k]) + Int(row1[x1+k])
                }
                let b = sum(0), g = sum(1), r = sum(2)
                let i = y * width + x
                if detailed { grid[i] = UInt8((b * 29 + g * 150 + r * 77) >> 10) }
                if light { colors[i] = UInt32((r >> 2) << 16 | (g >> 2) << 8 | (b >> 2)) }
            }
        }
        return (grid, colors)
    }
}
