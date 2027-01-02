import AppKit
import WebKit

@main @MainActor
final class Remote: NSObject, NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate, WKScriptMessageHandler {
    private let check = CommandLine.arguments.contains("--check-ui")
    private let index = Bundle.main.resourceURL!.appendingPathComponent("ui/index.html").absoluteURL
    private var window: NSWindow!
    private var webView: WKWebView!
    private var timer: Timer?
    private var pending = false
    private var closing = false
    private var stopButton: NSStatusItem?

    static func main() {
        let app = NSApplication.shared
        let delegate = Remote()
        app.setActivationPolicy(delegate.check ? .accessory : .regular)
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if check {
            remote_start("macOS")
        } else {
            let folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
                .appendingPathComponent("io.github.ayasukaran.remote/Reign", isDirectory: true)
            remote_start_at("macOS", folder.path)
            DistributedNotificationCenter.default().addObserver(
                self, selector: #selector(screenLocked(_:)),
                name: NSNotification.Name("com.apple.screenIsLocked"), object: nil)
            let name = Host.current().localizedName ?? ProcessInfo.processInfo.hostName
            if let data = try? JSONSerialization.data(withJSONObject: ["type": "machine", "name": name]) {
                remote_command(String(decoding: data, as: UTF8.self))
            }
        }
        installMenus()
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.userContentController.add(self, name: "remote")
        webView = WKWebView(frame: .zero, configuration: config)
        webView.navigationDelegate = self
        webView.allowsLinkPreview = false
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1040, height: 700),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Remote"
        // Keep the system drag region and traffic lights above the web content.
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        window.backgroundColor = .white
        window.contentMinSize = NSSize(width: 440, height: 480)
        window.contentView = webView
        window.delegate = self
        window.center()
        if check {
            DispatchQueue.main.asyncAfter(deadline: .now() + 15) { exit(1) }
        } else {
            window.setFrameAutosaveName("RemoteMain")
            window.makeKeyAndOrderFront(nil)
            if #available(macOS 14, *) { NSApp.activate() }
            else { NSApp.activate(ignoringOtherApps: true) }
        }

