import Foundation

struct Page: Codable, Hashable { var url: String; var title: String }
struct Settings: Codable { var engine: String; var reduceTransparency: Bool; var reduceMotion: Bool }

/// The Rust core shared with the other apps.
enum Core {
    private static let store = shizuku_open(URL.applicationSupportDirectory.appending(path: "data.json").path)

    private struct Reply<T: Decodable>: Decodable { var ok: T?; var error: String? }

    private static func ask<T: Decodable>(_ op: String, _ args: [String: Any] = [:], as: T.Type) -> T? {
        let request = args.merging(["op": op]) { $1 }
        guard let data = try? JSONSerialization.data(withJSONObject: request),
              let text = String(data: data, encoding: .utf8),
              let raw = shizuku_call(store, text) else { return nil }
        defer { shizuku_free(raw) }
        let reply = try? JSONDecoder().decode(Reply<T>.self, from: Data(String(cString: raw).utf8))
        if let error = reply?.error { NSLog("Shizuku %@: %@", op, error) }
        return reply?.ok
    }

    static func resolve(_ text: String) -> URL? { ask("resolve", ["text": text], as: String.self).flatMap(URL.init(string:)) }
    static func host(_ url: String) -> String { ask("host", ["url": url], as: String.self) ?? url }
    static func visit(_ p: Page) { _ = ask("visit", ["url": p.url, "title": p.title], as: Bool.self) }
    static func toggleBookmark(_ p: Page) { _ = ask("toggleBookmark", ["url": p.url, "title": p.title], as: Bool.self) }
    static func isBookmarked(_ url: String) -> Bool { ask("isBookmarked", ["url": url], as: Bool.self) ?? false }
    static func bookmarks() -> [Page] { (ask("bookmarks", as: [Page].self) ?? []).reversed() }
    static func history() -> [Page] { ask("history", ["limit": 200], as: [Page].self) ?? [] }
    static func clearHistory() { _ = ask("clearHistory", as: Bool.self) }
    static func suggest(_ text: String) -> [Page] { ask("suggest", ["text": text, "limit": 5], as: [Page].self) ?? [] }

    static var settings: Settings {
        get { ask("settings", as: Settings.self) ?? Settings(engine: "google", reduceTransparency: false, reduceMotion: false) }
        set {
            let s: [String: Any] = ["engine": newValue.engine, "reduceTransparency": newValue.reduceTransparency, "reduceMotion": newValue.reduceMotion]
            _ = ask("setSettings", ["settings": s], as: Bool.self)
        }
    }

    struct Saved: Codable { var tabs: [Page]; var active: Int }
    static func tabs() -> Saved { ask("tabs", as: Saved.self) ?? Saved(tabs: [], active: 0) }
    static func setTabs(_ tabs: [Page], active: Int) {
        _ = ask("setTabs", ["tabs": tabs.map { ["url": $0.url, "title": $0.title] }, "active": active], as: Bool.self)
    }
}
