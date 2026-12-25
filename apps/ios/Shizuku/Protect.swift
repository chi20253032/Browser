import UIKit
import WebKit

/// Ad and tracker lists, and the user's own extensions, for every page.
final class Protect: NSObject, WKScriptMessageHandler {
    weak var browser: Browser?
    private var lists: [WKContentRuleList] = []
    private(set) var ready = false

    /// Compiles what is there, then fetches lists that are missing or old from their publishers.
    func start() async {
        await compile()
        guard Core.settings.shield == "on" else { return }
        var new = false
        for list in Core.shieldWanted() {
            guard let url = URL(string: list.url), let (data, _) = try? await URLSession.shared.data(from: url) else { continue }
            if let problem = Core.shieldPut(list.file, String(decoding: data, as: UTF8.self)) { NSLog("Shizuku %@: %@", list.file, problem) } else { new = true }
        }
        if new { await compile() }
    }

    func compile() async {
        guard let store = WKContentRuleListStore.default() else { return }
        var rules: [String] = []
        if Core.settings.shield == "on" { rules = await Task.detached { Core.shieldRules() }.value }
        let own = Core.webkitRules()
        if !own.isEmpty { rules.append(own) }
        var made: [WKContentRuleList] = []
        for (i, text) in rules.enumerated() {
            do { if let list = try await store.compileContentRuleList(forIdentifier: "list\(i)", encodedContentRuleList: text) { made.append(list) } }
            catch { NSLog("Shizuku rules %d: %@", i, error.localizedDescription) }
        }
        lists = made
        ready = true
        for tab in browser?.tabs ?? [] { if let web = tab.web { apply(web.configuration.userContentController, tab.url) } }
    }

    func apply(_ content: WKUserContentController, _ url: String) {
        content.removeAllContentRuleLists()
        let site = URL(string: url)?.host() ?? ""
        if !Core.settings.trusted.contains(site) { for list in lists { content.add(list) } }
    }

    /// Puts the extensions that are on into a new page view, each in a world of its own.
    func extend(_ content: WKUserContentController) {
        content.removeAllUserScripts()
        for e in Core.extensionScripts() {
            let world = WKContentWorld.world(name: "extension:" + e.id)
            content.removeScriptMessageHandler(forName: "shizuku", contentWorld: world)
            content.add(self, contentWorld: world, name: "shizuku")
            content.addUserScript(WKUserScript(source: e.code, injectionTime: .atDocumentStart, forMainFrameOnly: true, in: world))
        }
    }

    func userContentController(_ content: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let name = message.world.name, name.hasPrefix("extension:"), message.frameInfo.isMainFrame, let text = message.body as? String,
              let web = message.webView, let tab = browser?.tabs.first(where: { $0.web === web }) else { return }
        let id = String(name.dropFirst("extension:".count))
        let out = Core.extensionMessage(id, text)
        if let reply = out["reply"] as? String { send(reply, to: id, in: tab) }
        guard let effect = out["effect"] as? [String: Any] else { return }
        let value = effect["text"] as? String ?? ""
        switch effect["do"] as? String {
        case "hello": tab.running.insert(id)
        case "openTab": if let url = (effect["url"] as? String).flatMap(URL.init(string:)) { browser?.open(url, isPrivate: tab.isPrivate) }
        case "copy": UIPasteboard.general.string = value
        case "notify": Task { _ = await browser?.confirm("お知らせ", value, yes: "OK", no: nil) }
        default: break
        }
    }

    func send(_ text: String, to id: String, in tab: Tab) {
        tab.web?.callAsyncJavaScript("globalThis.__shizukuReceive?.(text)", arguments: ["text": text], in: nil, in: .world(name: "extension:" + id)) { _ in }
    }
}
