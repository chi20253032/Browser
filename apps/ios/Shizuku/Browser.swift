import SwiftUI
import WebKit

/// One tab. iOS browsers use WebKit; see README.md.
@Observable final class Tab: NSObject, Identifiable, WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate, UIScrollViewDelegate {
    let isPrivate: Bool
    var url = ""
    var title = ""
    var progress = 1.0
    var canGoBack = false
    var canGoForward = false
    var error: String?
    private(set) var web: WKWebView?
    @ObservationIgnored weak var browser: Browser?
    @ObservationIgnored private var watch: [NSKeyValueObservation] = []
    @ObservationIgnored private var lastY = 0.0

    init(_ page: Page, isPrivate: Bool, browser: Browser) {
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
            config.websiteDataStore = isPrivate ? (browser?.privateStore ?? .nonPersistent()) : .default()
            config.allowsInlineMediaPlayback = true
        }
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = self
        web.uiDelegate = self
        web.scrollView.delegate = self
        web.allowsBackForwardNavigationGestures = true
        web.isFindInteractionEnabled = true
        web.scrollView.contentInsetAdjustmentBehavior = .always
        watch = [
            web.observe(\.url) { [weak self] web, _ in MainActor.assumeIsolated { if let u = web.url { self?.url = u.absoluteString } } },
            web.observe(\.title) { [weak self] web, _ in MainActor.assumeIsolated { self?.title = web.title ?? "" } },
            web.observe(\.estimatedProgress) { [weak self] web, _ in MainActor.assumeIsolated { self?.progress = web.estimatedProgress } },
            web.observe(\.canGoBack) { [weak self] web, _ in MainActor.assumeIsolated { self?.canGoBack = web.canGoBack } },
            web.observe(\.canGoForward) { [weak self] web, _ in MainActor.assumeIsolated { self?.canGoForward = web.canGoForward } },
        ]
        self.web = web
        return web
    }

    func load(_ target: URL) {
        error = nil
        url = target.absoluteString
        makeWeb().load(URLRequest(url: target))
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
        if action.shouldPerformDownload { return .download }
        guard let target = action.request.url, let scheme = target.scheme?.lowercased() else { return .cancel }
        if ["http", "https", "about", "blob", "data"].contains(scheme) { return .allow }
        if action.navigationType == .linkActivated,
           await browser?.confirm("別のアプリで開きますか？", String(target.absoluteString.prefix(200)), yes: "開く") == true {
            await UIApplication.shared.open(target)
        }
        return .cancel
    }

    func webView(_ web: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        response.canShowMIMEType ? .allow : .download
    }

    func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) {
        error = nil
        if !isPrivate { Core.visit(Page(url: url, title: web.title ?? "")) }
    }
    func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError failure: any Error) {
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
        _ = await browser?.confirm("\(frame.securityOrigin.host) からのメッセージ", message, yes: "OK", no: nil)
    }
    func webView(_ web: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async -> Bool {
        await browser?.confirm("\(frame.securityOrigin.host) からの確認", message, yes: "OK") ?? false
    }
    func webView(_ web: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?,
                 initiatedByFrame frame: WKFrameInfo) async -> String? {
        await browser?.input("\(frame.securityOrigin.host) への入力", prompt, defaultText ?? "")
    }
    func webView(_ web: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin, initiatedBy frame: WKFrameInfo,
                 type: WKMediaCaptureType) async -> WKPermissionDecision {
        let what = switch type { case .camera: "カメラ"; case .microphone: "マイク"; default: "カメラとマイク" }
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
    @ObservationIgnored var privateStore: WKWebsiteDataStore?

    var tab: Tab { tabs[active] }

    init() {
        let saved = Core.tabs()
        tabs = saved.tabs.map { Tab($0, isPrivate: false, browser: self) }
        if tabs.isEmpty { tabs = [Tab(Page(url: "", title: ""), isPrivate: false, browser: self)] }
        active = min(max(saved.active, 0), tabs.count - 1)
        tab.wake()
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
        let new = Tab(Page(url: "", title: ""), isPrivate: parent.isPrivate, browser: self)
        let web = new.makeWeb(config)
        tabs.insert(new, at: active + 1)
        select(active + 1)
        return web
    }

    func close(_ tab: Tab) {
        guard let i = tabs.firstIndex(where: { $0 === tab }) else { return }
        if tabs.count == 1 { tabs.append(Tab(Page(url: "", title: ""), isPrivate: false, browser: self)) }
        let next = active > i || active == tabs.count - 1 ? active - 1 : active
        active = max(next, 0)
        tabs.remove(at: i)
        if !tabs.contains(where: \.isPrivate) { privateStore = nil }
        select(min(active, tabs.count - 1))
    }

    func save() {
        let keep = tabs.filter { !$0.isPrivate && !$0.url.isEmpty }
        Core.setTabs(keep.map { Page(url: $0.url, title: $0.title) }, active: keep.firstIndex { $0 === tab } ?? 0)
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
