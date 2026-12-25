import SwiftUI
import WebKit
import UniformTypeIdentifiers

/// Does in the app what the AI in the Rust core asks for.
@Observable final class Ai {
    struct Line: Identifiable { let id = UUID(); let kind: String; let text: String }

    var lines: [Line] = []
    var working = false
    /// Counts changes an AI made to the settings.
    var settled = 0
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

    static var key: String { get { kept["anthropic"] } set { kept["anthropic"] = newValue } }
    /// The user's card, as typed; AIs fill it in without seeing it.
    static var card: String { get { kept["card"] } set { kept["card"] = newValue } }
    struct Login: Codable, Hashable { var site: String; var user: String; var password: String }
    static var logins: [Login] {
        get { (try? JSONDecoder().decode([Login].self, from: Data(kept["logins"].utf8))) ?? [] }
        set { kept["logins"] = newValue.isEmpty ? "" : (try? JSONEncoder().encode(newValue)).map { String(decoding: $0, as: UTF8.self) } ?? "" }
    }

    private static var kept = Kept()
    private struct Kept { subscript(_ name: String) -> String {
        get {
            let entry = Self.entry(name)
            var found: CFTypeRef?
            let status = SecItemCopyMatching(entry.merging([kSecReturnData as String: true]) { $1 } as CFDictionary, &found)
            return status == errSecSuccess ? (found as? Data).flatMap { String(data: $0, encoding: .utf8) } ?? "" : ""
        }
        set {
            let entry = Self.entry(name)
            SecItemDelete(entry as CFDictionary)
            guard !newValue.isEmpty else { return }
            let new: [String: Any] = [
                kSecValueData as String: Data(newValue.utf8), kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            ]
            let status = SecItemAdd(entry.merging(new) { $1 } as CFDictionary, nil)
            if status != errSecSuccess { NSLog("Shizuku: the key was not saved (%d)", status) }
        }
    }
    private static func entry(_ name: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "app.shizuku.ios", kSecAttrAccount as String: name]
    } }

    // MARK: Everything handed over

    /// The user's switch; nothing an AI can reach changes it.
    private(set) var free = Core.agentFree()
    func handOver(_ on: Bool) { free = Core.agentFree(on) }

    struct Problem: Error { let text: String; init(_ text: String) { self.text = text } }

    /// What the page's script needs to fill in a login or the card.
    private func secret(_ address: String, card: Bool) throws(Problem) -> [String: Any] {
        guard let page = URL(string: address), page.scheme == "https", let host = page.host()?.lowercased() else { throw Problem("保護されていないページには入れません") }
        if card {
            if Self.card.isEmpty { throw Problem("カードが登録されていません。AIの設定で利用者に登録してもらってください") }
            return Core.agentCard(Self.card)
        }
        guard let login = Self.logins.last(where: { host == $0.site || host.hasSuffix("." + $0.site) })
        else { throw Problem("このサイトのログインは登録されていません。AIの設定で利用者に登録してもらってください") }
        let port = page.port.flatMap { $0 == 443 ? nil : ":\($0)" } ?? ""
        return ["origin": "https://\(host)\(port)", "user": login.user, "password": login.password]
    }

    /// The app's folder in Files: downloads, and what the user has put there.
    private var files: [URL] {
        let all = (try? FileManager.default.contentsOfDirectory(at: .documentsDirectory, includingPropertiesForKeys: [.contentModificationDateKey, .isRegularFileKey], options: .skipsHiddenFiles)) ?? []
        func date(_ f: URL) -> Date { (try? f.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantPast }
        return all.filter { (try? $0.resourceValues(forKeys: [.isRegularFileKey]))?.isRegularFile == true }.sorted { date($0) > date($1) }
    }
    private func file(_ name: String) throws(Problem) -> [String: Any] {
        guard let f = files.first(where: { $0.lastPathComponent == name }) else { throw Problem("「\(name)」はありません。browser_control の files で確かめてください") }
        guard let data = try? Data(contentsOf: f) else { throw Problem("ファイルを読めません") }
        if data.count > 10_000_000 { throw Problem("10MBより大きいファイルは添付できません") }
        return ["name": name, "type": UTType(filenameExtension: f.pathExtension)?.preferredMIMEType ?? "application/octet-stream", "data": data.base64EncodedString()]
    }

    private func control(_ input: [String: Any], _ browser: Browser) async throws(Problem) -> Any {
        let id = input["tab"] as? Int
        func word(_ key: String) -> String { (input[key] as? String ?? "").trimmingCharacters(in: .whitespaces) }
        func lines(_ all: [String]) -> String { all.isEmpty ? "ありません" : all.joined(separator: "\n") }
        let given = browser.tabs.first { $0.number == id }
        if id != nil && given == nil { throw Problem("そのタブはもうありません") }
        let tab = given ?? browser.tab
        switch word("do") {
        case "tabs":
            return lines(browser.tabs.map { "\($0.number) \($0.label) \($0.url)\($0 === browser.tab ? "（前に出ている）" : "")\($0.isPrivate ? "（プライベート）" : "")" })
        case "show":
            guard let given, let i = browser.tabs.firstIndex(where: { $0 === given }) else { throw Problem("tab がありません") }
            browser.select(i)
        case "new_tab": browser.open(); return "\(browser.tab.number)"
        case "reopen":
            guard let url = browser.closed.popLast() else { throw Problem("閉じたタブはありません") }
            browser.open(url)
            return "\(browser.tab.number)"
        case "downloads": return lines(browser.downloads.map(\.lastPathComponent))
        case "download":
            guard let url = URL(string: word("url")), ["http", "https"].contains(url.scheme) else { throw Problem("url がありません") }
            guard let web = tab.web else { throw Problem("ページのあるタブを tab で指定してください") }
            let download = await web.startDownload(using: URLRequest(url: url))
            download.delegate = tab
            return "始めました。downloads で確かめられます"
        case "files":
            let find = word("find")
            return lines(files.map(\.lastPathComponent).filter { find.isEmpty || $0.localizedCaseInsensitiveContains(find) })
        case "command":
            let all = "zoom_in / zoom_out / zoom_reset（tab を指定）\nlogins（登録したログインのサイトと名前。パスワードは出ません）"
            switch word("name") {
            case "": return all
            case "zoom_in": tab.web?.pageZoom = min((tab.web?.pageZoom ?? 1) * 1.2, 4)
            case "zoom_out": tab.web?.pageZoom = max((tab.web?.pageZoom ?? 1) / 1.2, 0.4)
            case "zoom_reset": tab.web?.pageZoom = 1
            case "logins": return lines(Self.logins.map { "\($0.site) \($0.user)" })
            default: throw Problem("「\(word("name"))」という操作はありません。使えるもの:\n\(all)")
            }
        default: throw Problem("「\(word("do"))」はできません")
        }
        return NSNull()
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
                for what in now["changed"] as? [String] ?? [] {
                    if what == "extensions" { browser?.extensionsChanged() }
                    if what == "settings" { settled += 1; Task { [browser] in await browser?.protect.start() } }
                }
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
            ok(browser.openForAi(url, own: need["own"] as? Bool ?? false, isPrivate: need["private"] as? Bool ?? false).number)
        case "current":
            let t = browser.tab
            guard free || !t.ai && !t.isPrivate, t.web != nil, t.url.hasPrefix("http") else { return fail("操作できるページが前に出ていません") }
            ok(["tab": t.number, "url": t.web?.url?.absoluteString ?? t.url] as [String: Any])
        case "look":
            guard let tab else { return fail(gone) }
            tab.held = .now
            let told = tab.told
            tab.told = []
            let now = tab.web?.url?.absoluteString ?? ""
            ok(["url": now, "loading": tab.web?.isLoading ?? false, "error": tab.error.map { $0 as Any } ?? NSNull(), "blank": tab.coming || now.isEmpty || now == "about:blank",
                "busy": 0, "dialogs": told, "opened": tab.opened] as [String: Any])
            tab.opened = []
        case "go":
            guard let tab, let url else { return fail(gone) }
            tab.load(url)
            ok(NSNull())
        case "close":
            guard let tab else { return fail(gone) }
            browser.close(tab, quiet: true)
            ok(NSNull())
        case "take":
            guard let tab, !tab.url.isEmpty else { return fail("そのタブはないか、ページがありません") }
            (tab.held, tab.staged) = (.now, true)
            tab.wake()
            ok(NSNull())
        case "dialog":
            tab?.agrees = need["yes"] as? Bool == true ? need["text"] as? String ?? "" : nil
            ok(NSNull())
        case "secret":
            do { ok(try secret(need["url"] as? String ?? "", card: need["card"] as? Bool ?? false)) } catch { fail(error.text) }
        case "file":
            do { ok(try file(need["name"] as? String ?? "")) } catch { fail(error.text) }
        case "control":
            let input = need["input"] as? [String: Any] ?? [:]
            Task { do throws(Problem) { ok(try await control(input, browser)) } catch { fail(error.text) } }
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
    @State private var handing = false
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
            } footer: { Text(ai.free ? "確認なしで進みます。アプリを開いている間だけ動きます。" : "ログイン済みのサイトを使うときや、購入・送信などの前には確認が出ます。アプリを開いている間だけ動きます。") }
            if !saved.isEmpty {
                Section("保存した手順") {
                    ForEach(saved, id: \.self) { n in
                        Button(n, systemImage: "play") { problem = ai.run(n) }.disabled(ai.working)
                            .swipeActions { Button("削除", role: .destructive) { problem = Core.agentForget(n); saved = Core.agentSaved() } }
                    }
                }
            }
            Section {
                Toggle("確認なしで全部まかせる", isOn: Binding(get: { ai.free }, set: { on in if on { handing = true } else { ai.handOver(false) } }))
                NavigationLink("AIが入力できるログインとカード") { SecretsView() }
            } footer: { Text("AIが、あなたのログイン状態で、すべてのタブと設定を操作します。購入・送信・削除も確認しません。") }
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
        .alert("確認なしで全部まかせますか？", isPresented: $handing) {
            Button("まかせる") { ai.handOver(true) }
            Button("キャンセル", role: .cancel) {}
        } message: { Text("購入・送信・削除も、登録したログインやカードの入力も、確認なしで行います（値はAIに見せません）。悪意のあるページがAIをだますと、それも確認なしで行われます。いつでもここで戻せます。") }
        .alert("手順を保存", isPresented: $naming) {
            TextField("名前", text: $name)
            Button("保存") { problem = Core.agentSave(name); name = ""; saved = Core.agentSaved() }
            Button("キャンセル", role: .cancel) {}
        } message: { Text("入力した文字も一緒に保存されます") }
    }
}

