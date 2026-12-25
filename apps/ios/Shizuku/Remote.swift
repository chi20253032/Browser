import SwiftUI
import VisionKit

extension Browser {
    static func isPairing(_ url: URL) -> Bool { url.scheme == "shizuku" }

    /// Never without asking: any page or picture can hold such a text.
    func pair(_ text: String) async {
        let offer = Core.remoteRead(text)
        if let problem = offer.problem { _ = await confirm("つなげません", problem, yes: "OK", no: nil); return }
        let note = "このPCのAIが、このiPhoneのShizukuでページを開いて操作できるようになります。ログイン済みのサイトを使うときや、購入・送信などの前には、この画面で確認が出ます。\n\n自分のPCに出したQRコードでなければ、つながないでください。"
        guard await confirm("PC「\(offer.name)」とつなぎますか？", note, yes: "つなぐ") else { return }
        if let problem = Core.remoteAccept(text) { _ = await confirm("つなげません", problem, yes: "OK", no: nil) }
        ai.look()
    }
}

/// Computers and the relay that may use this phone.
struct RemoteView: View {
    let browser: Browser
    @State private var now = Core.remoteState()
    @State private var problem: String?
    @State private var note: String?
    @State private var scanning = false
    @State private var typing = false
    @State private var text = ""
    @State private var address = ""
    private static let deploy = URL(string: "https://deploy.workers.cloudflare.com/?url=https://github.com/chi20253032/browser/tree/claude/wizardly-allen-7c0nlc/relay")!

    var body: some View {
        List {
            if let problem = problem ?? now.problem { Text(problem).foregroundStyle(.red) }
            Section {
                Button("QRコードを読み取る", systemImage: "qrcode.viewfinder") {
                    if DataScannerViewController.isSupported && DataScannerViewController.isAvailable { scanning = true } else { typing = true }
                }
                Button("コードの文字を貼り付ける", systemImage: "doc.on.clipboard") { typing = true }
                ForEach(now.computers) { c in
                    Toggle(isOn: Binding { c.on } set: { done(Core.remoteSet(c.id, on: $0)) }) {
                        VStack(alignment: .leading) { Text(c.name); Text(c.state).font(.caption).foregroundStyle(.secondary) }
                    }
                    .swipeActions { Button("削除", role: .destructive) { done(Core.remoteForget(c.id)) } }
                }
            } header: { Text("PCのAIから操作（同じWi-Fi）") } footer: {
                Text("PCの「スマホを追加」に出るQRコードを読み取ってください。Shizukuを画面に出している間だけ操作できます。")
            }
            Section {
                if !now.relay.url.isEmpty {
                    Toggle(isOn: Binding { now.relay.on } set: { done(Core.relayOn($0)) }) {
                        VStack(alignment: .leading) { Text("外からの操作"); Text(now.relay.state).font(.caption).foregroundStyle(.secondary) }
                    }
                }
                Button("① 中継の鍵をコピー") { told(Core.relayKey()) { copy($0); note = "コピーしました。中継の DEVICE_KEY に貼り付けてください" } }
                Button("② 自分の中継を作る（Cloudflare）") { browser.open(Self.deploy) }
                HStack {
                    TextField("③ 中継のアドレス", text: $address).textInputAutocapitalization(.never).autocorrectionDisabled().keyboardType(.URL)
                    Button("つなぐ") { done(Core.relayAt(address)) }.disabled(address.isEmpty)
                }
                if !now.relay.url.isEmpty {
                    Button("④ ログイン番号を出す") {
                        told(Core.relayLogin()) { n in note = "\(n.prefix(4)) \(n.suffix(4))\nClaudeのアプリで中継に接続すると出るページに、この番号を入れてください。10分間、1回だけ使えます。自分で始めた接続でなければ、入れないでください" }
                    }
                    Button("Claudeに入れるアドレスをコピー") { copy(now.relay.url + "/mcp"); note = "コピーしました" }
                    Button("つないだAIをすべて取り消す", role: .destructive) { done(Core.relayRevoke()) }
                    Button("中継の設定を消す", role: .destructive) { address = ""; done(Core.relayAt("")) }
                }
            } header: { Text("外のAIから操作") } footer: {
                Text("自分のCloudflareに作った中継を通します。iPhoneでは、Shizukuを画面に出している間だけ操作できるので、別の端末のClaudeから使うときのものです。")
            }
        }
        .navigationTitle("PCや外のAIとつなぐ").navigationBarTitleDisplayMode(.inline)
        .task {
            address = now.relay.url
            while !Task.isCancelled { try? await Task.sleep(for: .seconds(1)); now = Core.remoteState() }
        }
        .sheet(isPresented: $scanning) { Scanner { found in scanning = false; Task { try? await Task.sleep(for: .milliseconds(600)); await browser.pair(found); now = Core.remoteState() } } }
        .alert("PCとつなぐ", isPresented: $typing) {
            TextField("shizuku://…", text: $text)
            Button("つなぐ") { let t = text; text = ""; Task { try? await Task.sleep(for: .milliseconds(600)); await browser.pair(t); now = Core.remoteState() } }
            Button("キャンセル", role: .cancel) {}
        }
        .alert(note ?? "", isPresented: Binding { note != nil } set: { if !$0 { note = nil } }) { Button("OK") {} }
    }

    private func done(_ wrong: String?) { problem = wrong; browser.ai.look(); now = Core.remoteState() }
    private func told(_ answer: Core.Told, _ use: (String) -> Void) {
        if let t = answer.text { problem = nil; use(t) } else { problem = answer.problem }
    }
    /// Keys and numbers stay on this device and vanish after ten minutes.
    private func copy(_ text: String) {
        UIPasteboard.general.setItems([["public.utf8-plain-text": text]], options: [.localOnly: true, .expirationDate: Date.now.addingTimeInterval(600)])
    }
}

/// The system's own scanner.
struct Scanner: UIViewControllerRepresentable {
    let found: (String) -> Void

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        var found: ((String) -> Void)?
        func dataScanner(_ scanner: DataScannerViewController, didAdd added: [RecognizedItem], allItems: [RecognizedItem]) {
            for case .barcode(let code) in added {
                guard let text = code.payloadStringValue, let use = found else { continue }
                found = nil
                scanner.stopScanning()
                use(text)
            }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])], isHighlightingEnabled: true)
        context.coordinator.found = found
        scanner.delegate = context.coordinator
        try? scanner.startScanning()
        return scanner
    }
    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {}
}
