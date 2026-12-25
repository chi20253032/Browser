import SwiftUI
import WebKit

@main struct ShizukuApp: App {
    @State private var browser = Browser()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            ContentView(browser: browser)
                .onOpenURL { url in if Browser.isPairing(url) { Task { await browser.pair(url.absoluteString) } } else { browser.open(url) } }
        }
        .onChange(of: phase) { if phase != .active { browser.save() } else { Core.remoteWake(); browser.ai.look() } }
    }
}

struct WebPage: UIViewRepresentable {
    let web: WKWebView
    func makeUIView(context: Context) -> UIView { UIView() }
    func updateUIView(_ box: UIView, context: Context) {
        guard web.superview !== box else { return }
        box.subviews.forEach { $0.removeFromSuperview() }
        web.frame = box.bounds
        web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        box.addSubview(web)
    }
}

enum Sheet: String, Identifiable {
    case tabs = "タブ一覧", bookmarks = "ブックマーク", history = "履歴", downloads = "ダウンロード", settings = "設定", ai = "AI", extensions = "拡張機能"
    var id: String { rawValue }
}

struct ContentView: View {
    @Bindable var browser: Browser
    @State private var text = ""
    @State private var sheet: Sheet?
    @State private var settings = Core.settings
    @FocusState private var editing: Bool

    private var tab: Tab { browser.tab }
    @Environment(\.colorScheme) private var scheme
    @State private var problem: String?
    @State private var picking: Picking?
    private var look: Look { Look(settings, dark: scheme == .dark || tab.isPrivate) }
    private enum Picking { case `extension`, bookmarks }

    var body: some View {
        ZStack {
            // The AI's pages lie behind the one in front: pages outside a window stand still.
            ForEach(browser.tabs.filter { ($0.ai || $0.staged) && $0 !== tab }) { t in
                if let web = t.web { WebPage(web: web).ignoresSafeArea().allowsHitTesting(false).accessibilityHidden(true) }
            }
            if let web = tab.web, tab.error == nil {
                WebPage(web: web).id(ObjectIdentifier(tab)).ignoresSafeArea(look.expressive ? [] : .all)
            } else {
                home
            }
        }
        .onChange(of: browser.ai.settled) { settings = Core.settings }
        .safeAreaInset(edge: .top, spacing: 0) { top }
        .safeAreaInset(edge: .bottom, spacing: 0) { if !browser.compact && !editing { bottom } }
        .background(look.expressive ? look.theme["surfaceContainer"] : .clear)
        .environment(\.look, look)
        .tint(look.tint)
        .animation(look.motion, value: browser.compact)
        .animation(look.motion, value: editing)
        .sheet(item: $sheet) { list($0).environment(\.look, look).tint(look.tint) }
        .onChange(of: editing) { if editing { text = tab.url } }
        .alert("できませんでした", isPresented: Binding { problem != nil } set: { if !$0 { problem = nil } }) {} message: { Text(problem ?? "") }
    }

