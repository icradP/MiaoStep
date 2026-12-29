// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import ScreenCaptureKit

/// Only the display under a seated cat is sampled. The stream and Rust
/// simulation meet on the main thread, never on a capture worker queue.
final class ScreenFocus: NSObject, SCStreamOutput, SCStreamDelegate {
    private let width = 96, height = 54
    private var stream: SCStream?
    private var display: CGDirectDisplayID?
    private var bounds = MiaoDisplay()
    private var generation = 0
    private var retryAt: TimeInterval = 0

    func stop() {
        guard display != nil else { return }
        generation &+= 1
        display = nil
        let old = stream
        stream = nil
        old?.stopCapture { _ in }
    }

    private func unavailable() {
        stop()
        miaostep_screen_access(0)
        retryAt = ProcessInfo.processInfo.systemUptime + 4
    }

    func update(_ screens: [NSScreen], now: TimeInterval) {
        var x: Float = 0, y: Float = 0
        let mode = miaostep_screen_mode(&x, &y)
        if mode == 1 { miaostep_screen_access(CGPreflightScreenCaptureAccess() ? 1 : 0) }
        guard mode == 2,
              let screen = screenContaining(NSPoint(x: CGFloat(x), y: -CGFloat(y)), in: screens),
              let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
        else {
            stop()
            return
        }
        let id = number.uint32Value
        guard display != id, now >= retryAt else { return }
        stop()
        // Never prompt on startup, on idle or after a denial.
        guard CGPreflightScreenCaptureAccess() else { unavailable(); return }
        miaostep_screen_access(1)
        display = id
        let rect = screen.frame
        bounds = MiaoDisplay(left: Float(rect.minX), top: -Float(rect.maxY),
                             right: Float(rect.maxX), bottom: -Float(rect.minY))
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

    private func start(_ source: SCDisplay, excluding apps: [SCRunningApplication]) {
        let filter = SCContentFilter(display: source, excludingApplications: apps, exceptingWindows: [])
        let cfg = SCStreamConfiguration()
        cfg.width = width
        cfg.height = height
        cfg.preservesAspectRatio = false
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: 5)
        cfg.queueDepth = 3
        cfg.pixelFormat = kCVPixelFormatType_32BGRA
        cfg.showsCursor = false
        cfg.capturesAudio = false
        let capture = SCStream(filter: filter, configuration: cfg, delegate: self)
        do {
            try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: .main)
        } catch {
            unavailable()
            return
        }
        stream = capture
        capture.startCapture { [weak self, weak capture] error in
            DispatchQueue.main.async {
                guard let self, let capture, self.stream === capture else { return }
                if error != nil { self.unavailable() }
            }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            if self?.stream === stream { self?.unavailable() }
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard self.stream === stream, type == .screen,
              let image = sampleBuffer.imageBuffer,
              CVPixelBufferGetWidth(image) == width, CVPixelBufferGetHeight(image) == height,
              CVPixelBufferLockBaseAddress(image, .readOnly) == kCVReturnSuccess else { return }
        defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(image) else { return }
        let stride = CVPixelBufferGetBytesPerRow(image)
        var grid = [UInt8](repeating: 0, count: width * height)
        for y in 0..<height {
            let row = base.advanced(by: y * stride).assumingMemoryBound(to: UInt8.self)
            for x in 0..<width {
                let i = 4 * x
                let sum = Int(row[i]) * 29 + Int(row[i + 1]) * 150 + Int(row[i + 2]) * 77
                grid[y * width + x] = UInt8(sum >> 8)
            }
        }
        grid.withUnsafeBufferPointer { miaostep_screen_grid(bounds, $0.baseAddress, $0.count) }
    }
}
