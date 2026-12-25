import SwiftUI
import WebKit

/// Does in the app what the AI in the Rust core asks for.
@Observable final class Ai {
    struct Line: Identifiable { let id = UUID(); let kind: String; let text: String }

    var lines: [Line] = []
    var working = false
    var savable = false
    @ObservationIgnored weak var browser: Browser?
    @ObservationIgnored private lazy var net: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 600
        return URLSession(configuration: config)
    }()

    static var model: Int {
        get { UserDefaults.standard.integer(forKey: "aiModel") }
        set { UserDefaults.standard.set(newValue, forKey: "aiModel") }
    }

    // MARK: The user's key, in the keychain of this device

    private static let entry: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "app.shizuku.ios", kSecAttrAccount as String: "anthropic",
    ]
    static var key: String {
        get {
            var found: CFTypeRef?
            let status = SecItemCopyMatching(entry.merging([kSecReturnData as String: true]) { $1 } as CFDictionary, &found)
            return status == errSecSuccess ? (found as? Data).flatMap { String(data: $0, encoding: .utf8) } ?? "" : ""
        }
        set {
            SecItemDelete(entry as CFDictionary)
            guard !newValue.isEmpty else { return }
            let new: [String: Any] = [
                kSecValueData as String: Data(newValue.utf8), kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            ]
            let status = SecItemAdd(entry.merging(new) { $1 } as CFDictionary, nil)
            if status != errSecSuccess { NSLog("Shizuku: the key was not saved (%d)", status) }
        }
    }

    // MARK: Work

    /// Nil when it has begun, otherwise what is wrong.
    func wish(_ text: String) -> String? {
        let models = Core.agentModels()
        guard !models.isEmpty else { return "AIを使えません" }
        if let problem = Core.agentWish(text, model: models[Self.model % models.count].id, key: Self.key) { return problem }
        lines.append(Line(kind: "doing", text: "あなた: \(text)"))
        begin()
        return nil
    }
    func run(_ name: String) -> String? {
        if let problem = Core.agentRun(name) { return problem }
        lines = [Line(kind: "doing", text: "手順「\(name)」を実行")]
        begin()
        return nil
    }
    func stop() { Core.agentStop() }

    private func begin() {
        working = true
        savable = false
        look()
    }

    /// Held for good: WebKit forgets a named world, and all that was put in it, once nobody holds it.
    private static let world = WKContentWorld.world(name: "agent")
    @ObservationIgnored private var round: Task<Void, Never>?

    /// Asks the core now what there is to do, and goes on for as long as an AI may want something.
    func look() {
        round?.cancel()
        round = Task {
            while !Task.isCancelled {
                let now = Core.agentPoll()
                for need in now["needs"] as? [[String: Any]] ?? [] { serve(need) }
                for say in now["says"] as? [[String: Any]] ?? [] {
                    lines.append(Line(kind: say["kind"] as? String ?? "", text: say["text"] as? String ?? ""))
                }
                let (can, does) = (now["savable"] as? Bool ?? false, now["working"] as? Bool ?? false)
                if can != savable { savable = can }
                if does != working { working = does }
                let remote = now["remote"] as? Bool ?? false
                // iOS stops the app with the screen, and the AIs elsewhere with it.
                if UIApplication.shared.isIdleTimerDisabled != remote { UIApplication.shared.isIdleTimerDisabled = remote }
                let busy = working || now["busy"] as? Bool ?? false
                if !busy && !remote { return }
                try? await Task.sleep(for: .milliseconds(busy ? 12 : 200))
            }
        }
    }

    private func serve(_ need: [String: Any]) {
        guard let id = need["id"] as? Int, let browser else { return }
        let gone = "そのタブはもうありません"
        let tab = browser.tabs.first { $0.number == need["tab"] as? Int }
        let url = (need["url"] as? String).flatMap(URL.init(string:))
        func ok(_ value: Any) { Core.agentReply(id, value: value) }
        func fail(_ problem: String) { Core.agentReply(id, problem: problem) }
        switch need["do"] as? String {
        case "open":
            guard let url else { return fail("URLが正しくありません") }
            guard browser.tabs.count < 40 else { return fail("タブが多すぎます。使い終わったものを閉じてください") }
            ok(browser.openForAi(url, own: need["own"] as? Bool ?? false).number)
        case "current":
            let t = browser.tab
            guard !t.ai, !t.isPrivate, t.web != nil, t.url.hasPrefix("http") else { return fail("操作できるページが前に出ていません") }
            ok(["tab": t.number, "url": t.web?.url?.absoluteString ?? t.url] as [String: Any])
        case "look":
            guard let tab else { return fail(gone) }
            let now = tab.web?.url?.absoluteString ?? ""
            ok(["url": now, "loading": tab.web?.isLoading ?? false, "error": tab.error.map { $0 as Any } ?? NSNull(), "blank": tab.coming || now.isEmpty || now == "about:blank",
                "busy": 0, "opened": tab.opened] as [String: Any])
            tab.opened = []
        case "go":
            guard let tab, let url else { return fail(gone) }
            tab.load(url)
            ok(NSNull())
        case "close":
            guard let tab else { return fail(gone) }
            browser.close(tab)
            ok(NSNull())
        case "eval":
            guard let web = tab?.web, let code = need["code"] as? String else { return fail(gone) }
            Task {
                do { ok(try await web.evaluateJavaScript(code, contentWorld: Self.world) as? String ?? "") }
                catch { fail(error.localizedDescription) }
            }
        case "shot":
            guard let web = tab?.web else { return fail(gone) }
            Task {
                let config = WKSnapshotConfiguration()
                config.snapshotWidth = 330
                let image = try? await web.takeSnapshot(configuration: config)
                if let data = image?.pngData() { ok(data.base64EncodedString()) } else { fail("画像を作れませんでした") }
            }
        case "ask":
            Task { ok(await browser.confirm(need["title"] as? String ?? "", need["text"] as? String ?? "", yes: "許可", no: "許可しない")) }
        case "fetch":
            guard let url else { return fail("URLが正しくありません") }
            var request = URLRequest(url: url)
            request.httpMethod = need["method"] as? String
            for h in need["headers"] as? [[String]] ?? [] where h.count == 2 && !["accept-encoding", "content-length", "host"].contains(h[0].lowercased()) {
                request.setValue(h[1], forHTTPHeaderField: h[0])
            }
            request.httpBody = Data((need["body"] as? String ?? "").utf8)
            let ready = request
            Task {
                do {
                    let (data, response) = try await net.data(for: ready)
                    let http = response as? HTTPURLResponse
                    let headers = (http?.allHeaderFields ?? [:]).map { ["\($0.key)", "\($0.value)"] }
                    ok(["status": http?.statusCode ?? 502, "headers": headers, "body": String(decoding: data, as: UTF8.self)] as [String: Any])
                } catch { fail("通信できませんでした: \(error.localizedDescription)") }
            }
        default: fail("できません")
        }
    }
}

