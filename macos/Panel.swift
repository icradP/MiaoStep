// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import UniformTypeIdentifiers
import WebKit

private final class MiaoSchemeHandler: NSObject, WKURLSchemeHandler {
    func webView(_ webView: WKWebView, start urlSchemeTask: any WKURLSchemeTask) {
        guard let url = urlSchemeTask.request.url else {
            urlSchemeTask.didFailWithError(URLError(.badURL))
            return
        }
        var rawPath = url.path.isEmpty ? "/index.html" : url.path
        if let query = url.query, !query.isEmpty {
            rawPath += "?" + query
        }
        var mimePtr: UnsafePointer<CChar>?
        var length: Int = 0
        let bytesPtr = rawPath.withCString { cPath in
            miaostep_panel_get(cPath, &mimePtr, &length)
        }
        guard let ptr = bytesPtr else {
            let resp = HTTPURLResponse(url: url, statusCode: 404, httpVersion: "HTTP/1.1", headerFields: nil)!
            urlSchemeTask.didReceive(resp)
            urlSchemeTask.didFinish()
            return
        }
        let data = Data(bytes: ptr, count: length)
        miaostep_free_bytes(ptr, length)
        let mime = mimePtr.map { String(cString: $0) } ?? "application/octet-stream"
        let headers = [
            "Content-Type": mime,
            "Content-Length": "\(data.count)",
            "Cache-Control": "no-store",
        ]
        let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: headers)!
        urlSchemeTask.didReceive(response)
        urlSchemeTask.didReceive(data)
        urlSchemeTask.didFinish()
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: any WKURLSchemeTask) {}
}

private final class MiaoRpcHandler: NSObject, WKScriptMessageHandlerWithReply {
    func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage,
        replyHandler: @escaping (Any?, String?) -> Void
    ) {
        let payload: String
        if let s = message.body as? String {
            payload = s
        } else if JSONSerialization.isValidJSONObject(message.body),
                  let d = try? JSONSerialization.data(withJSONObject: message.body),
                  let s = String(data: d, encoding: .utf8)
        {
            payload = s
        } else {
            replyHandler(#"{"ok":false,"error":"请求格式错误"}"#, nil)
            return
        }
        if payload.contains("control_access"),
           let request = try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any],
           request["cmd"] as? String == "control_access" {
            guard message.frameInfo.isMainFrame, let page = message.frameInfo.request.url,
                  page.scheme == "miaostep", page.host == "app" else {
                replyHandler(nil, "请在喵步设置中检查权限")
                return
            }
            let prompt = (request["args"] as? [String: Any])?["prompt"] as? Bool == true
            let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
            let trusted = AXIsProcessTrustedWithOptions([key: prompt] as CFDictionary)
            replyHandler(["ok": true, "data": trusted], nil)
            return
        }
        let outPtr = payload.withCString { miaostep_panel_rpc($0) }
        guard let ptr = outPtr else {
            replyHandler(#"{"ok":false,"error":"内部调用失败"}"#, nil)
            return
        }
        let reply = String(cString: ptr)
        miaostep_free_string(ptr)
        replyHandler(reply, nil)
    }
}

private final class TitlebarDragView: NSView {
    override var mouseDownCanMoveWindow: Bool { true }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2 {
            window?.zoom(nil)
        } else {
            window?.performDrag(with: event)
        }
    }
}

final class PanelWindow: NSWindow, WKUIDelegate, WKNavigationDelegate, WKDownloadDelegate {
    private let webView: WKWebView
    private var pendingDownloadDestination: URL?

