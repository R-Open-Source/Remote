import UIKit
import WebKit

final class RemoteViewController: UIViewController, WKNavigationDelegate,
                                  WKScriptMessageHandler {
    private let index = Bundle.main.url(forResource: "index", withExtension: "html", subdirectory: "ui")!.absoluteURL.standardizedFileURL
    private var web: WKWebView!
    private var started = false
    private var closed = false
    private let startup = UIStackView()
    private let progress = UIActivityIndicatorView(style: .medium)
    private let startupLabel = UILabel()
    private let retry = UIButton(type: .system)
    private var loadTimer: Timer?
    private var poll: Timer?
    private var sendingFrame = false
    private var pendingFrame: Message?
    private var phase = ""
    private var controlling = false
    private var hasIncoming = false
    private var stopCapture: (() -> Void)?
    private var listener: BroadcastPipe?
    private var pipe: BroadcastPipe?
    private var deadline = DispatchTime.now()
    private var fingerprint: String?
    private weak var sheet: BroadcastSheet?

    private func traceLaunch(_ stage: StaticString) {
        #if targetEnvironment(simulator)
        if ProcessInfo.processInfo.arguments.contains("--check-ui") {
            NSLog("RemoteLaunch: %@", String(describing: stage))
        }
        #endif
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        startup.axis = .vertical
        startup.alignment = .center
        startup.spacing = 12
        startup.translatesAutoresizingMaskIntoConstraints = false
        startupLabel.font = .preferredFont(forTextStyle: .body)
        startupLabel.textColor = .secondaryLabel
        startupLabel.numberOfLines = 0
        startupLabel.textAlignment = .center
        retry.setTitle("重新加载", for: .normal)
        retry.addTarget(self, action: #selector(loadPage), for: .touchUpInside)
        [progress, startupLabel, retry].forEach { startup.addArrangedSubview($0) }
        view.addSubview(startup)
        NSLayoutConstraint.activate([
            startup.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            startup.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            startup.widthAnchor.constraint(lessThanOrEqualTo: view.widthAnchor, multiplier: 0.85)
        ])
        showProgress()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !started, !closed else { return }
        started = true
        traceLaunch("first frame")
        // Render UIKit before opening the shared container, starting Tokio
        // or asking WebKit to create its content process.
        Task { [weak self] in
            await Task.detached(priority: .userInitiated) { Bridge.start() }.value
            guard let self, !self.closed else { return }
            Bridge.send(["type": "machine", "name": UIDevice.current.name])
            self.installPage()
        }
    }

    private func installPage() {
        traceLaunch("native core started")
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.add(self, name: "remote")
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        // Start WebKit with the visible viewport. A cold simulator can run
        // the first navigation before a zero-sized view's first layout pass.
        view.layoutIfNeeded()
        let area = view.safeAreaLayoutGuide
        let initial = area.layoutFrame.isEmpty ? view.bounds : area.layoutFrame
        web = WKWebView(frame: initial, configuration: config)
        web.navigationDelegate = self
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.translatesAutoresizingMaskIntoConstraints = false
        view.insertSubview(web, belowSubview: startup)
        NSLayoutConstraint.activate([
            web.topAnchor.constraint(equalTo: area.topAnchor),
            web.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            web.leadingAnchor.constraint(equalTo: area.leadingAnchor),
            web.trailingAnchor.constraint(equalTo: area.trailingAnchor)
        ])
        loadPage()
    }

    private func showProgress() {
        startup.isHidden = false
        startupLabel.text = "正在打开 Remote…"
        progress.startAnimating()
        retry.isHidden = true
    }

    @objc private func loadPage() {
        guard !closed else { return }
        showProgress()
        view.layoutIfNeeded()
        guard web.window != nil, !web.bounds.isEmpty else {
            loadFailed()
            return
        }
        loadTimer?.invalidate()
        loadTimer = Timer.scheduledTimer(withTimeInterval: 30, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?.loadFailed() }
        }
        traceLaunch("loading local page")
        web.loadFileURL(index, allowingReadAccessTo: index.deletingLastPathComponent())
    }

    private func loadFailed() {
        guard !closed, !startup.isHidden else { return }
        loadTimer?.invalidate()
        progress.stopAnimating()
        startupLabel.text = "未能加载本机登录界面"
        retry.isHidden = false
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        loadFailed()
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        loadFailed()
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        let safe = action.targetFrame?.isMainFrame == true && action.request.url?.standardizedFileURL == index
        decisionHandler(safe ? .allow : .cancel)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        stop()
        sendingFrame = false
        poll?.invalidate()
        poll = nil
        loadPage()
    }

    func close() {
        closed = true
        loadTimer?.invalidate()
        stop()
        poll?.invalidate()
        web?.configuration.userContentController.removeScriptMessageHandler(forName: "remote")
    }

    func releaseInput() {
        if controlling { Bridge.send(["type": "input", "event": ["kind": "release"]]) }
    }

    private func stop() {
        pendingFrame = nil
        stopCapture?()
        stopCapture = nil
        if listener != nil || pipe != nil { endBroadcast() }
        Bridge.stop()
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, message.frameInfo.request.url?.standardizedFileURL == index,
              let text = message.body as? String, text.utf8.count <= 32 * 1024,
              let command = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? Message,
              let type = command["type"] as? String else { return }
        switch type {
        case "ready":
            traceLaunch("local bridge ready")
            loadTimer?.invalidate()
            progress.stopAnimating()
            startup.isHidden = true
            if poll == nil {
                let timer = Timer(timeInterval: 0.025, repeats: true) { [weak self] _ in
                    MainActor.assumeIsolated { self?.tick() }
                }
                RunLoop.main.add(timer, forMode: .common)
                poll = timer
            }
            Bridge.send(["type": "ready"])
        case "logout", "stop":
            stop()
            if type == "logout" { Bridge.send(["type": "logout"]) }
        case "approve" where pipe != nil:
            guard let fingerprint, !fingerprint.isEmpty else { return }
            do {
                try pipe?.write(Data(fingerprint.utf8))
                self.fingerprint = nil
            } catch { endBroadcast("请重新发起屏幕共享。") }
        case "acceptCall" where phase == "idle" && hasIncoming && listener == nil && pipe == nil:
            #if compiler(>=6.4) && canImport(ScreenCaptureKit)
            if #available(iOS 27.0, *) {
                Bridge.send(["type": "acceptCall"])
                return
            }
            #endif
            beginBroadcast()
        case "scan" where phase == "offline" && pipe == nil && listener == nil && presentedViewController == nil:
            let scanner = LinkScanner()
            scanner.modalPresentationStyle = .fullScreen
            scanner.onLink = { [weak self] value in
                guard let self, !self.closed, self.phase == "offline",
                      self.pipe == nil, self.listener == nil else { return }
                Bridge.send(["type": "link", "value": value])
            }
            present(scanner, animated: true)
        case "discoverLan", "cancelLan", "login", "link", "confirmLink", "trust", "authenticate", "deviceKey", "forget", "connectDevice", "refreshDevices", "renameDevice", "approve", "input", "rift":
            if pipe == nil && listener == nil { Bridge.send(command) }
        default:
            break
        }
    }

    private func tick() {
        Bridge.poll { event in
            switch event["type"] as? String {
            case "state":
                phase = event["phase"] as? String ?? ""
                if phase != "live" { pendingFrame = nil }
                controlling = phase == "live" && event["role"] as? String == "viewer" && event["control"] as? Bool == true
                hasIncoming = event["incoming"] is Message
                if listener != nil && !hasIncoming { endBroadcast("对方已取消观看请求。") }
                if phase != "idle" && (listener != nil || pipe != nil) { endBroadcast() }
                if pipe == nil { emit(event) }
            case "frame":
                if phase == "live" { pendingFrame = event }
            case "notice", "lan":
                emit(event)
            case "capture":
                beginCapture()
            case "stopCapture":
                stopCapture?()
                stopCapture = nil
            default:
                break
            }
        }
        if let frame = pendingFrame, !sendingFrame {
            pendingFrame = nil
            emit(frame, frame: true)
        }
        pollBroadcast()
    }

    private func emit(_ payload: Message, frame: Bool = false) {
        #if targetEnvironment(simulator) || targetEnvironment(macCatalyst)
        // Check the first real Rust state, not just the static offline HTML.
        // Only the simulator smoke launch writes a fixed, non-sensitive marker.
        if ProcessInfo.processInfo.arguments.contains("--check-ui"),
           payload["phase"] as? String == "offline" {
            traceLaunch("received offline state")
            let visible = web.window != nil && !web.isHidden && !web.bounds.isEmpty
                && web.frame.intersects(view.bounds)
            web.callAsyncJavaScript("""
                window.remoteEvent(payload);
                const logo = document.querySelector('.brand img');
                await logo.decode();
                await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
                const button = document.querySelector('#signin .primary');
                const field = document.querySelector('#issuer');
                const scan = document.querySelector('#scanCode');
                const rect = button.getBoundingClientRect();
                const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
                return payload.message === '' && payload.platform === 'iOS'
                    && button.contains(hit) && document.getElementById('loginDisplayClip')?.localName === 'clipPath'
                    && scan.getBoundingClientRect().width > 0 && scan.getAttribute('aria-label').includes('扫描')
                    && document.getElementById('searchLan').getBoundingClientRect().width > 0
                    && logo.naturalWidth > 0 && document.styleSheets.length > 0
                    && field.getBoundingClientRect().width > 0 && !field.value && !field.placeholder
                    && button.getBoundingClientRect().height > 0 && button.textContent.includes('继续');
                """, arguments: ["payload": payload], in: nil, in: .page) { result in
                let passed = visible && (try? result.get() as? Bool) == true
                let folder = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
                try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                try? Data((passed ? "ready" : "failed").utf8)
                    .write(to: folder.appendingPathComponent("remote-ui-check"), options: .atomic)
            }
            return
        }
        #endif
        if frame { sendingFrame = true }
        web.callAsyncJavaScript("window.remoteEvent(payload)", arguments: ["payload": payload],
                                in: nil, in: .page) { [weak self] _ in
            if frame { self?.sendingFrame = false }
        }
    }

    private func beginCapture() {
        #if compiler(>=6.4) && canImport(ScreenCaptureKit)
        if #available(iOS 27.0, *) {
            let capture = ModernCapture { [weak self] message in
                self?.stopCapture = nil
                Bridge.send(["type": "captureError", "message": message])
            }
            stopCapture = { capture.stop() }
            capture.start()
            return
        }
        #endif
        Bridge.send(["type": "captureError", "message": "请用系统屏幕直播共享。"])
    }

    private func beginBroadcast() {
        do {
            listener = try BroadcastPipe.open(BroadcastPipe.endpoint(), listen: true)
            deadline = .now() + 90
            let picker = BroadcastSheet()
            picker.isModalInPresentation = true
            picker.sheetPresentationController?.detents = [.medium(), .large()]
            picker.cancel = { [weak self] in self?.stop() }
            sheet = picker
            present(picker, animated: true)
        } catch {
            endBroadcast("无法打开直播扩展，请检查真机签名及 App Group。")
        }
    }

    private func pollBroadcast() {
        do {
            if let listener {
                guard .now() < deadline else { return endBroadcast("等待系统直播超时。") }
                guard let client = try listener.accept() else { return }
                self.listener = nil
                guard let login = remote_export_login() else { return endBroadcast("授权已过期，请重新登录。") }
                defer { remote_free(login) }
                try client.write(Data(bytes: login, count: strlen(login)))
                pipe = client
                sheet?.dismiss(animated: true)
            }
            if let data = try pipe?.read(),
               let state = try JSONSerialization.jsonObject(with: data) as? Message,
               state["type"] as? String == "state", state["role"] as? String == "host" {
                fingerprint = state["phase"] as? String == "verify" ? state["fingerprint"] as? String : nil
                emit(state)
            }
        } catch { endBroadcast("屏幕直播已结束。") }
    }

    private func endBroadcast(_ message: String? = nil) {
        sheet?.dismiss(animated: true)
        listener = nil
        pipe = nil
        fingerprint = nil
        Bridge.send(["type": "ready"])
        if let message { emit(["type": "notice", "message": message]) }
    }
}
