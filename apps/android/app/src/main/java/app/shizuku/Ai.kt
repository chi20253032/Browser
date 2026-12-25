package app.shizuku

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Handler
import android.os.Looper
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.webkit.WebView
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyStore
import java.util.concurrent.Executors
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Does in the app what the AI in the Rust core asks for. Everything happens on the main thread
 * except requests to the AI's service.
 */
class Ai(private val context: Context, private val host: Host) {
    interface Host {
        /** Opens a tab behind the others; null when that is not possible. */
        fun aiOpen(url: String, own: Boolean, private: Boolean): Int?
        fun aiCurrent(): JSONObject?
        fun aiLook(tab: Int): JSONObject?
        fun aiGo(tab: Int, url: String): Boolean
        fun aiClose(tab: Int): Boolean
        /** Begins with one of the user's tabs. */
        fun aiTake(tab: Int): Boolean
        fun aiDialog(tab: Int, yes: Boolean, text: String)
        /** Everything outside pages; throws with what is wrong. */
        fun aiControl(input: JSONObject): Any?
        fun aiFile(name: String): JSONObject
        /** The core has changed settings, extensions and so on. */
        fun aiSettled(what: String)
        fun aiWeb(tab: Int): WebView?
        fun aiAsk(title: String, text: String, done: (Boolean) -> Unit)
        fun aiChanged()
        /** Whether AIs elsewhere may use this phone, so it has to stay awake for them. */
        fun aiRemote(on: Boolean)
    }

    class Line(val kind: String, val text: String)

    val lines = mutableListOf<Line>()
    var working = false
        private set
    var savable = false
        private set
    private var remote = false
    private val round = Runnable(::poll)
    private val main = Handler(Looper.getMainLooper())
    private val net = Executors.newCachedThreadPool()
    private val vault = context.getSharedPreferences("ai", Context.MODE_PRIVATE)

    var model: Int
        get() = vault.getInt("model", 0)
        set(value) { vault.edit().putInt("model", value).apply() }

    // ---- The user's key, encrypted by one that never leaves the phone's key store ----