    init() {
        let rect = NSRect(x: 0, y: 0, width: 1000, height: 690)
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(MiaoSchemeHandler(), forURLScheme: "miaostep")
        config.userContentController.addScriptMessageHandler(
            MiaoRpcHandler(), contentWorld: .page, name: "miaostep")

        let wv = WKWebView(frame: rect, configuration: config)
        wv.setValue(false, forKey: "drawsBackground")
        wv.autoresizingMask = [.width, .height]
        self.webView = wv

        super.init(
            contentRect: rect,
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        title = "MiaoStep"
        titleVisibility = .hidden
        titlebarAppearsTransparent = true
        let tb = NSToolbar(identifier: "MiaoStepPanelToolbar")
        tb.showsBaselineSeparator = false
        toolbar = tb
        toolbarStyle = .unified
        isOpaque = false
        backgroundColor = .clear
        minSize = NSSize(width: 820, height: 540)
        isReleasedWhenClosed = false
        collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]

        let container = NSView(frame: rect)
        container.autoresizingMask = [.width, .height]

        let sidebarWidth: CGFloat = 216
        let vibrancy = NSVisualEffectView(
            frame: NSRect(x: 0, y: 0, width: sidebarWidth, height: rect.height)
        )
        vibrancy.material = .sidebar
        vibrancy.blendingMode = .behindWindow
        vibrancy.state = .active
        vibrancy.autoresizingMask = [.height, .maxXMargin]

        let dragStrip = TitlebarDragView(
            frame: NSRect(x: 92, y: rect.height - 46, width: rect.width - 92, height: 46)
        )
        dragStrip.autoresizingMask = [.width, .minYMargin]

        container.addSubview(vibrancy)
        container.addSubview(wv)
        container.addSubview(dragStrip)
        contentView = container

        wv.uiDelegate = self
        wv.navigationDelegate = self
        center()
        wv.load(URLRequest(url: URL(string: "miaostep://app/index.html")!))
    }

    func syncDesktopControls() {
        webView.evaluateJavaScript("window.dispatchEvent(new Event('miaostep-controls'))")
    }

    func present() {
        syncDesktopControls()
        if isMiniaturized { deminiaturize(nil) }
        NSApp.activate(ignoringOtherApps: true)
        makeKeyAndOrderFront(nil)
    }

    override func cancelOperation(_ sender: Any?) {
        performClose(sender)
    }

    // Native confirm() dialog for WKWebView
    func webView(
        _ webView: WKWebView,
        runJavaScriptConfirmPanelWithMessage message: String,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping (Bool) -> Void
    ) {
        let alert = NSAlert()
        alert.messageText = "喵步"
        alert.informativeText = message
        alert.addButton(withTitle: "确定")
        alert.addButton(withTitle: "取消")
        alert.beginSheetModal(for: self) { resp in
            completionHandler(resp == .alertFirstButtonReturn)
        }
    }

    // Native prompt() dialog for renaming layers
    func webView(
        _ webView: WKWebView,
        runJavaScriptTextInputPanelWithPrompt prompt: String,
        defaultText: String?,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping (String?) -> Void
    ) {
        let alert = NSAlert()
        alert.messageText = prompt
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 240, height: 24))
        field.stringValue = defaultText ?? ""
        alert.accessoryView = field
        alert.addButton(withTitle: "确定")
        alert.addButton(withTitle: "取消")
        alert.beginSheetModal(for: self) { resp in
            completionHandler(resp == .alertFirstButtonReturn ? field.stringValue : nil)
        }
    }

    // Native file picker for <input type="file"> (JSON import & reference photo)
    func webView(
        _ webView: WKWebView,
        runOpenPanelWith parameters: WKOpenPanelParameters,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping ([URL]?) -> Void
    ) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = parameters.allowsMultipleSelection
        panel.beginSheetModal(for: self) { resp in
            completionHandler(resp == .OK ? panel.urls : nil)
        }
    }

    // Support <a download="..."> Blob export
    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        preferences: WKWebpagePreferences,
        decisionHandler: @escaping (WKNavigationActionPolicy, WKWebpagePreferences) -> Void
    ) {
        if navigationAction.shouldPerformDownload {
            decisionHandler(.download, preferences)
        } else {
            decisionHandler(.allow, preferences)
        }
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
    ) {
        decisionHandler(navigationResponse.canShowMIMEType ? .allow : .download)
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        download.delegate = self
    }

    func download(
        _ download: WKDownload,
        decideDestinationUsing response: URLResponse,
        suggestedFilename: String,
        completionHandler: @escaping (URL?) -> Void
    ) {
        let save = NSSavePanel()
        save.nameFieldStringValue = suggestedFilename.isEmpty ? "50-CustomCat.json" : suggestedFilename
        save.canCreateDirectories = true
        save.beginSheetModal(for: self) { resp in
            completionHandler(resp == .OK ? save.url : nil)
        }
    }
}