        // Network operations belong to the native core. The web process may only
        // load packaged files and local image data, even if the page's CSP changes.
        let rules = #"""
        [
            {"trigger":{"url-filter":".*"},"action":{"type":"block"}},
            {"trigger":{"url-filter":"^file://"},"action":{"type":"ignore-previous-rules"}},
            {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},
            {"trigger":{"url-filter":"^blob:"},"action":{"type":"ignore-previous-rules"}}
        ]
        """#
        WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "Remote-local-only", encodedContentRuleList: rules
        ) { [weak self] rule, _ in
            guard let self, !self.closing else { return }
            guard let rule else { self.fail(); return }
            self.webView.configuration.userContentController.add(rule)
            self.webView.loadFileURL(self.index, allowingReadAccessTo: self.index.deletingLastPathComponent())
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        let local = action.targetFrame?.isMainFrame == true && action.request.url == index
        decisionHandler(local && timer == nil && !closing ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
                 withError error: Error) { fail() }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { fail() }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { fail() }

    func userContentController(_ userContentController: WKUserContentController,
                               didReceive message: WKScriptMessage) {
        guard !closing, message.webView === webView, message.frameInfo.isMainFrame,
              message.frameInfo.request.url == index, let json = message.body as? String,
              json.utf8.count <= 32 * 1024,
              let object = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
              let type = object["type"] as? String,
              ["ready", "discoverLan", "cancelLan", "login", "link", "confirmLink", "trust", "authenticate", "deviceKey", "forget",
               "connectDevice", "refreshDevices", "renameDevice", "quickLogin", "quickDecide",
               "logout", "approve", "stop", "input", "rift"].contains(type)
        else { return }
        if type == "ready", timer == nil {
            let poll = Timer(timeInterval: 0.024, target: self, selector: #selector(pump),
                             userInfo: nil, repeats: true)
            timer = poll
            RunLoop.main.add(poll, forMode: .common)
        }
        guard timer != nil, !check || type == "ready" else { return }
        json.withCString { remote_command($0) }
    }

    @objc private func pump() {
        guard !pending, !closing else { return }
        var events = [[String: Any]]()
        for _ in 0..<12 {
            guard let value = remote_poll() else { break }
            defer { remote_free(value) }
            let data = Data(bytes: value, count: strlen(value))
            guard let event = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let type = event["type"] as? String else { fail(); return }
            switch type {
            case "state":
                let sharing = (event["phase"] as? String) == "live" && (event["role"] as? String) == "host"
                showStopButton(sharing)
                events.append(event)
            case "frame", "notice", "lan":
                events.append(event)
            default: break
            }
        }
        guard !events.isEmpty else { return }

        // Never concatenate untrusted peer data with JavaScript source. One
        // outstanding delivery at a time keeps a slow web process bounded.
        pending = true
        webView.callAsyncJavaScript("""
            for (const event of events) window.remoteEvent(event);
            return events.some(e => e.type === 'state' && e.phase === 'offline')
                && document.styleSheets.length > 0
                && !document.getElementById("issuer").value
                && !document.getElementById("issuer").placeholder
                && document.getElementById("searchLan").getBoundingClientRect().width > 0;
            """, arguments: ["events": events], in: nil, in: .page) { [weak self] result in
                guard let self, !self.closing else { return }
                self.pending = false
                switch result {
                case .failure: self.fail()
                case .success(let value):
                    if self.check && value as? Bool == true {
                        print("Remote macOS UI and native bridge OK")
                        exit(0)
                    }
                }
        }
    }

    private func showStopButton(_ visible: Bool) {
        if visible && stopButton == nil {
            let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
            item.button?.title = "停止共享"
            item.button?.image = NSImage(systemSymbolName: "stop.circle.fill", accessibilityDescription: nil)
            item.button?.imagePosition = .imageLeading
            item.button?.target = self
            item.button?.action = #selector(stop)
            stopButton = item
        } else if !visible, let item = stopButton {
            NSStatusBar.system.removeStatusItem(item)
            stopButton = nil
        }
    }

    @objc private func stop() { remote_command(#"{"type":"stop"}"#) }
    @objc private func screenLocked(_ notification: Notification) { stop() }

    private func shutdown() {
        guard !closing else { return }
        closing = true
        DistributedNotificationCenter.default().removeObserver(self)
        remote_command(#"{"type":"shutdown"}"#)
        timer?.invalidate()
        webView.configuration.userContentController.removeScriptMessageHandler(forName: "remote")
        showStopButton(false)
    }

    private func fail() {
        guard !closing else { return }
        shutdown()
        if check { exit(1) }
        let alert = NSAlert()
        alert.messageText = "Remote 界面加载失败"
        alert.informativeText = "已停止当前会话。请重新打开应用，或检查安装包是否完整。"
        alert.runModal()
        NSApp.terminate(nil)
    }

    func windowWillClose(_ notification: Notification) { shutdown() }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        shutdown()
        // Release held input and withdraw the local login offer on normal exit.
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(800)) {
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    private func installMenus() {
        let main = NSMenu()
        func menu(_ name: String) -> NSMenu {
            let submenu = NSMenu(title: name)
            main.addItem(withTitle: name, action: nil, keyEquivalent: "").submenu = submenu
            return submenu
        }
        let app = menu("Remote")
        app.addItem(withTitle: "关于 Remote", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "隐藏 Remote", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(withTitle: "退出 Remote", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let edit = menu("编辑")
        edit.addItem(withTitle: "撤销", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "重做", action: Selector(("redo:")), keyEquivalent: "Z")
        edit.addItem(.separator())
        edit.addItem(withTitle: "剪切", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "复制", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "粘贴", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "全选", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        let window = menu("窗口")
        window.addItem(withTitle: "最小化", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        window.addItem(withTitle: "关闭", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        window.addItem(withTitle: "切换全屏", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f")
            .keyEquivalentModifierMask = [.control, .command]
        NSApp.mainMenu = main
        NSApp.windowsMenu = window
    }
}
