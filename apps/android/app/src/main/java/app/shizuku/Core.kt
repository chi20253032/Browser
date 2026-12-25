package app.shizuku

import org.json.JSONArray
import org.json.JSONObject

/** The Rust core shared with the other apps. Main thread only, except [blocks]. */
object Core {
    init { System.loadLibrary("shizuku_core") }

    private var handle = 0L

    @JvmStatic private external fun open(path: String): Long
    @JvmStatic private external fun call(store: Long, request: String): String

    /** Whether a request of a page is an ad, a tracker or blocked by an extension. */
    @JvmStatic external fun blocks(url: String, page: String, kind: String, shield: Boolean): Boolean

    fun start(path: String) { if (handle == 0L) handle = open(path) }

    private fun ask(op: String, vararg args: Pair<String, Any>): Any? {
        val request = JSONObject().put("op", op)
        args.forEach { (k, v) -> request.put(k, v) }
        val reply = JSONObject(call(handle, request.toString()))
        if (reply.has("error")) android.util.Log.e("Shizuku", "$op: ${reply.getString("error")}")
        return reply.opt("ok")
    }

    data class Page(val url: String, val title: String)

    private fun pages(value: Any?): List<Page> {
        val a = value as? JSONArray ?: return emptyList()
        return (0 until a.length()).map { a.getJSONObject(it).run { Page(getString("url"), getString("title")) } }
    }

    val tokens: JSONObject by lazy { ask("tokens") as JSONObject }
    fun resolve(text: String): String? = ask("resolve", "text" to text) as? String
    fun host(url: String): String = ask("host", "url" to url) as? String ?: url
    fun visit(url: String, title: String) { ask("visit", "url" to url, "title" to title) }
    fun toggleBookmark(url: String, title: String) = ask("toggleBookmark", "url" to url, "title" to title) == true
    fun isBookmarked(url: String) = ask("isBookmarked", "url" to url) == true
    fun bookmarks() = pages(ask("bookmarks")).asReversed()
    fun history() = pages(ask("history", "limit" to 200))
    fun clearHistory() { ask("clearHistory") }
    fun suggest(text: String) = pages(ask("suggest", "text" to text, "limit" to 5))
    fun settings() = ask("settings") as JSONObject
    fun setSettings(s: JSONObject) { ask("setSettings", "settings" to s) }

    /** What went wrong, if anything. */
    private fun problem(answer: Any?) = (answer as? JSONObject)?.optString("problem")?.ifEmpty { null }
    private fun objects(value: Any?): List<JSONObject> {
        val a = value as? JSONArray ?: return emptyList()
        return (0 until a.length()).map(a::getJSONObject)
    }

    fun importBookmarks(html: String) = ask("importBookmarks", "text" to html) as? Int ?: 0
    fun shieldWanted() = objects(ask("shieldWanted")).map { it.getString("file") to it.getString("url") }
    fun shieldPut(file: String, text: String) = problem(ask("shieldPut", "file" to file, "text" to text))
    fun shieldBuild() { ask("shieldBuild") }
    fun shieldCss(url: String) = ask("shieldCss", "url" to url) as? String ?: ""

    fun extensions() = objects(ask("extensions"))
    fun gallery() = objects(ask("gallery"))
    fun readExtension(text: String) = ask("readExtension", "text" to text) as JSONObject
    fun readGallery(id: String) = ask("readGallery", "id" to id) as JSONObject
    fun installExtension() = problem(ask("installExtension"))
    fun setExtension(id: String, on: Boolean) = problem(ask("setExtension", "id" to id, "on" to on))
    fun removeExtension(id: String) = problem(ask("removeExtension", "id" to id))
    fun extensionScripts() = objects(ask("extensionScripts", "transport" to "listener"))
    fun extensionMessage(id: String, text: String) = ask("extensionMessage", "id" to id, "text" to text) as JSONObject
    fun extensionCommand(command: String) = ask("extensionCommand", "id" to command) as String

    fun agentModels() = objects(ask("agentModels")).map { it.getString("id") to it.getString("name") }
    fun agentWish(text: String, model: String, key: String) = problem(ask("agentWish", "text" to text, "model" to model, "key" to key))
    fun agentRun(name: String) = problem(ask("agentRun", "name" to name))
    fun agentPoll() = ask("agentPoll") as JSONObject
    fun agentReply(id: Int, value: Any?, problem: String?) {
        if (problem != null) ask("agentReply", "id" to id, "problem" to problem) else ask("agentReply", "id" to id, "value" to (value ?: JSONObject.NULL))
    }
    /** Whether AIs may do everything without asking. Only the user's own switch calls this with a value. */
    fun agentFree(on: Boolean? = null): Boolean =
        ((if (on == null) ask("agentFree") else ask("agentFree", "on" to on)) as? JSONObject)?.optBoolean("on") == true
    fun agentCard(text: String) = ask("agentCard", "text" to text) as? JSONObject ?: JSONObject()
    fun agentStop() { ask("agentStop") }
    fun agentSaved(): List<String> = (ask("agentSaved") as? JSONArray)?.let { a -> (0 until a.length()).map(a::getString) } ?: emptyList()
    fun agentSave(name: String) = problem(ask("agentSave", "name" to name))
    fun agentForget(name: String) = problem(ask("agentForget", "name" to name))

    // AIs elsewhere: on a computer of the same network, or through the user's relay.
    private fun told(answer: Any?): Result<String> = (answer as? JSONObject).let { a ->
        a?.optString("text")?.ifEmpty { null }?.let { Result.success(it) } ?: Result.failure(Exception(a?.optString("problem") ?: "失敗しました"))
    }
    fun remoteStart(name: String) = problem(ask("remoteStart", "name" to name))
    fun remoteStop() { ask("remoteStop") }
    fun remoteWake() { ask("remoteWake") }
    fun remoteState() = ask("remoteState") as JSONObject
    fun remoteRead(text: String) = ask("remoteRead", "text" to text) as JSONObject
    fun remoteAccept(text: String) = problem(ask("remoteAccept", "text" to text))
    fun remoteSet(id: String, on: Boolean) = problem(ask("remoteSet", "id" to id, "on" to on))
    fun remoteForget(id: String) = problem(ask("remoteForget", "id" to id))
    fun relayKey() = told(ask("relayKey"))
    fun relayAt(text: String) = problem(ask("relayAt", "text" to text))
    fun relayOn(on: Boolean) = problem(ask("relayOn", "on" to on))
    fun relayLogin() = told(ask("relayLogin"))
    fun relayRevoke() = problem(ask("relayRevoke"))

    fun theme(colour: Int, dark: Boolean) = ask("theme", "colour" to colour, "dark" to dark) as JSONObject

    fun tabs(): Pair<List<Page>, Int> {
        val o = ask("tabs") as JSONObject
        return pages(o.getJSONArray("tabs")) to o.getInt("active")
    }
    fun setTabs(tabs: List<Page>, active: Int) {
        val list = JSONArray()
        tabs.forEach { list.put(JSONObject().put("url", it.url).put("title", it.title)) }
        ask("setTabs", "tabs" to list, "active" to active)
    }
}
