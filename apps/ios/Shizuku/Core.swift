import SwiftUI

struct Page: Codable, Hashable { var url: String; var title: String }
struct Settings: Codable {
    var engine = "google", reduceTransparency = false, reduceMotion = false
    var look = "glass", colour = 0, syncFolder = "", shield = "on"
    var trusted: [String] = []
}
struct Extension: Decodable, Identifiable {
    struct Command: Decodable, Identifiable { var id: String; var title: String }
    var id: String; var name: String; var description: String
    var on: Bool?; var grants: [String]?; var commands: [Command]?
}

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
    static func retitle(_ p: Page) { _ = ask("retitle", ["url": p.url, "title": p.title], as: Bool.self) }
    static func toggleBookmark(_ p: Page) { _ = ask("toggleBookmark", ["url": p.url, "title": p.title], as: Bool.self) }
    static func isBookmarked(_ url: String) -> Bool { ask("isBookmarked", ["url": url], as: Bool.self) ?? false }
    static func bookmarks() -> [Page] { (ask("bookmarks", as: [Page].self) ?? []).reversed() }
    static func history() -> [Page] { ask("history", ["limit": 200], as: [Page].self) ?? [] }
    static func clearHistory() { _ = ask("clearHistory", as: Bool.self) }
    static func suggest(_ text: String) -> [Page] { ask("suggest", ["text": text, "limit": 5], as: [Page].self) ?? [] }

    static var settings: Settings {
        get { ask("settings", as: Settings.self) ?? Settings() }
        set {
            guard let data = try? JSONEncoder().encode(newValue), let s = try? JSONSerialization.jsonObject(with: data) else { return }
            _ = ask("setSettings", ["settings": s], as: Bool.self)
        }
    }

    // Answers without a fixed shape, and what went wrong if anything.
    private static func raw(_ op: String, _ args: [String: Any] = [:]) -> Any? {
        guard let data = try? JSONSerialization.data(withJSONObject: args.merging(["op": op]) { $1 }),
              let text = String(data: data, encoding: .utf8), let raw = shizuku_call(store, text) else { return nil }
        defer { shizuku_free(raw) }
        let reply = try? JSONSerialization.jsonObject(with: Data(String(cString: raw).utf8)) as? [String: Any]
        if let error = reply?["error"] { NSLog("Shizuku %@: %@", op, "\(error)") }
        return reply?["ok"]
    }
    private static func problem(_ answer: Any?) -> String? { (answer as? [String: Any])?["problem"] as? String }

    nonisolated struct Theme { var colours: [String: Color] = [:]; subscript(_ name: String) -> Color { colours[name] ?? .accentColor } }
    static func theme(_ colour: Int, dark: Bool) -> Theme {
        let all = raw("theme", ["colour": colour, "dark": dark]) as? [String: Any] ?? [:]
        return Theme(colours: all.compactMapValues { v in
            guard let c = v as? [Double], c.count >= 3 else { return nil }
            return Color(red: c[0], green: c[1], blue: c[2])
        })
    }
    static let colours: [String] = ask("colours", as: [String].self) ?? []

    struct FilterList: Decodable { var file: String; var url: String }
    static func shieldWanted() -> [FilterList] { ask("shieldWanted", as: [FilterList].self) ?? [] }
    static func shieldPut(_ file: String, _ text: String) -> String? { problem(raw("shieldPut", ["file": file, "text": text])) }
    static func webkitRules() -> String { ask("webkitRules", as: String.self) ?? "" }
    nonisolated static func shieldRules() -> [String] {
        guard let raw = shizuku_shield_rules() else { return [] }
        defer { shizuku_free(raw) }
        return (try? JSONDecoder().decode([String].self, from: Data(String(cString: raw).utf8))) ?? []
    }
    static func importBookmarks(_ html: String) -> Int { ask("importBookmarks", ["text": html], as: Int.self) ?? 0 }

    struct Script: Decodable { var id: String; var code: String }
    static func extensions() -> [Extension] { ask("extensions", as: [Extension].self) ?? [] }
    static func gallery() -> [Extension] { ask("gallery", as: [Extension].self) ?? [] }
    static func extensionScripts() -> [Script] { ask("extensionScripts", ["transport": "webKit"], as: [Script].self) ?? [] }
    static func readGallery(_ id: String) -> [String: Any] { raw("readGallery", ["id": id]) as? [String: Any] ?? [:] }
    static func readExtension(_ text: String) -> [String: Any] { raw("readExtension", ["text": text]) as? [String: Any] ?? [:] }
    static func installExtension() -> String? { problem(raw("installExtension")) }
    static func setExtension(_ id: String, on: Bool) -> String? { problem(raw("setExtension", ["id": id, "on": on])) }
    static func removeExtension(_ id: String) -> String? { problem(raw("removeExtension", ["id": id])) }
    static func extensionMessage(_ id: String, _ text: String) -> [String: Any] { raw("extensionMessage", ["id": id, "text": text]) as? [String: Any] ?? [:] }
    static func extensionCommand(_ id: String) -> String { ask("extensionCommand", ["id": id], as: String.self) ?? "" }

    struct Model: Decodable { var id: String; var name: String }
    static func agentModels() -> [Model] { ask("agentModels", as: [Model].self) ?? [] }
    static func agentWish(_ text: String, model: String, key: String) -> String? { problem(raw("agentWish", ["text": text, "model": model, "key": key])) }
    static func agentRun(_ name: String) -> String? { problem(raw("agentRun", ["name": name])) }
    static func agentPoll() -> [String: Any] { raw("agentPoll") as? [String: Any] ?? [:] }
    static func agentReply(_ id: Int, value: Any) { _ = raw("agentReply", ["id": id, "value": value]) }
    static func agentReply(_ id: Int, problem: String) { _ = raw("agentReply", ["id": id, "problem": problem]) }
    /// Whether AIs may do everything without asking. Only the user's own switch calls this with a value.
    static func agentFree(_ on: Bool? = nil) -> Bool {
        let answer = raw("agentFree", on.map { ["on": $0] } ?? [:])
        return (answer as? [String: Any])?["on"] as? Bool ?? false
    }
    static func agentCard(_ text: String) -> [String: Any] { raw("agentCard", ["text": text]) as? [String: Any] ?? ["problem": "カードを読めません"] }
    static func agentStop() { _ = raw("agentStop") }
    static func agentSaved() -> [String] { ask("agentSaved", as: [String].self) ?? [] }
    static func agentSave(_ name: String) -> String? { problem(raw("agentSave", ["name": name])) }
    static func agentForget(_ name: String) -> String? { problem(raw("agentForget", ["name": name])) }

    // AIs elsewhere: on a computer of the same network, or through the user's relay.
    nonisolated struct Remote: Decodable {
        struct Computer: Decodable, Identifiable { var id: String; var name: String; var on: Bool; var state: String }
        struct Relay: Decodable { var url = ""; var on = false; var state = ""; var here = false }
        var computers: [Computer] = []
        var active = false
        var problem: String?
        var relay = Relay()
    }
    struct Told: Decodable { var text: String?; var problem: String? }
    static func remoteStart(_ name: String) -> String? { problem(raw("remoteStart", ["name": name])) }
    static func remoteWake() { _ = raw("remoteWake") }
    static func remoteState() -> Remote { ask("remoteState", as: Remote.self) ?? Remote() }
    static func remoteRead(_ text: String) -> (name: String, problem: String?) {
        let a = raw("remoteRead", ["text": text])
        return ((a as? [String: Any])?["name"] as? String ?? "", problem(a))
    }
    static func remoteAccept(_ text: String) -> String? { problem(raw("remoteAccept", ["text": text])) }
    static func remoteSet(_ id: String, on: Bool) -> String? { problem(raw("remoteSet", ["id": id, "on": on])) }
    static func remoteForget(_ id: String) -> String? { problem(raw("remoteForget", ["id": id])) }
    static func relayKey() -> Told { ask("relayKey", as: Told.self) ?? Told() }
    static func relayAt(_ text: String) -> String? { problem(raw("relayAt", ["text": text])) }
    static func relayOn(_ on: Bool) -> String? { problem(raw("relayOn", ["on": on])) }
    static func relayLogin() -> Told { ask("relayLogin", as: Told.self) ?? Told() }
    static func relayRevoke() -> String? { problem(raw("relayRevoke")) }

    struct Saved: Codable { var tabs: [Page]; var active: Int }
    static func tabs() -> Saved { ask("tabs", as: Saved.self) ?? Saved(tabs: [], active: 0) }
    static func setTabs(_ tabs: [Page], active: Int) {
        _ = ask("setTabs", ["tabs": tabs.map { ["url": $0.url, "title": $0.title] }, "active": active], as: Bool.self)
    }
}