/// Logins and the card that AIs fill in without seeing them.
struct SecretsView: View {
    @State private var logins = Ai.logins
    @State private var hasCard = !Ai.card.isEmpty
    @State private var site = ""
    @State private var user = ""
    @State private var password = ""
    @State private var card = ""
    @State private var problem: String?

    var body: some View {
        List {
            Section("ログイン") {
                ForEach(logins, id: \.self) { l in
                    LabeledContent(l.site, value: l.user)
                        .swipeActions { Button("削除", role: .destructive) { logins.removeAll { $0 == l }; Ai.logins = logins } }
                }
                TextField("サイト（example.com）", text: $site).textInputAutocapitalization(.never).autocorrectionDisabled().keyboardType(.URL)
                TextField("ユーザー名", text: $user).textInputAutocapitalization(.never).autocorrectionDisabled()
                SecureField("パスワード", text: $password)
                Button("追加") {
                    let host = (URL(string: site.contains("://") ? site : "https://" + site)?.host() ?? "").lowercased()
                    guard host.contains(".") else { problem = "サイトが正しくありません"; return }
                    logins.removeAll { $0.site == host && $0.user == user }
                    logins.append(.init(site: host, user: user, password: password))
                    Ai.logins = logins
                    (site, user, password, problem) = ("", "", "", nil)
                }
                .disabled(site.isEmpty || password.isEmpty)
            }
            Section {
                SecureField("番号 月/年 コード 名義", text: $card)
                Button("保存") {
                    problem = Core.agentCard(card)["problem"] as? String
                    if problem == nil { Ai.card = card; card = ""; hasCard = true }
                }
                .disabled(card.isEmpty)
                if hasCard { Button("カードを消す", role: .destructive) { Ai.card = ""; hasCard = false } }
            } header: { Text(hasCard ? "カード（登録済み）" : "カード") } footer: { Text("この端末のキーチェーンに保存し、AIには見せません。") }
            if let problem { Text(problem).foregroundStyle(.red) }
        }
    }
}