    private fun secret(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey("ai", null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(
                KeyGenParameterSpec.Builder("ai", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build()
            )
        }.generateKey()
    }

    var key by Kept("key")
    /** The user's card, as typed; AIs fill it in without seeing it. */
    var card by Kept("card")
    private var kept by Kept("logins")

    class Login(val site: String, val user: String, val password: String)

    var logins: List<Login>
        get() = runCatching { JSONArray(kept).let { a -> (0 until a.length()).map { i -> a.getJSONArray(i).let { Login(it.getString(0), it.getString(1), it.getString(2)) } } } }.getOrDefault(emptyList())
        set(value) { kept = if (value.isEmpty()) "" else JSONArray(value.map { JSONArray(listOf(it.site, it.user, it.password)) }).toString() }

    /** What the page's script needs to fill in a login or the card. */
    private fun secret(url: String, wantsCard: Boolean): JSONObject {
        val page = android.net.Uri.parse(url)
        check(page.scheme == "https") { "保護されていないページには入れません" }
        if (wantsCard) {
            check(card.isNotEmpty()) { "カードが登録されていません。「AIの設定」で利用者に登録してもらってください" }
            return Core.agentCard(card)
        }
        val host = page.host?.lowercase() ?: ""
        val login = logins.lastOrNull { host == it.site || host.endsWith("." + it.site) } ?: error("このサイトのログインは登録されていません。「AIの設定」で利用者に登録してもらってください")
        return JSONObject().put("origin", "https://" + host + (if (page.port == -1 || page.port == 443) "" else ":${page.port}")).put("user", login.user).put("password", login.password)
    }

    private inner class Kept(private val name: String) {
        operator fun getValue(owner: Any?, property: kotlin.reflect.KProperty<*>): String = read()
        operator fun setValue(owner: Any?, property: kotlin.reflect.KProperty<*>, value: String) = write(value)

        private fun read(): String = runCatching {
            val (iv, text) = (vault.getString(name, null) ?: return "").split(":").map { Base64.decode(it, Base64.NO_WRAP) }
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, secret(), GCMParameterSpec(128, iv))
            String(cipher.doFinal(text))
        }.getOrDefault("")
        private fun write(value: String) {
            if (value.isEmpty()) return vault.edit().remove(name).apply()
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, secret())
            val text = listOf(cipher.iv, cipher.doFinal(value.toByteArray())).joinToString(":") { Base64.encodeToString(it, Base64.NO_WRAP) }
            vault.edit().putString(name, text).apply()
        }
    }

    // ---- Work ----

    /** Null when it has begun, otherwise what is wrong. */
    fun wish(text: String): String? {
        val models = Core.agentModels()
        val problem = Core.agentWish(text, models[model % models.size].first, key)
        if (problem == null) { lines += Line("doing", "あなた: $text"); begin() }
        return problem
    }

    fun run(name: String): String? {
        val problem = Core.agentRun(name)
        if (problem == null) { lines.clear(); lines += Line("doing", "手順「$name」を実行"); begin() }
        return problem
    }

    fun stop() = Core.agentStop()

    private fun begin() {
        working = true
        savable = false
        host.aiChanged()
        look()
    }

    /** Asks the core now what there is to do; needed after anything that may begin work. */
    fun look() {
        main.removeCallbacks(round)
        main.post(round)
    }

    fun end() {
        stop()
        Core.remoteStop()
        main.removeCallbacks(round)
    }

    private fun poll() {
        val now = Core.agentPoll()
        val needs = now.getJSONArray("needs")
        for (i in 0 until needs.length()) serve(needs.getJSONObject(i))
        val changed = now.getJSONArray("changed")
        for (i in 0 until changed.length()) host.aiSettled(changed.getString(i))
        val says = now.getJSONArray("says")
        for (i in 0 until says.length()) says.getJSONObject(i).let { lines += Line(it.getString("kind"), it.getString("text")) }
        val worked = working
        working = now.getBoolean("working")
        savable = now.getBoolean("savable")
        if (says.length() > 0 || worked && !working) host.aiChanged()
        now.getBoolean("remote").let { if (it != remote) { remote = it; host.aiRemote(it) } }
        main.removeCallbacks(round)
        if (working || now.getBoolean("busy")) main.postDelayed(round, 12) else if (remote) main.postDelayed(round, 200)
    }

    private fun serve(need: JSONObject) {
        val id = need.getInt("id")
        fun ok(value: Any?) = Core.agentReply(id, value ?: JSONObject.NULL, null)
        fun fail(problem: String) = Core.agentReply(id, null, problem)
        val gone = "そのタブはもうありません"
        val tab = need.optInt("tab")
        when (need.getString("do")) {
            "open" -> host.aiOpen(need.getString("url"), need.getBoolean("own"), need.getBoolean("private"))?.let(::ok)
                ?: fail("この端末のWebViewは古いため、ログイン情報を分けたタブを作れません。as_user を使ってください")
            "current" -> host.aiCurrent()?.let(::ok) ?: fail("操作できるページが前に出ていません")
            "look" -> host.aiLook(tab)?.let(::ok) ?: fail(gone)
            "go" -> if (host.aiGo(tab, need.getString("url"))) ok(null) else fail(gone)
            "close" -> if (host.aiClose(tab)) ok(null) else fail(gone)
            "eval" -> {
                val web = host.aiWeb(tab) ?: return fail(gone)
                // The answer is a JSON text of the string that the code returned.
                web.evaluateJavascript(need.getString("code")) { ok(runCatching { JSONTokener(it).nextValue() as? String }.getOrNull() ?: "") }
            }
            "shot" -> host.aiWeb(tab)?.let { ok(picture(it)) } ?: fail(gone)
            "take" -> if (host.aiTake(tab)) ok(null) else fail("そのタブはないか、ページがありません")
            "dialog" -> { host.aiDialog(tab, need.getBoolean("yes"), need.getString("text")); ok(null) }
            "secret" -> runCatching { secret(need.getString("url"), need.getBoolean("card")) }.fold(::ok) { fail(it.message ?: "できません") }
            "control" -> runCatching { host.aiControl(need.getJSONObject("input")) }.fold(::ok) { fail(it.message ?: "できません") }
            "file" -> net.execute {
                val answer = runCatching { host.aiFile(need.getString("name")) }
                main.post { answer.fold(::ok) { fail(it.message ?: "ファイルを読めません") } }
            }
            "ask" -> host.aiAsk(need.getString("title"), need.getString("text")) { ok(it) }
            "fetch" -> net.execute {
                val answer = runCatching { fetch(need) }
                main.post { answer.fold(::ok) { fail("通信できませんでした: ${it.message}") } }
            }
        }
    }

    private fun picture(web: WebView): String? {
        if (web.width == 0 || web.height == 0) return null
        val scale = minOf(1f, 1000f / web.width)
        val bitmap = Bitmap.createBitmap((web.width * scale).toInt(), (web.height * scale).toInt(), Bitmap.Config.ARGB_8888)
        Canvas(bitmap).apply { scale(scale, scale); translate(-web.scrollX.toFloat(), -web.scrollY.toFloat()) }.let(web::draw)
        val out = ByteArrayOutputStream()
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    }

    private fun fetch(need: JSONObject): JSONObject {
        val connection = URL(need.getString("url")).openConnection() as HttpURLConnection
        connection.requestMethod = need.getString("method")
        connection.connectTimeout = 30_000
        connection.readTimeout = 600_000
        connection.instanceFollowRedirects = false
        val headers = need.getJSONArray("headers")
        for (i in 0 until headers.length()) headers.getJSONArray(i).let {
            // Set by the system, which unpacks only what it asked for itself.
            if (it.getString(0).lowercase() !in setOf("accept-encoding", "content-length", "host")) connection.setRequestProperty(it.getString(0), it.getString(1))
        }
        val body = need.getString("body")
        if (body.isNotEmpty()) { connection.doOutput = true; connection.outputStream.use { it.write(body.toByteArray()) } }
        val status = connection.responseCode
        val text = (if (status >= 400) connection.errorStream else connection.inputStream)?.use { it.readBytes().decodeToString() } ?: ""
        val answer = JSONArray()
        connection.headerFields.forEach { (k, v) -> if (k != null) v.forEach { answer.put(JSONArray().put(k).put(it)) } }
        return JSONObject().put("status", status).put("headers", answer).put("body", text)
    }
}
