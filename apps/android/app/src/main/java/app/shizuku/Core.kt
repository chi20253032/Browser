package app.shizuku

import org.json.JSONArray
import org.json.JSONObject

/** The Rust core shared with the other apps. Main thread only. */
object Core {
    init { System.loadLibrary("shizuku_core") }

    private var handle = 0L

    @JvmStatic private external fun open(path: String): Long
    @JvmStatic private external fun call(store: Long, request: String): String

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
