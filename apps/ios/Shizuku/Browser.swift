import SwiftUI
import WebKit

/// One tab. iOS browsers use WebKit; see README.md.
@Observable final class Tab: NSObject, Identifiable, WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate, UIScrollViewDelegate {
    private static var last = 0
    let number: Int
    let isPrivate: Bool
    /// The AI works here.
    let ai: Bool
    /// Tabs this one opened, for the AI.
    @ObservationIgnored var opened: [Int] = []
    /// When an AI last looked at the page while everything is handed over.
    @ObservationIgnored var held = Date.distantPast
    /// An AI works here, so the page has to go on behind others.
    var staged = false
    /// What the page has asked, for the AI.
    @ObservationIgnored var told: [String] = []
    /// The page's questions are agreed to for now, with this text.
    @ObservationIgnored var agrees: String?
    /// An AI is at work here with everything handed over. A little later the page's questions are the user's again.
    var driven: Bool { browser?.ai.free == true && held.timeIntervalSinceNow > -15 }
    /// Extensions running in the page.
    @ObservationIgnored var running: Set<String> = []
    var url = ""
    var title = ""
    var progress = 1.0
    var canGoBack = false
    var canGoForward = false
    var error: String?
    /// A new page is on its way: the view already tells its address but still holds the old one.
    @ObservationIgnored var coming = false
    private(set) var web: WKWebView?
    @ObservationIgnored weak var browser: Browser?
    @ObservationIgnored private var watch: [NSKeyValueObservation] = []
    @ObservationIgnored private var lastY = 0.0

    init(_ page: Page, isPrivate: Bool, ai: Bool = false, browser: Browser) {
        Self.last += 1
        number = Self.last
        self.ai = ai
        self.isPrivate = isPrivate
        self.browser = browser
        url = page.url
        title = page.title
    }

    var label: String {
        if !title.isEmpty { return title }
        return url.isEmpty ? (isPrivate ? "プライベートタブ" : "新しいタブ") : Core.host(url)
    }

    @discardableResult
    func makeWeb(_ given: WKWebViewConfiguration? = nil) -> WKWebView {
        if let web { return web }
        let config = given ?? WKWebViewConfiguration()
        if given == nil {
            config.websiteDataStore = !isPrivate ? .default() : (ai ? browser?.aiStore : browser?.privateStore) ?? .nonPersistent()
            config.allowsInlineMediaPlayback = true
        } else {
            // Shared with the page that opened this one, which must keep its own.
            config.userContentController = WKUserContentController()
        }
        browser?.protect.extend(config.userContentController)
        browser?.protect.apply(config.userContentController, url)
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = self
        web.uiDelegate = self
        web.scrollView.delegate = self
        web.allowsBackForwardNavigationGestures = true
        web.isFindInteractionEnabled = true
        web.scrollView.contentInsetAdjustmentBehavior = .always
        watch = [
            web.observe(\.url) { [weak self] web, _ in MainActor.assumeIsolated { if let u = web.url { self?.url = u.absoluteString } } },
            web.observe(\.title) { [weak self] web, _ in MainActor.assumeIsolated {
                guard let self else { return }
                self.title = web.title ?? ""
                // It often comes after the page has loaded, when the history already has it.
                if !self.title.isEmpty, !self.isPrivate, !self.ai, !self.coming { Core.retitle(Page(url: self.url, title: self.title)) }
            } },
            web.observe(\.estimatedProgress) { [weak self] web, _ in MainActor.assumeIsolated { self?.progress = web.estimatedProgress } },
            web.observe(\.canGoBack) { [weak self] web, _ in MainActor.assumeIsolated { self?.canGoBack = web.canGoBack } },
            web.observe(\.canGoForward) { [weak self] web, _ in MainActor.assumeIsolated { self?.canGoForward = web.canGoForward } },
        ]
        self.web = web
        return web
    }