    private var home: some View {
        ZStack {
            if look.expressive { look.theme["surface"].ignoresSafeArea() } else { MeshGradient(width: 2, height: 2, points: [[0, 0], [1, 0], [0, 1], [1, 1]],
                         colors: tab.isPrivate ? [.indigo, .black, .black, .purple] : [.cyan.opacity(0.5), .orange.opacity(0.35), .mint.opacity(0.4), .indigo.opacity(0.45)])
                .ignoresSafeArea() }
            if let error = tab.error {
                VStack(spacing: 12) {
                    Text("このページを開けません").font(.headline)
                    Text(error).font(.subheadline).multilineTextAlignment(.center)
                    Button("再読み込み") { if let u = URL(string: tab.url) { tab.load(u) } }.buttonStyle(.glassProminent)
                }
                .padding(24).surface(.rect(cornerRadius: 26)).padding()
            } else if tab.isPrivate {
                Label("履歴とCookieは残りません", systemImage: "eyeglasses").foregroundStyle(look.expressive ? look.theme["onSurface"] : .white)
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 140), spacing: 16)], spacing: 16) {
                    ForEach(Core.bookmarks().prefix(8), id: \.self) { mark in
                        Button { go(mark.url) } label: {
                            VStack(alignment: .leading) {
                                Text(mark.title.isEmpty ? Core.host(mark.url) : mark.title).font(.headline).lineLimit(1)
                                Text(Core.host(mark.url)).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, minHeight: 60, alignment: .leading).padding(14)
                        }
                        .buttonStyle(.plain)
                        .surface(.rect(cornerRadius: 24), interactive: true)
                    }
                }
                .padding(24)
            }
        }
    }

    /// The address at the top and the buttons at the bottom, as Chrome has them on phones.
    private var top: some View {
        GlassEffectContainer(spacing: 12) {
            VStack(spacing: 10) {
                HStack(spacing: 8) {
                    address
                    if editing { Button("やめる") { editing = false }.padding(.horizontal, 6) }
                }
                if tab.progress < 1, tab.web != nil { Loading(value: tab.progress) }
                if editing, text != tab.url { suggestions }
            }
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 14).padding(.vertical, 6)
    }

    @ViewBuilder private var suggestions: some View {
        let found = Core.suggest(text)
        let wish = text.trimmingCharacters(in: .whitespaces)
        if !found.isEmpty || wish.count > 3 {
            VStack(spacing: 0) {
                ForEach(found, id: \.self) { page in
                    Button { go(page.url) } label: { PageRow(page: page).padding(.horizontal, 16).padding(.vertical, 9) }
                }
                if wish.count > 3 {
                    Button {
                        editing = false
                        if !Ai.key.isEmpty { problem = browser.ai.wish(wish) }
                        sheet = .ai
                    } label: {
                        Label("AIに頼む: \(wish)", systemImage: "sparkles").lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 11).contentShape(.rect)
                    }
                }
            }
            .padding(.vertical, 6).surface(.rect(cornerRadius: 26))
        }
    }

    private var bottom: some View {
        HStack(spacing: 0) {
            Button { tab.web?.goBack() } label: { Image(systemName: "chevron.backward") }.disabled(!tab.canGoBack).accessibilityLabel("戻る")
            Spacer()
            Button { tab.web?.goForward() } label: { Image(systemName: "chevron.forward") }.disabled(!tab.canGoForward).accessibilityLabel("進む")
            Spacer()
            Button { browser.open() } label: { Image(systemName: "plus") }.buttonStyle(IconStyle(filled: true)).accessibilityLabel("新しいタブ")
            Spacer()
            Button { sheet = .tabs } label: {
                Text("\(browser.tabs.count)").font(.system(size: 13, weight: .bold)).frame(width: 24, height: 24)
                    .overlay { RoundedRectangle(cornerRadius: 7).stroke(lineWidth: 2) }
            }
            .accessibilityLabel("タブ一覧")
            Spacer()
            menu
        }
        .buttonStyle(IconStyle())
        .padding(.horizontal, 10).padding(.vertical, 4)
        .surface(.capsule, interactive: true)
        .padding(.horizontal, 14).padding(.bottom, 4)
        .transition(.move(edge: .bottom).combined(with: .opacity))
    }

    private var address: some View {
        ZStack {
            TextField("検索またはアドレスを入力", text: $text)
                .focused($editing)
                .keyboardType(.webSearch).textInputAutocapitalization(.never).autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit { if let u = Core.resolve(text) { tab.load(u) } }
                .opacity(editing || tab.url.isEmpty ? 1 : 0)
            if !editing && !tab.url.isEmpty {
                HStack(spacing: 5) {
                    if tab.url.hasPrefix("http://") { Text("安全ではありません ·") } else { Image(systemName: "lock").font(.caption) }
                    Text(Core.host(tab.url)).lineLimit(1)
                }
                .font(browser.compact ? .footnote : .body)
                if !browser.compact, let web = tab.web {
                    HStack { Spacer(); Button { if tab.progress < 1 { web.stopLoading() } else { web.reload() } } label: {
                        Image(systemName: tab.progress < 1 ? "xmark" : "arrow.clockwise").frame(width: 40, height: 46).contentShape(.rect)
                    }.accessibilityLabel(tab.progress < 1 ? "中止" : "再読み込み") }.padding(.trailing, -14)
                }
            }
        }
        .padding(.horizontal, 18)
        .frame(maxWidth: browser.compact ? 190 : 560)
        .frame(height: browser.compact ? 32 : 46)
        .contentShape(.capsule)
        .onTapGesture { if browser.compact { browser.compact = false } else { editing = true } }
        .gesture(DragGesture(minimumDistance: 30).onEnded { drag in
            guard !editing, abs(drag.translation.width) > abs(drag.translation.height) else { return }
            let n = browser.tabs.count
            browser.select((browser.active + (drag.translation.width < 0 ? 1 : n - 1)) % n)
        })
        .surface(.capsule, interactive: true)
    }

    private var menu: some View {
        Menu {
            Button("新しいタブ", systemImage: "plus") { browser.open() }
            Button("プライベートタブ", systemImage: "eyeglasses") { browser.open(isPrivate: true) }
            Button("タブ一覧（\(browser.tabs.count)）", systemImage: "square.on.square") { sheet = .tabs }
            Divider()
            if let web = tab.web {
                Button("再読み込み", systemImage: "arrow.clockwise") { web.reload() }
                Button("進む", systemImage: "chevron.forward") { web.goForward() }.disabled(!tab.canGoForward)
                Button(Core.isBookmarked(tab.url) ? "ブックマークを外す" : "ブックマークに追加", systemImage: "star") {
                    Core.toggleBookmark(Page(url: tab.url, title: tab.label))
                }
                Button("ページ内を検索", systemImage: "magnifyingglass") { web.findInteraction?.presentFindNavigator(showingReplace: false) }
                if let url = URL(string: tab.url) { ShareLink(item: url) { Label("共有", systemImage: "square.and.arrow.up") } }
                Divider()
            }
            ForEach(Core.extensions().filter { tab.running.contains($0.id) }) { e in
                ForEach(e.commands ?? []) { c in
                    Button(c.title, systemImage: "puzzlepiece") { browser.protect.send(Core.extensionCommand(c.id), to: e.id, in: tab) }
                }
            }
            Button("AI", systemImage: "sparkles") { sheet = .ai }
            Button("ブックマーク", systemImage: "star") { sheet = .bookmarks }
            Button("履歴", systemImage: "clock") { sheet = .history }
            Button("ダウンロード", systemImage: "arrow.down.circle") { sheet = .downloads }
            Button("拡張機能", systemImage: "puzzlepiece") { sheet = .extensions }
            Button("設定", systemImage: "gearshape") { sheet = .settings }
        } label: {
            Image(systemName: "ellipsis").font(.system(size: 18, weight: .medium)).frame(width: 46, height: 46).contentShape(.circle)
        }
        .accessibilityLabel("メニュー")
    }

    private func go(_ url: String) {
        editing = false
        sheet = nil
        if let u = URL(string: url) { tab.load(u) }
    }

    @ViewBuilder private func list(_ kind: Sheet) -> some View {
        NavigationStack {
            Group {
                switch kind {
                case .ai: AiView(browser: browser)
                case .extensions: ExtensionList(browser: browser, pick: { picking = .extension })
                default: rows(kind)
                }
            }
            .navigationTitle(kind.rawValue).navigationBarTitleDisplayMode(.inline)
            .fileImporter(isPresented: Binding { picking != nil } set: { if !$0 { picking = nil } }, allowedContentTypes: [.item]) { [picking] result in
                read(result, picking)
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func read(_ result: Result<URL, any Error>, _ what: Picking?) {
        guard case .success(let url) = result else { return }
        let open = url.startAccessingSecurityScopedResource()
        defer { if open { url.stopAccessingSecurityScopedResource() } }
        guard let text = try? String(contentsOf: url, encoding: .utf8) else { return }
        Task {
            if what == .bookmarks { _ = await browser.confirm("取り込みました", "\(Core.importBookmarks(text))件のブックマーク", yes: "OK", no: nil) }
            else { await browser.offer(Core.readExtension(text)) }
        }
    }

    private func rows(_ kind: Sheet) -> some View {
            List {
                switch kind {
                case .ai, .extensions: EmptyView()
                case .tabs:
                    ForEach(Array(browser.tabs.enumerated()), id: \.element.id) { i, t in
                        Button { browser.select(i); sheet = nil } label: {
                            Label(t.label, systemImage: t.ai ? "sparkles" : t.isPrivate ? "eyeglasses" : i == browser.active ? "checkmark" : "globe")
                        }
                        .swipeActions { Button("閉じる", role: .destructive) { browser.close(t) } }
                    }
                case .bookmarks: ForEach(Core.bookmarks(), id: \.self) { p in Button { go(p.url) } label: { PageRow(page: p) } }
                case .history:
                    Button("履歴をすべて消去", role: .destructive) { Core.clearHistory(); sheet = nil }
                    ForEach(Core.history(), id: \.self) { p in Button { go(p.url) } label: { PageRow(page: p) } }
                case .downloads: ForEach(browser.downloads, id: \.self) { u in ShareLink(u.lastPathComponent, item: u) }
                case .settings:
                    Picker("検索エンジン", selection: $settings.engine) {
                        Text("Google").tag("google"); Text("DuckDuckGo").tag("duckduckgo"); Text("Bing").tag("bing")
                    }
                    Picker("デザイン", selection: $settings.look) { Text("Liquid Glass").tag("glass"); Text("M3 Expressive").tag("expressive") }
                    if settings.look == "expressive" {
                        Picker("色", selection: $settings.colour) { ForEach(Array(Core.colours.enumerated()), id: \.offset) { Text($1).tag($0) } }
                    }
                    Toggle("透明度を下げる", isOn: $settings.reduceTransparency)
                    Toggle("動きを減らす", isOn: $settings.reduceMotion)
                    Toggle("広告と追跡をブロック", isOn: Binding { settings.shield == "on" } set: { settings.shield = $0 ? "on" : "off" })
                    if let site = URL(string: tab.url)?.host() {
                        Toggle("\(site) ではブロックしない", isOn: Binding { settings.trusted.contains(site) } set: { on in
                            settings.trusted.removeAll { $0 == site }
                            if on { settings.trusted.append(site) }
                        })
                    }
                    Button("ブックマークを取り込む（HTML）") { picking = .bookmarks }
                }
            }
            .onDisappear {
                guard kind == .settings else { return }
                Core.settings = settings
                Task { await browser.protect.start() }
            }
    }
}

struct PageRow: View {
    let page: Page
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(page.title.isEmpty ? page.url : page.title).lineLimit(1)
            Text(Core.host(page.url)).font(.caption).foregroundStyle(.secondary).lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
    }
}

struct ExtensionList: View {
    let browser: Browser
    let pick: () -> Void
    @State private var all = Core.extensions()
    @State private var problem: String?

    var body: some View {
        List {
            Section {
                ForEach(all) { e in
                    Toggle(isOn: Binding { e.on ?? false } set: { problem = Core.setExtension(e.id, on: $0); changed() }) {
                        VStack(alignment: .leading) { Text(e.name); Text(e.description).font(.caption).foregroundStyle(.secondary) }
                    }
                    .swipeActions { Button("削除", role: .destructive) { problem = Core.removeExtension(e.id); changed() } }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            }
            Section("追加") {
                ForEach(Core.gallery()) { e in
                    Button { Task { await browser.offer(Core.readGallery(e.id)); all = Core.extensions() } } label: {
                        VStack(alignment: .leading) { Text(e.name); Text(e.description).font(.caption).foregroundStyle(.secondary) }
                    }
                }
                Button("ファイルから追加", systemImage: "doc", action: pick)
            }
        }
    }
    private func changed() { all = Core.extensions(); browser.extensionsChanged() }
}