/// The conversation, saved steps and settings.
struct AiView: View {
    let browser: Browser
    @State private var text = ""
    @State private var problem: String?
    @State private var saved = Core.agentSaved()
    @State private var model = Ai.model
    @State private var key = ""
    @State private var hasKey = !Ai.key.isEmpty
    @State private var name = ""
    @State private var naming = false
    private var ai: Ai { browser.ai }

    var body: some View {
        List {
            Section {
                ForEach(ai.lines) { line in
                    Text(line.kind == "problem" ? "⚠ \(line.text)" : line.text).textSelection(.enabled)
                        .font(line.kind == "doing" ? .footnote : .body).foregroundStyle(line.kind == "doing" ? .secondary : .primary)
                }
                if ai.working {
                    Button("止める", systemImage: "stop.fill", role: .destructive) { ai.stop() }
                } else {
                    TextField("してほしいこと", text: $text, axis: .vertical)
                    Button("AIに頼む", systemImage: "sparkles") {
                        problem = ai.wish(text)
                        if problem == nil { text = "" }
                    }
                    .disabled(text.isEmpty || !hasKey)
                    if ai.savable { Button("この手順を保存（次からAIなしで実行）", systemImage: "star") { naming = true } }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            } footer: { Text("ログイン済みのサイトを使うときや、購入・送信などの前には確認が出ます。アプリを開いている間だけ動きます。") }
            if !saved.isEmpty {
                Section("保存した手順") {
                    ForEach(saved, id: \.self) { n in
                        Button(n, systemImage: "play") { problem = ai.run(n) }.disabled(ai.working)
                            .swipeActions { Button("削除", role: .destructive) { problem = Core.agentForget(n); saved = Core.agentSaved() } }
                    }
                }
            }
            Section {
                Picker("モデル", selection: $model) {
                    ForEach(Array(Core.agentModels().enumerated()), id: \.offset) { Text($1.name).tag($0) }
                }
                .onChange(of: model) { Ai.model = model }
                SecureField(hasKey ? "APIキーは設定済み" : "Anthropic APIキー", text: $key)
                Button("キーを保存") { Ai.key = key; key = ""; hasKey = !Ai.key.isEmpty }.disabled(key.isEmpty)
                if hasKey { Button("キーを消す", role: .destructive) { Ai.key = ""; hasKey = false } }
                NavigationLink("PCや外のAIとつなぐ") { RemoteView(browser: browser) }
            } header: { Text("設定") } footer: { Text("console.anthropic.com で作ったキーを使います。料金はAnthropicから請求されます。") }
        }
        .alert("手順を保存", isPresented: $naming) {
            TextField("名前", text: $name)
            Button("保存") { problem = Core.agentSave(name); name = ""; saved = Core.agentSaved() }
            Button("キャンセル", role: .cancel) {}
        } message: { Text("入力した文字も一緒に保存されます") }
    }
}
