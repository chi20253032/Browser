import SwiftUI
import WebKit

@main struct ShizukuApp: App {
    @State private var browser = Browser()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            ContentView(browser: browser)
                .onOpenURL { browser.open($0) }
        }
        .onChange(of: phase) { if phase != .active { browser.save() } }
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
    case tabs = "タブ一覧", bookmarks = "ブックマーク", history = "履歴", downloads = "ダウンロード", settings = "設定"
    var id: String { rawValue }
}

struct ContentView: View {
    @Bindable var browser: Browser
    @State private var text = ""
    @State private var sheet: Sheet?
    @State private var settings = Core.settings
    @FocusState private var editing: Bool
    @Namespace private var glass

    private var tab: Tab { browser.tab }
    private var motion: Animation? { settings.reduceMotion ? nil : .bouncy(duration: 0.4) }
    private var material: Glass { settings.reduceTransparency ? .regular.tint(Color(.systemBackground).opacity(0.9)) : .regular }

    var body: some View {
        ZStack {
            if let web = tab.web, tab.error == nil {
                WebPage(web: web).id(ObjectIdentifier(tab)).ignoresSafeArea()
            } else {
                home
            }
        }
        .overlay(alignment: .top) {
            if tab.progress < 1, tab.web != nil { ProgressView(value: tab.progress).tint(.accentColor) }
        }
        .safeAreaInset(edge: .bottom) { controls.padding(.horizontal, 14).padding(.bottom, 6) }
        .animation(motion, value: browser.compact)
        .animation(motion, value: editing)
        .sheet(item: $sheet) { list($0) }
        .onChange(of: editing) { if editing { text = tab.url } }
    }

    private var home: some View {
        ZStack {
            MeshGradient(width: 2, height: 2, points: [[0, 0], [1, 0], [0, 1], [1, 1]],
                         colors: tab.isPrivate ? [.indigo, .black, .black, .purple] : [.cyan.opacity(0.5), .orange.opacity(0.35), .mint.opacity(0.4), .indigo.opacity(0.45)])
                .ignoresSafeArea()
            if let error = tab.error {
                VStack(spacing: 12) {
                    Text("このページを開けません").font(.headline)
                    Text(error).font(.subheadline).multilineTextAlignment(.center)
                    Button("再読み込み") { if let u = URL(string: tab.url) { tab.load(u) } }.buttonStyle(.glassProminent)
                }
                .padding(24).glassEffect(material, in: .rect(cornerRadius: 26)).padding()
            } else if tab.isPrivate {
                Label("履歴とCookieは残りません", systemImage: "eyeglasses").foregroundStyle(.white)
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
                        .glassEffect(material.interactive(), in: .rect(cornerRadius: 24))
                    }
                }
                .padding(24)
            }
        }
    }

    private var controls: some View {
        GlassEffectContainer(spacing: 16) {
            VStack(spacing: 12) {
                if editing, text != tab.url {
                    let found = Core.suggest(text)
                    if !found.isEmpty {
                        VStack(spacing: 0) {
                            ForEach(found, id: \.self) { page in
                                Button { go(page.url) } label: { PageRow(page: page).padding(.horizontal, 16).padding(.vertical, 9) }
                                    .buttonStyle(.plain)
                            }
                        }
                        .padding(.vertical, 6)
                        .glassEffect(material, in: .rect(cornerRadius: 26))
                    }
                }
                HStack(spacing: 12) {
                    if !browser.compact && !editing {
                        Button { tab.web?.goBack() } label: { Image(systemName: "chevron.backward").frame(width: 46, height: 46) }
                            .disabled(!tab.canGoBack)
                            .accessibilityLabel("戻る")
                            .glassEffect(material.interactive(), in: .circle)
                            .glassEffectID("back", in: glass)
                    }
                    address
                    if !browser.compact && !editing {
                        menu
                            .glassEffect(material.interactive(), in: .circle)
                            .glassEffectID("menu", in: glass)
                    }
                }
            }
        }
        .buttonStyle(.plain)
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
        .glassEffect(material.interactive(), in: .capsule)
        .glassEffectID("address", in: glass)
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
            Button("ブックマーク", systemImage: "star") { sheet = .bookmarks }
            Button("履歴", systemImage: "clock") { sheet = .history }
            Button("ダウンロード", systemImage: "arrow.down.circle") { sheet = .downloads }
            Button("設定", systemImage: "gearshape") { sheet = .settings }
        } label: {
            Image(systemName: "ellipsis").frame(width: 46, height: 46).contentShape(.circle)
        }
        .accessibilityLabel("メニュー")
    }

    private func go(_ url: String) {
        editing = false
        sheet = nil
        if let u = URL(string: url) { tab.load(u) }
    }

    private func list(_ kind: Sheet) -> some View {
        NavigationStack {
            List {
                switch kind {
                case .tabs:
                    ForEach(Array(browser.tabs.enumerated()), id: \.element.id) { i, t in
                        Button { browser.select(i); sheet = nil } label: {
                            Label(t.label, systemImage: t.isPrivate ? "eyeglasses" : i == browser.active ? "checkmark" : "globe")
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
                    Toggle("透明度を下げる", isOn: $settings.reduceTransparency)
                    Toggle("動きを減らす", isOn: $settings.reduceMotion)
                }
            }
            .navigationTitle(kind.rawValue).navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium, .large])
        .onDisappear { if kind == .settings { Core.settings = settings } }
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