    func load(_ target: URL) {
        error = nil
        coming = true
        url = target.absoluteString
        makeWeb().load(URLRequest(url: target))
    }

    func drop() {
        web?.stopLoading()
        watch = []
        web = nil
    }

    /// Restored tabs load only when first shown.
    func wake() {
        if web == nil, let target = URL(string: url), !url.isEmpty { load(target) }
    }

    func scrollViewDidScroll(_ view: UIScrollView) {
        let y = view.contentOffset.y + view.adjustedContentInset.top
        let delta = y - lastY
        if y < 8 || delta < -6 { browser?.compact = false; lastY = y }
        else if delta > 6 { if view.isTracking || view.isDecelerating { browser?.compact = true }; lastY = y }
    }

    // MARK: Navigation

    func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        if action.shouldPerformDownload { return ai ? .cancel : .download }
        guard let target = action.request.url, let scheme = target.scheme?.lowercased() else { return .cancel }
        if action.targetFrame?.isMainFrame == true { browser?.protect.apply(web.configuration.userContentController, target.absoluteString) }
        if ["http", "https", "about", "blob", "data"].contains(scheme) { return .allow }
        if driven { told.append("別のアプリへのリンク「\(target.absoluteString.prefix(200))」→ 開いていません"); return .cancel }
        if action.navigationType == .linkActivated, !ai,
           await browser?.confirm("別のアプリで開きますか？", String(target.absoluteString.prefix(200)), yes: "開く") == true {
            await UIApplication.shared.open(target)
        }
        return .cancel
    }

    func webView(_ web: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        response.canShowMIMEType ? .allow : ai ? .cancel : .download
    }

    func webView(_ web: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) { error = nil; coming = true }
    func webView(_ web: WKWebView, didCommit navigation: WKNavigation!) { running = []; coming = false }
    func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) {
        error = nil
        if !isPrivate && !ai { Core.visit(Page(url: url, title: web.title ?? "")) }
    }
    func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError failure: any Error) {
        coming = false
        // Cancelled loads and downloads are not failures.
        let e = failure as NSError
        if e.code != NSURLErrorCancelled && !(e.domain == "WebKitErrorDomain" && e.code == 102) { error = e.localizedDescription }
    }
    func webViewWebContentProcessDidTerminate(_ web: WKWebView) { error = "ページの表示が停止しました" }

    // MARK: Pages asking for something

    func webView(_ web: WKWebView, createWebViewWith config: WKWebViewConfiguration, for action: WKNavigationAction,
                 windowFeatures: WKWindowFeatures) -> WKWebView? {
        browser?.openChild(of: self, config)
    }
    func webViewDidClose(_ web: WKWebView) { browser?.close(self) }

    func webView(_ web: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async {
        // Nobody looks at the AI's pages.
        if ai { return }
        if driven { told.append("お知らせ「\(message)」"); return }
        _ = await browser?.confirm("\(frame.securityOrigin.host) からのメッセージ", message, yes: "OK", no: nil)
    }
    func webView(_ web: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async -> Bool {
        if ai { return false }
        if driven { told.append("確認「\(message)」→ \(agrees == nil ? "キャンセル" : "OK")"); return agrees != nil }
        return await browser?.confirm("\(frame.securityOrigin.host) からの確認", message, yes: "OK") ?? false
    }
    func webView(_ web: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?,
                 initiatedByFrame frame: WKFrameInfo) async -> String? {
        if ai { return nil }
        if driven { told.append("入力の求め「\(prompt)」→ \(agrees == nil ? "キャンセル" : "OK")"); return agrees }
        return await browser?.input("\(frame.securityOrigin.host) への入力", prompt, defaultText ?? "")
    }
    func webView(_ web: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin, initiatedBy frame: WKFrameInfo,
                 type: WKMediaCaptureType) async -> WKPermissionDecision {
        if ai { return .deny }
        let what = switch type { case .camera: "カメラ"; case .microphone: "マイク"; default: "カメラとマイク" }
        // iOS itself still asks for the app, once.
        if driven { told.append("許可の求め: \(what) → 許可"); return .grant }
        let ok = await browser?.confirm("\(origin.host) が許可を求めています", "\(what)の使用を許可しますか？", yes: "許可", no: "許可しない")
        return ok == true ? .grant : .deny
    }

    // MARK: Downloads, kept in the app's folder in Files

    func webView(_ web: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) { download.delegate = self }
    func webView(_ web: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) { download.delegate = self }

    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? {
        let folder = URL.documentsDirectory
        let name = (suggestedFilename as NSString).lastPathComponent as NSString
        var target = folder.appending(path: name as String)
        var n = 1
        while FileManager.default.fileExists(atPath: target.path) {
            let ext = name.pathExtension.isEmpty ? "" : ".\(name.pathExtension)"
            target = folder.appending(path: "\(name.deletingPathExtension) (\(n))\(ext)")
            n += 1
        }
        browser?.downloads.insert(target, at: 0)
        return target
    }
}

@Observable final class Browser {
    var tabs: [Tab] = []
    var active = 0
    var compact = false
    var downloads: [URL] = []
    /// Addresses of closed tabs, the latest last.
    @ObservationIgnored var closed: [URL] = []
    @ObservationIgnored var privateStore: WKWebsiteDataStore?
    /// The AI's own cookies, apart from the user's.
    @ObservationIgnored var aiStore: WKWebsiteDataStore?
    let ai = Ai()
    @ObservationIgnored let protect = Protect()

    var tab: Tab { tabs[active] }

    init() {
        let saved = Core.tabs()
        tabs = saved.tabs.map { Tab($0, isPrivate: false, browser: self) }
        if tabs.isEmpty { tabs = [Tab(Page(url: "", title: ""), isPrivate: false, browser: self)] }
        active = min(max(saved.active, 0), tabs.count - 1)
        ai.browser = self
        protect.browser = self
        tab.wake()
        Task { await protect.start() }
        if let problem = Core.remoteStart(UIDevice.current.name) { NSLog("Shizuku: %@", problem) }
        #if targetEnvironment(simulator)
        // The build's own test has no finger to agree with.
        if let text = ProcessInfo.processInfo.environment["SHIZUKU_PAIR"] { NSLog("Shizuku: pair %@", Core.remoteAccept(text) ?? "ok") }
        #endif
        ai.look()
    }

    func select(_ i: Int) {
        active = i
        compact = false
        tab.wake()
    }

    func open(_ url: URL? = nil, isPrivate: Bool = false) {
        if isPrivate && privateStore == nil { privateStore = .nonPersistent() }
        tabs.append(Tab(Page(url: url?.absoluteString ?? "", title: ""), isPrivate: isPrivate, browser: self))
        select(tabs.count - 1)
    }

    func openChild(of parent: Tab, _ config: WKWebViewConfiguration) -> WKWebView {
        let new = Tab(Page(url: "", title: ""), isPrivate: parent.isPrivate, ai: parent.ai, browser: self)
        let web = new.makeWeb(config)
        parent.opened.append(new.number)
        if parent.driven { (new.held, new.staged) = (parent.held, true) }
        if (parent.ai || parent.driven) && parent !== tab { tabs.append(new); return web }
        tabs.insert(new, at: active + 1)
        select(active + 1)
        return web
    }

    /// A tab behind the others.
    func openForAi(_ url: URL, own: Bool, isPrivate: Bool) -> Tab {
        // Handed over, it is a tab like any other.
        if ai.free {
            if isPrivate && privateStore == nil { privateStore = .nonPersistent() }
            let new = Tab(Page(url: url.absoluteString, title: ""), isPrivate: isPrivate, browser: self)
            (new.held, new.staged) = (.now, true)
            tabs.append(new)
            new.load(url)
            return new
        }
        if !own && aiStore == nil { aiStore = .nonPersistent() }
        let new = Tab(Page(url: url.absoluteString, title: ""), isPrivate: !own, ai: true, browser: self)
        tabs.append(new)
        new.load(url)
        return new
    }

    /// Pages get their extensions when their view is made, so the open ones start afresh.
    func extensionsChanged() {
        for t in tabs where !t.ai && !t.driven { t.drop() }
        tab.wake()
        Task { await protect.compile() }
    }

    /// `quiet` leaves the tab in front alone.
    func close(_ tab: Tab, quiet: Bool = false) {
        guard let i = tabs.firstIndex(where: { $0 === tab }) else { return }
        if !tab.isPrivate, !tab.ai, let url = URL(string: tab.url), !tab.url.isEmpty { closed.append(url) }
        if (tab.ai || quiet) && i != active {
            // The user keeps looking at the same page.
            let front = self.tab
            tabs.remove(at: i)
            active = tabs.firstIndex { $0 === front } ?? 0
            if !tabs.contains(where: { $0.ai && $0.isPrivate }) { aiStore = nil }
            if !tabs.contains(where: { $0.isPrivate && !$0.ai }) { privateStore = nil }
            return
        }
        if tabs.count == 1 { tabs.append(Tab(Page(url: "", title: ""), isPrivate: false, browser: self)) }
        let next = active > i || active == tabs.count - 1 ? active - 1 : active
        active = max(next, 0)
        tabs.remove(at: i)
        if !tabs.contains(where: { $0.isPrivate && !$0.ai }) { privateStore = nil }
        if !tabs.contains(where: { $0.ai && $0.isPrivate }) { aiStore = nil }
        select(min(active, tabs.count - 1))
    }

    func save() {
        let keep = tabs.filter { !$0.isPrivate && !$0.ai && !$0.url.isEmpty }
        Core.setTabs(keep.map { Page(url: $0.url, title: $0.title) }, active: keep.firstIndex { $0 === tab } ?? 0)
    }

    /// Shows what an extension may do before it is added.
    func offer(_ found: [String: Any]) async {
        if let problem = found["problem"] as? String { _ = await confirm("追加できません", problem, yes: "OK", no: nil); return }
        let grants = (found["grants"] as? [String] ?? []).map { "・" + $0 }.joined(separator: "\n")
        let title = "「\(found["name"] as? String ?? "")」を\(found["update"] as? Bool == true ? "更新" : "追加")しますか？"
        guard await confirm(title, "\(found["description"] as? String ?? "")\n\n\(grants)", yes: "追加") else { return }
        if let problem = Core.installExtension() { _ = await confirm("追加できません", problem, yes: "OK", no: nil) } else { extensionsChanged() }
    }

    // MARK: Dialogs

    private var top: UIViewController? {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        var view = scene?.keyWindow?.rootViewController
        while let next = view?.presentedViewController { view = next }
        return view
    }

    func confirm(_ title: String, _ message: String, yes: String, no: String? = "キャンセル") async -> Bool {
        guard let top else { return false }
        return await withCheckedContinuation { done in
            let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
            if let no { alert.addAction(UIAlertAction(title: no, style: .cancel) { _ in done.resume(returning: false) }) }
            alert.addAction(UIAlertAction(title: yes, style: .default) { _ in done.resume(returning: true) })
            top.present(alert, animated: true)
        }
    }

    func input(_ title: String, _ message: String, _ text: String) async -> String? {
        guard let top else { return nil }
        return await withCheckedContinuation { done in
            let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
            alert.addTextField { $0.text = text }
            alert.addAction(UIAlertAction(title: "キャンセル", style: .cancel) { _ in done.resume(returning: nil) })
            alert.addAction(UIAlertAction(title: "OK", style: .default) { [weak alert] _ in
                done.resume(returning: alert?.textFields?.first?.text ?? "")
            })
            top.present(alert, animated: true)
        }
    }
}
