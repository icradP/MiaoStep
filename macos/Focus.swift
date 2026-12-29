// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import ScreenCaptureKit

/// Only the display under a stationary cat is sampled. The stream and Rust
/// simulation meet on the main thread, never on a capture worker queue.
final class ScreenFocus: NSObject, SCStreamOutput, SCStreamDelegate {
    private let width = 96, height = 54
    private var stream: SCStream?
    private var display: CGDirectDisplayID?
    private var bounds = MiaoDisplay()
    private var generation = 0
    private var retryAt: TimeInterval = 0
    private var firstFrameDue: TimeInterval?

    func stop() {
        guard display != nil else { return }
        generation &+= 1
        display = nil
        firstFrameDue = nil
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
        if let deadline = firstFrameDue, now > deadline {
            unavailable()
            return
        }
        guard display != id, now >= retryAt else { return }
        stop()
        // Never prompt on startup, on idle or after a denial.
        guard CGPreflightScreenCaptureAccess() else { unavailable(); return }
        miaostep_screen_access(1)
        display = id
        firstFrameDue = now + 3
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
        cfg.width = width * 2
        cfg.height = height * 2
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
              CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(image, .readOnly) == kCVReturnSuccess else { return }
        defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(image) else { return }
        let w = CVPixelBufferGetWidth(image), h = CVPixelBufferGetHeight(image)
        guard w > 0 && h > 0 else { return }
        firstFrameDue = nil
        let stride = CVPixelBufferGetBytesPerRow(image)
        // The window server can align output dimensions. Map the buffer
        // actually delivered to the grid instead of dropping padded frames.
        func luma(_ x: Int, _ y: Int) -> Int {
            let row = base.advanced(by: y * stride).assumingMemoryBound(to: UInt8.self)
            let i = 4 * x
            return Int(row[i]) * 29 + Int(row[i + 1]) * 150 + Int(row[i + 2]) * 77
        }
        var grid = [UInt8](repeating: 0, count: width * height)
        for y in 0..<height {
            let y0 = (4 * y + 1) * h / (4 * height)
            let y1 = (4 * y + 3) * h / (4 * height)
            for x in 0..<width {
                let x0 = (4 * x + 1) * w / (4 * width)
                let x1 = (4 * x + 3) * w / (4 * width)
                let sum = luma(x0, y0) + luma(x0, y1) + luma(x1, y0) + luma(x1, y1)
                grid[y * width + x] = UInt8(sum >> 10)
            }
        }
        grid.withUnsafeBufferPointer { miaostep_screen_grid(bounds, $0.baseAddress, $0.count) }
    }
}
