package app.shizuku

import android.Manifest
import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.app.AlertDialog
import android.app.DownloadManager
import android.app.role.RoleManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.os.Build
import android.os.Message
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.view.GestureDetector
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.compose.ui.platform.ComposeView
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.net.URL
import kotlin.concurrent.thread

class MainActivity : ComponentActivity(), Ai.Host {
    private class Tab(url: String, var title: String, val private: Boolean, val ai: Boolean = false) {
        val id = ++last
        /** Also read by the threads that load the page. */
        @Volatile var url = url
        var web: WebView? = null
        var loading = false
        var error: String? = null
        /** Tabs this one opened, for the AI. */
        val opened = mutableListOf<Int>()
        /** When an AI last looked at the page while everything is handed over. */
        var held = -1_000_000L
        /** What the page has asked, for the AI. */
        val told = mutableListOf<String>()
        /** The page's questions are agreed to for now, with this text. */
        var agrees: String? = null
        /** Answers a question of the page that waits for the user. */
        var question: (() -> Unit)? = null
        /** Extensions running in the page, and how to reach them. */
        val running = mutableMapOf<String, JavaScriptReplyProxy>()
        val profile get() = if (!private) null else if (ai) AI else PRIVATE

        private companion object { var last = 0 }
        val label get() = title.ifEmpty { if (url.isEmpty()) if (private) "プライベートタブ" else "新しいタブ" else Core.host(url) }
    }

    private val tabs = mutableListOf<Tab>()
    private var active = 0
    /** Addresses of closed tabs, the latest last. */
    private val closed = mutableListOf<String>()
    private val tab get() = tabs[active]
    private var compact = false

    private lateinit var root: GlassLayout
    private lateinit var content: FrameLayout
    private lateinit var material: ComposeView
    private val shell = Shell()
    private val expressive get() = shell.on
    private var topInset = 0
    private var keyboard = 0
    private lateinit var pages: FrameLayout
    /** Pages the AI works in while another one is in front; hidden ones would stand still. */
    private lateinit var backstage: FrameLayout
    private lateinit var count: TextView
    private lateinit var ai: Ai
    @Volatile private var shield = false
    @Volatile private var trusted = emptySet<String>()
    private lateinit var home: LinearLayout
    private lateinit var bar: LinearLayout
    private lateinit var left: TextView
    private lateinit var right: TextView
    private lateinit var address: EditText
    private lateinit var panel: LinearLayout
    private lateinit var loadBar: View
    private var bottomInset = 0
    private var fullscreen: Pair<View, WebChromeClient.CustomViewCallback>? = null
    private var chooser: ValueCallback<Array<Uri>>? = null
    private val waiting = mutableMapOf<Int, (Boolean) -> Unit>()
    private var nextRequest = 100

    private fun dp(v: Float) = (v * resources.displayMetrics.density).toInt()
    private val ink get() = if (root.dark) Color.WHITE else Color.rgb(13, 13, 18)
    private val calm get() = Core.settings().getBoolean("reduceMotion")

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        Core.start(filesDir.resolve("data.json").path)
        if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            // Left over only if the app was killed with private tabs open.
            for (p in listOf(PRIVATE, AI)) runCatching { ProfileStore.getInstance().deleteProfile(p) }
        }
        ai = Ai(applicationContext, this)
        free = Core.agentFree()
        startShield()
        window.setDecorFitsSystemWindows(false)
        build()
        setContentView(root)
        root.opaque = Core.settings().getBoolean("reduceTransparency")
        applyLook()

        val (saved, index) = Core.tabs()
        saved.forEach { tabs += Tab(it.url, it.title, false) }
        val given = intent?.data?.toString()
        val link = given?.takeUnless(::isPairing)
        if (link != null || tabs.isEmpty()) tabs += Tab(link ?: "", "", false)
        select(if (link != null) tabs.lastIndex else index.coerceIn(0, tabs.lastIndex))
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = back()
        })
        Core.remoteStart(phoneName())?.let(::toast)
        ai.look()
        // Not again when Android brings the window back with the same intent.
        if (state == null && given != null && isPairing(given)) pair(given)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.data?.toString()?.let { if (isPairing(it)) pair(it) else open(it, false) }
    }

    private var inFront = false

    override fun onResume() {
        super.onResume()
        inFront = true
        Stay.quiet(this)
        Core.remoteWake()
        ai.look()
    }

    override fun onPause() {
        inFront = false
        super.onPause()
        save()
        CookieManager.getInstance().flush()
    }

    private fun save() {
        val keep = tabs.filter { !it.private && !it.ai && it.url.isNotEmpty() }
        Core.setTabs(keep.map { Core.Page(it.url, it.title) }, keep.indexOf(tabs.getOrNull(active)).coerceAtLeast(0))
    }

    // ---- Views ----

    private fun label(text: String, size: Float, bold: Boolean = false) = TextView(this).apply {
        this.text = text
        textSize = size
        setTextColor(ink)
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        gravity = Gravity.CENTER_VERTICAL
        if (bold) setTypeface(typeface, android.graphics.Typeface.BOLD)
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun press(v: View, action: () -> Unit) {
        v.setOnClickListener { action() }
        v.setOnTouchListener { _, e ->
            val to = when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> 1f + dp(Core.tokens.getDouble("pressGrow").toFloat()) / maxOf(v.width, v.height, 1).toFloat()
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> 1f
                else -> null
            }
            if (to != null && !calm) {
                val move = if (to > 1f) Spring("press") else Spring("release")
                v.animate().scaleX(to).scaleY(to).setDuration(move.duration).setInterpolator(move).start()
            }
            false
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun build() {
        root = GlassLayout(this)
        content = FrameLayout(this)
        home = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; gravity = Gravity.CENTER }
        pages = FrameLayout(this)
        backstage = object : FrameLayout(this) {
            // Behind other apps the pages an AI works in go on as if they were seen.
            override fun dispatchWindowVisibilityChanged(visibility: Int) = super.dispatchWindowVisibilityChanged(if (awake) View.VISIBLE else visibility)
        }
        content.addView(backstage, full())
        content.addView(home, full())
        content.addView(pages, full())
        root.addView(content, full())

        bar = LinearLayout(this).apply { gravity = Gravity.CENTER_VERTICAL }
        address = EditText(this).apply {
            background = null
            isSingleLine = true
            textSize = 15f
            hint = "検索またはアドレスを入力"
            gravity = Gravity.CENTER
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            imeOptions = EditorInfo.IME_ACTION_GO
            setSelectAllOnFocus(true)
            setPadding(dp(16f), 0, dp(16f), 0)
        }
        bar.addView(address, LinearLayout.LayoutParams(-1, -1))
        left = label("‹", 30f).apply { gravity = Gravity.CENTER; contentDescription = "戻る" }
        count = label("1", 13f, true).apply { gravity = Gravity.CENTER; contentDescription = "タブ一覧" }
        right = label("⋮", 24f).apply { gravity = Gravity.CENTER; contentDescription = "メニュー" }
        panel = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; visibility = View.GONE }
        loadBar = View(this).apply { setBackgroundColor(Color.rgb(41, 122, 245)); visibility = View.GONE }

        val h = dp(50f)
        root.addView(bar, FrameLayout.LayoutParams(-1, h, Gravity.TOP))
        root.addView(left, FrameLayout.LayoutParams(h, h, Gravity.TOP or Gravity.START))
        root.addView(count, FrameLayout.LayoutParams(h, h, Gravity.TOP or Gravity.END))
        root.addView(right, FrameLayout.LayoutParams(h, h, Gravity.TOP or Gravity.END))
        root.addView(panel, FrameLayout.LayoutParams(-1, -2, Gravity.TOP))
        root.addView(loadBar, FrameLayout.LayoutParams(0, dp(2.5f), Gravity.TOP))
        listOf(bar, left, count, right).forEach { root.glass(it, 25f, 0f) }
        root.glass(panel, Core.tokens.getDouble("panelRadius").toFloat(), 1f)

        press(left) { back() }
        press(count) { tabPanel() }
        press(right) { if (panel.visibility == View.VISIBLE) closePanel() else mainPanel() }
        address.setOnEditorActionListener { _, _, event ->
            if (event == null || event.action == KeyEvent.ACTION_DOWN) Core.resolve(address.text.toString())?.let(::load)
            true
        }
        address.setOnFocusChangeListener { _, focused ->
            if (focused) {
                setCompact(false)
                address.setText(tab.url)
                address.gravity = Gravity.CENTER_VERTICAL or Gravity.START
                address.post { address.selectAll() }
            } else {
                closePanel()
                refresh()
            }
        }
        address.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: Editable) {
                if (address.hasFocus() && s.toString() != tab.url) suggestions(s.toString())
            }
        })
        // A sideways swipe on the bar changes tabs; a tap while small restores it.
        val swipe = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onFling(a: MotionEvent?, b: MotionEvent, vx: Float, vy: Float): Boolean {
                if (kotlin.math.abs(vx) < kotlin.math.abs(vy) * 1.5f || address.hasFocus()) return false
                select((active + if (vx < 0) 1 else tabs.size - 1) % tabs.size)
                return true
            }
        })
        address.setOnTouchListener { _, e ->
            if (compact) {
                if (e.actionMasked == MotionEvent.ACTION_UP) setCompact(false)
                true
            } else swipe.onTouchEvent(e)
        }
        root.setOnApplyWindowInsetsListener { _, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            val ime = insets.getInsets(WindowInsets.Type.ime())
            bottomInset = maxOf(bars.bottom, ime.bottom)
            topInset = bars.top; keyboard = ime.bottom
            content.setPadding(bars.left, 0, bars.right, 0)
            inset()
            (loadBar.layoutParams as FrameLayout.LayoutParams).topMargin = bars.top
            place(if (compact) 1f else 0f)
            insets
        }
        shell.back = ::back
        shell.go = { text -> Core.resolve(text)?.let(::load) }
        shell.typed = { suggestions(it) }
        shell.menu = ::mainPanel
        shell.showTabs = ::tabPanel
        shell.newTab = { open("", false) }
        shell.reload = { tab.web?.run { if (shell.progress < 1f) stopLoading() else reload() } }
        shell.dismissed = { shell.sheet = null }
        material = ComposeView(this).apply { setContent { ExpressiveChrome(shell) } }
        root.addView(material, FrameLayout.LayoutParams(-1, -2, Gravity.TOP))
        paintHome()
    }

    /** Shows either the glass controls or Google's Material 3 Expressive ones. */
    private fun applyLook() {
        closePanel()
        shell.on = Core.settings().optString("look") == "expressive"
        shell.colour = Core.settings().optInt("colour")
        listOf(bar, left, count, right).forEach { it.visibility = if (expressive) View.GONE else View.VISIBLE }
        material.visibility = if (expressive) View.VISIBLE else View.GONE
        loadBar.visibility = View.GONE
        inset()
        paintHome()
    }

    private fun inset() {
        val top = if (expressive) dp(Shell.TOOLBAR) else 0
        content.setPadding(content.paddingLeft, topInset + top, content.paddingRight, keyboard)
        slide()
    }

    /** The page starts below the glass and moves under it once it is scrolled, as in Chrome. */
    private fun slide() {
        val room = if (expressive) 0 else dp(74f)
        val web = tabs.getOrNull(active)?.web
        val y = web?.scrollY ?: 0
        // A page that does not scroll has to fit into what is left.
        val fits = room > 0 && web != null && y == 0 && !web.canScrollVertically(1) && !web.canScrollVertically(-1)
        val bottom = if (fits || pages.paddingBottom > 0 && y == 0 && room > 0) room else 0
        if (pages.paddingBottom != bottom) pages.setPadding(0, 0, 0, bottom)
        pages.translationY = (room - y).coerceIn(0, room).toFloat()
    }

    private fun full() = FrameLayout.LayoutParams(-1, -1)

    private fun paintHome() {
        val colors = if (tabs.getOrNull(active)?.private == true) intArrayOf(0xFF1B1530.toInt(), 0xFF14263A.toInt(), 0xFF2A1630.toInt())
        else if (root.dark) intArrayOf(0xFF16323C.toInt(), 0xFF23264A.toInt(), 0xFF3A2A22.toInt())
        else intArrayOf(0xFFA9DCE8.toInt(), 0xFFC9CBF6.toInt(), 0xFFFBDDBE.toInt())
        home.background = GradientDrawable(GradientDrawable.Orientation.TL_BR, colors)
        val on = if (tabs.getOrNull(active)?.private == true) Color.WHITE else ink
        home.removeAllViews()
        val private = tabs.getOrNull(active)?.private == true
        val marks = if (private) emptyList() else Core.bookmarks().take(8)
        val title = if (private) "プライベートタブ" else "Shizuku"
        home.addView(label(title, 26f, true).apply { gravity = Gravity.CENTER; setTextColor(on) })
        if (marks.isEmpty()) {
            val note = if (private) "履歴とCookieは残りません" else "ブックマークしたページがここに並びます"
            home.addView(label(note, 14f).apply { gravity = Gravity.CENTER; alpha = 0.7f; setTextColor(on) })
        }
        marks.forEach { m ->
            home.addView(label(m.title.ifEmpty { Core.host(m.url) }, 16f).apply {
                gravity = Gravity.CENTER
                setPadding(dp(24f), dp(12f), dp(24f), dp(12f))
                setOnClickListener { load(m.url) }
            })
        }
    }

    /** 0 is the full bar, 1 the small one; the side buttons melt into it on the way. */
    private fun place(t: Float) {
        val m = dp(12f); val h = dp(50f - 14f * t); val side = dp(50f); val top = topInset + dp(6f)
        fun mix(a: Float, b: Float) = a + (b - a) * t
        val width = root.width.takeIf { it > 0 } ?: resources.displayMetrics.widthPixels
        val start = mix((m * 2 + side).toFloat(), width * 0.27f).toInt()
        val end = mix((m * 3 + side * 2).toFloat(), width * 0.27f).toInt()
        bar.layoutParams = (bar.layoutParams as FrameLayout.LayoutParams).apply {
            height = h; leftMargin = start; rightMargin = end; topMargin = top
        }
        for ((v, edge) in listOf(left to m, right to m, count to m * 2 + side)) {
            v.layoutParams = (v.layoutParams as FrameLayout.LayoutParams).apply {
                this.width = mix(side.toFloat(), h.toFloat()).toInt(); height = h
                if (v == left) leftMargin = mix(edge.toFloat(), start.toFloat()).toInt() else rightMargin = mix(edge.toFloat(), end.toFloat()).toInt()
                topMargin = top
            }
            v.setTextColor(Color.argb((255 * (1 - t).coerceIn(0f, 1f)).toInt(), Color.red(ink), Color.green(ink), Color.blue(ink)))
            v.isEnabled = t < 0.5f
        }
        panel.layoutParams = (panel.layoutParams as FrameLayout.LayoutParams).apply {
            leftMargin = m; rightMargin = m; topMargin = top + h + dp(8f)
        }
    }

    private fun setCompact(on: Boolean) {
        if (compact == on || expressive) return
        compact = on
        val (a, b) = if (on) 0f to 1f else 1f to 0f
        if (calm) return place(b)
        ValueAnimator.ofFloat(a, b).apply {
            val spring = Spring("spring")
            duration = spring.duration
            interpolator = spring
            addUpdateListener { place(it.animatedValue as Float) }
        }.start()
    }

    private fun refresh() {
        shell.url = tab.url
        shell.host = if (tab.url.isEmpty()) "" else Core.host(tab.url)
        shell.private = tab.private
        shell.tabs = tabs.size
        count.text = if (tabs.size > 99) ":D" else "${tabs.size}"
        slide()
        shell.canGoBack = tab.web?.canGoBack() == true
        if (!address.hasFocus()) {
            address.gravity = Gravity.CENTER
            val insecure = if (tab.url.startsWith("http://")) "安全ではありません · " else ""
            address.setText(if (tab.url.isEmpty()) "" else insecure + Core.host(tab.url))
        }
        address.setTextColor(ink)
        left.alpha = if (tab.web?.canGoBack() == true || tabs.size > 1) 1f else 0.7f
        pages.visibility = if (tab.web == null) View.GONE else View.VISIBLE
        if (tab.web == null) paintHome()
    }

    // ---- Tabs ----

    private fun open(url: String, private: Boolean) {
        tabs += Tab(url, "", private)
        select(tabs.lastIndex)
    }

    private fun select(i: Int) {
        closePanel()
        val before = tabs.getOrNull(active)
        active = i
        pages.removeAllViews()
        if (before != null && before !== tab) before.web?.let { if (before.ai || driven(before) || ai.working && before.url.isNotEmpty()) behind(it) else it.onPause() }
        pages.setPadding(0, 0, 0, 0)
        tab.web?.let(backstage::removeView)
        if (tab.web == null && tab.url.isNotEmpty()) load(tab.url) else tab.web?.let { pages.addView(it, full()); it.onResume() }
        address.clearFocus()
        loadBar.visibility = View.GONE
        shell.progress = 1f
        setCompact(false)
        refresh()
    }

    /** [quiet] leaves the page in front alone. */
    private fun close(i: Int, quiet: Boolean = false) {
        val gone = tabs.removeAt(i)
        if (!gone.private && !gone.ai && gone.url.isNotEmpty()) closed += gone.url
        gone.web?.let { pages.removeView(it); backstage.removeView(it); it.destroy() }
        if (gone.profile != null && tabs.none { it.profile == gone.profile }) {
            // Chromium lets go of the profile a moment after its last view.
            root.postDelayed({ runCatching { ProfileStore.getInstance().deleteProfile(gone.profile!!) } }, 500)
        }
        if (tabs.isEmpty()) tabs += Tab("", "", false)
        if (i != active && active < tabs.size + 1 && (gone.ai || quiet)) {
            // The user keeps looking at the same page.
            if (active > i) active--
            return refresh()
        }
        if (active > i || active > tabs.lastIndex) active--
        select(active.coerceAtLeast(0))
    }

    private fun load(url: String) {
        tab.url = url
        val web = tab.web ?: createWeb(tab).also { tab.web = it; pages.removeAllViews(); pages.addView(it, full()) }
        web.loadUrl(url)
        address.clearFocus()
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(root.windowToken, 0)
        web.requestFocus()
        closePanel()
        refresh()
    }

    private fun back() {
        when {
            fullscreen != null -> fullscreen?.second?.onCustomViewHidden()
            shell.sheet != null || panel.visibility == View.VISIBLE -> closePanel()
            address.hasFocus() -> address.clearFocus()
            tab.web?.canGoBack() == true -> tab.web?.goBack()
            tabs.size > 1 && tab.web != null -> close(active)
            else -> moveTaskToBack(true)
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun createWeb(tab: Tab): WebView = WebView(this).apply {
        tab.profile?.let { WebViewCompat.setProfile(this, it) }
        extend(this, tab)
        settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            setSupportMultipleWindows(true)
            // `onCreateWindow` decides.
            javaScriptCanOpenWindowsAutomatically = true
            builtInZoomControls = true
            displayZoomControls = false
            useWideViewPort = true
            loadWithOverviewMode = true
            allowFileAccess = false
            allowContentAccess = false
        }
        setPadding(0, 0, 0, 0)
        setOnScrollChangeListener { v, _, y, _, old ->
            if (v == this@MainActivity.tab.web) slide()
            if (v == this@MainActivity.tab.web && !address.hasFocus()) {
                if (y < dp(8f) || y - old < -dp(4f)) setCompact(false) else if (y - old > dp(4f)) setCompact(true)
            }
        }
        setDownloadListener { url, agent, disposition, type, _ -> download(tab, url, agent, disposition, type) }
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val url = request.url
                if (url.scheme == "http" || url.scheme == "https") return false
                if (driven(tab)) tab.told += "別のアプリへのリンク「${url.toString().take(200)}」→ 開いていません"
                else if (request.hasGesture() && !tab.ai) external(url)
                return true
            }
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                if (request.isForMainFrame) return null
                val page = tab.url
                val site = Uri.parse(page).host ?: ""
                return if (Core.blocks(request.url.toString(), page, kind(request), shield && site !in trusted)) {
                    WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))
                } else null
            }
            override fun doUpdateVisitedHistory(view: WebView, url: String, reload: Boolean) {
                tab.url = url
                if (tab == this@MainActivity.tab) refresh()
            }
            override fun onPageStarted(view: WebView, url: String, icon: Bitmap?) {
                tab.url = url
                tab.loading = true
                tab.error = null
                tab.running.clear()
                if (tab == this@MainActivity.tab) { pages.setPadding(0, 0, 0, 0); setCompact(false); refresh() }
            }
            override fun onPageFinished(view: WebView, url: String) {
                tab.title = view.title ?: ""
                tab.loading = false
                if (shield && (Uri.parse(url).host ?: "") !in trusted) {
                    val css = Core.shieldCss(url)
                    if (css.isNotEmpty()) view.evaluateJavascript(
                        "{const s=new CSSStyleSheet();s.replaceSync(${JSONObject.quote(css)});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}", null)
                }
                if (!tab.private && !tab.ai) Core.visit(url, tab.title)
                if (tab == this@MainActivity.tab) refresh()
            }
            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) { tab.error = error.description.toString(); tab.loading = false }
                if (request.isForMainFrame && !tab.ai && !driven(tab)) toast("ページを開けません: ${error.description}")
            }
            override fun onRenderProcessGone(view: WebView, detail: android.webkit.RenderProcessGoneDetail): Boolean {
                pages.removeView(view)
                backstage.removeView(view)
                view.destroy()
                tab.web = null
                tab.error = "ページの表示が停止しました"
                if (tab.ai) return true
                toast("ページの表示が停止しました")
                refresh()
                return true
            }
        }
        webChromeClient = object : WebChromeClient() {
            override fun onProgressChanged(view: WebView, value: Int) {
                if (tab != this@MainActivity.tab) return
                shell.progress = value / 100f
                if (expressive) return
                loadBar.visibility = if (value < 100) View.VISIBLE else View.GONE
                loadBar.layoutParams = loadBar.layoutParams.apply { width = root.width * value / 100 }
            }
            override fun onReceivedTitle(view: WebView, title: String?) { tab.title = title ?: "" }
            override fun onCreateWindow(view: WebView, dialog: Boolean, gesture: Boolean, result: Message): Boolean {
                // What an AI clicks counts as nobody's finger.
                if (!gesture && !tab.ai && !driven(tab)) return false
                val new = Tab("", "", tab.private, tab.ai)
                new.web = createWeb(new)
                tab.opened += new.id
                if (driven(tab)) new.held = tab.held
                if ((tab.ai || driven(tab)) && tab != this@MainActivity.tab) {
                    tabs.add(new)
                    behind(new.web!!)
                    (result.obj as WebView.WebViewTransport).webView = new.web
                    result.sendToTarget()
                    refresh()
                    return true
                }
                tabs.add(active + 1, new)
                (result.obj as WebView.WebViewTransport).webView = new.web
                result.sendToTarget()
                select(active + 1)
                return true
            }
            override fun onCloseWindow(window: WebView) {
                tabs.indexOfFirst { it.web == window }.takeIf { it >= 0 }?.let(::close)
            }
            override fun onShowCustomView(view: View, callback: CustomViewCallback) {
                fullscreen = view to callback
                view.setBackgroundColor(Color.BLACK)
                addContentView(view, ViewGroup.LayoutParams(-1, -1))
                window.insetsController?.hide(WindowInsets.Type.systemBars())
            }
            override fun onHideCustomView() {
                val (view, _) = fullscreen ?: return
                fullscreen = null
                (view.parent as? ViewGroup)?.removeView(view)
                window.insetsController?.show(WindowInsets.Type.systemBars())
            }
            override fun onJsAlert(view: WebView, url: String?, message: String?, result: JsResult) = question(tab, "お知らせ", message, null, result)
            override fun onJsConfirm(view: WebView, url: String?, message: String?, result: JsResult) = question(tab, "確認", message, null, result)
            override fun onJsPrompt(view: WebView, url: String?, message: String?, value: String?, result: JsPromptResult) = question(tab, "入力の求め", message, value ?: "", result)
            override fun onJsBeforeUnload(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
                val ours = tab.ai || driven(tab)
                if (ours) result.confirm()
                return ours
            }
            override fun onPermissionRequest(request: PermissionRequest) {
                if (tab.ai) return request.deny()
                val names = mapOf(
                    PermissionRequest.RESOURCE_VIDEO_CAPTURE to ("カメラ" to Manifest.permission.CAMERA),
                    PermissionRequest.RESOURCE_AUDIO_CAPTURE to ("マイク" to Manifest.permission.RECORD_AUDIO),
                )
                val wanted = request.resources.filter { it in names }
                if (wanted.isEmpty()) return request.deny()
                val what = wanted.joinToString("、") { names.getValue(it).first }
                if (driven(tab)) return allow(tab, what, wanted.map { names.getValue(it).second }) { if (it) request.grant(wanted.toTypedArray()) else request.deny() }
                ask(request.origin.toString(), what, wanted.map { names.getValue(it).second }) { ok ->
                    if (ok) request.grant(wanted.toTypedArray()) else request.deny()
                }
            }
            override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) {
                if (tab.ai) return callback.invoke(origin, false, false)
                val needed = listOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)
                if (driven(tab)) return allow(tab, "位置情報", needed) { callback.invoke(origin, it, false) }
                ask(origin, "位置情報", needed) { callback.invoke(origin, it, false) }
            }
            override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                if (tab.ai) return false
                chooser?.onReceiveValue(null)
                chooser = callback
                return try {
                    @Suppress("DEPRECATION")
                    startActivityForResult(params.createIntent(), FILES)
                    true
                } catch (_: ActivityNotFoundException) {
                    chooser = null
                    false
                }
            }
        }
    }

    /** Whether an AI is at work in this tab with everything handed over. A little later the page's questions are the user's again. */
    private fun driven(t: Tab) = free && android.os.SystemClock.elapsedRealtime() - t.held < 15_000

    /** Gives an AI's page what Android has given the app; nobody is there to be asked. */
    private fun allow(tab: Tab, what: String, needed: List<String>, done: (Boolean) -> Unit) {
        val ok = needed.any { checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
        tab.told += "許可の求め: $what → ${if (ok) "許可" else "Androidがアプリに許可していないので拒否"}"
        done(ok)
    }

    /** What a page asks by `alert`, `confirm` or `prompt`. [value] is what a prompt starts with. False leaves it to Android. */
    private fun question(tab: Tab, kind: String, message: String?, value: String?, result: JsResult): Boolean {
        val alert = kind == "お知らせ"
        // Nobody looks at the AI's own pages: messages are taken as read, the rest is refused.
        if (tab.ai) { if (alert) result.confirm() else result.cancel(); return true }
        if (!free) return false
        val answer = {
            val yes = alert || tab.agrees != null
            if (!yes) result.cancel() else if (result is JsPromptResult) result.confirm(tab.agrees ?: "") else result.confirm()
            tab.told += "$kind「${message ?: ""}」" + if (alert) "" else if (yes) "→ OK" else "→ キャンセル"
        }
        if (driven(tab)) { answer(); return true }
        // An AI that comes to this tab later can still answer.
        val input = value?.let { EditText(this).apply { setText(it) } }
        fun end() { tab.question = null }
        val shown = AlertDialog.Builder(this).setTitle("${Core.host(tab.url)} からの$kind").setMessage(message).setView(input)
            .setPositiveButton("OK") { _, _ -> end(); if (result is JsPromptResult) result.confirm(input?.text.toString()) else result.confirm() }
            .apply { if (!alert) setNegativeButton("キャンセル") { _, _ -> end(); result.cancel() } }
            .setOnCancelListener { end(); result.cancel() }.show()
        tab.question = { end(); shown.dismiss(); answer() }
        return true
    }

    /** Asks for the site first, then for the app if Android has not granted it yet. */
    private fun ask(origin: String, what: String, needed: List<String>, done: (Boolean) -> Unit) {
        AlertDialog.Builder(this)
            .setTitle("${Core.host(origin).trimEnd('/')} が許可を求めています")
            .setMessage("${what}の使用を許可しますか？")
            .setPositiveButton("許可") { _, _ ->
                val missing = needed.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
                if (missing.isEmpty()) done(true)
                else nextRequest++.let { waiting[it] = done; requestPermissions(missing.toTypedArray(), it) }
            }
            .setNegativeButton("許可しない") { _, _ -> done(false) }
            .setOnCancelListener { done(false) }
            .show()
    }

    override fun onRequestPermissionsResult(code: Int, permissions: Array<String>, results: IntArray) {
        super.onRequestPermissionsResult(code, permissions, results)
        // Approximate location alone is a valid answer.
        val location = permissions.any { it == Manifest.permission.ACCESS_COARSE_LOCATION }
        val granted = results.map { it == PackageManager.PERMISSION_GRANTED }
        waiting.remove(code)?.invoke(granted.isNotEmpty() && if (location) granted.any { it } else granted.all { it })
    }

    @Deprecated("The replacement needs AndroidX Activity")
    override fun onActivityResult(code: Int, result: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(code, result, data)
        if (code == FILES) {
            chooser?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(result, data))
            chooser = null
        }
        val file = data?.data?.takeIf { result == RESULT_OK } ?: return
        if (code != EXTENSION && code != BOOKMARKS) return
        val text = runCatching { contentResolver.openInputStream(file)?.use { it.readBytes().decodeToString() } }.getOrNull()
            ?: return toast("ファイルを読めませんでした")
        if (code == EXTENSION) offer(Core.readExtension(text)) else toast("${Core.importBookmarks(text)}件のブックマークを取り込みました")
    }

    private fun external(url: Uri) {
        AlertDialog.Builder(this)
            .setTitle("別のアプリで開きますか？")
            .setMessage(url.toString().take(200))
            .setPositiveButton("開く") { _, _ ->
                try {
                    startActivity(Intent(Intent.ACTION_VIEW, url).addCategory(Intent.CATEGORY_BROWSABLE))
                } catch (_: ActivityNotFoundException) {
                    toast("開けるアプリがありません")
                }
            }
            .setNegativeButton("キャンセル", null)
            .show()
    }

    private fun download(tab: Tab, url: String, agent: String, disposition: String?, type: String?) {
        if (tab.ai) return
        if (!URLUtil.isNetworkUrl(url)) return toast("この形式はダウンロードできません")
        val name = URLUtil.guessFileName(url, disposition, type)
        val request = DownloadManager.Request(Uri.parse(url))
            .setTitle(name)
            .addRequestHeader("User-Agent", agent)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
        val cookies = if (tab.private) ProfileStore.getInstance().getProfile(tab.profile!!)?.cookieManager else CookieManager.getInstance()
        cookies?.getCookie(url)?.let { request.addRequestHeader("Cookie", it) }
        getSystemService(DownloadManager::class.java).enqueue(request)
        toast("ダウンロードを開始: $name")
    }

    private fun toast(text: String) = Toast.makeText(this, text, Toast.LENGTH_LONG).show()

    // ---- Panels ----

    /** [plain] is running text rather than something to press. */
    class Item(val text: String, val note: String = "", val end: (() -> Unit)? = null, val plain: Boolean = false, val action: () -> Unit)

    private fun showPanel(title: String?, items: List<Item>) {
        aiShown = false
        remoteShown = null
        if (expressive) { shell.sheet = Shell.Sheet(title, items); return }
        panel.removeAllViews()
        if (title != null) {
            panel.addView(label("‹  $title", 17f, true).apply {
                setPadding(dp(20f), dp(14f), dp(20f), dp(8f))
                setOnClickListener { mainPanel() }
            })
        }
        val list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(0, dp(8f), 0, dp(8f)) }
        if (items.isEmpty()) list.addView(label("まだ何もありません", 15f).apply { alpha = 0.6f; setPadding(dp(20f), dp(10f), dp(20f), dp(14f)) })
        for (item in items) {
            if (item.plain) {
                list.addView(label(item.text, 15f).apply { maxLines = Int.MAX_VALUE; ellipsize = null; setTextIsSelectable(true); setPadding(dp(20f), dp(6f), dp(20f), dp(6f)) })
                continue
            }
            val row = LinearLayout(this).apply { gravity = Gravity.CENTER_VERTICAL; setPadding(dp(20f), 0, dp(8f), 0) }
            row.addView(label(item.text, 15f), LinearLayout.LayoutParams(0, dp(46f), 1f))
            if (item.note.isNotEmpty()) {
                row.addView(label(item.note, 12f).apply { alpha = 0.6f; maxWidth = dp(130f); setPadding(dp(8f), 0, dp(12f), 0) })
            }
            item.end?.let { end ->
                row.addView(label("×", 20f).apply {
                    gravity = Gravity.CENTER
                    contentDescription = "閉じる"
                    setOnClickListener { end() }
                }, LinearLayout.LayoutParams(dp(46f), dp(46f)))
            }
            row.setOnClickListener { item.action() }
            list.addView(row)
        }
        // Tall lists scroll inside a panel of limited height.
        list.measure(View.MeasureSpec.makeMeasureSpec(root.width - dp(24f), View.MeasureSpec.EXACTLY), View.MeasureSpec.UNSPECIFIED)
        val limit = minOf(list.measuredHeight, (root.height - bottomInset) * 3 / 5)
        panel.addView(ScrollView(this).apply { addView(list) }, LinearLayout.LayoutParams(-1, limit))
        if (panel.visibility == View.VISIBLE) return
        panel.visibility = View.VISIBLE
        if (calm) return
        panel.post {
            panel.pivotX = panel.width.toFloat(); panel.pivotY = 0f
        }
        // It grows out of the button.
        panel.alpha = 0f; panel.scaleX = 0.18f; panel.scaleY = 0.13f
        val spring = Spring("spring")
        panel.animate().alpha(1f).scaleX(1f).scaleY(1f).setDuration(spring.duration).setInterpolator(spring).start()
    }

    private fun closePanel() {
        aiShown = false
        remoteShown = null
        shell.sheet = null
        panel.animate().cancel()
        panel.alpha = 1f; panel.scaleX = 1f; panel.scaleY = 1f
        panel.visibility = View.GONE
    }

    private fun pageItems(list: List<Core.Page>) =
        list.map { p -> Item(p.title.ifEmpty { p.url }, Core.host(p.url)) { load(p.url) } }

    private fun suggestions(text: String) {
        val items = pageItems(Core.suggest(text)).toMutableList()
        if (text.trim().length > 3) items += Item("AIに頼む: ${text.trim()}") { address.clearFocus(); wish(text.trim()) }
        if (expressive) { shell.suggestions = items; return }
        if (items.isEmpty()) closePanel() else showPanel(null, items)
    }

    private fun mainPanel() {
        val url = tab.url
        val items = mutableListOf(
            Item("新しいタブ") { open("", false) },
            Item("タブ一覧", "${tabs.size}") { tabPanel() },
            Item("AIに頼む") { aiPanel() },
            Item("ブックマーク") { showPanel("ブックマーク", pageItems(Core.bookmarks())) },
            Item("履歴") { historyPanel() },
        )
        if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            items.add(1, Item("プライベートタブ") { open("", true) })
        }
        if (tab.web != null) {
            items += Item("再読み込み") { tab.web?.reload(); closePanel() }
            items += Item("進む") { tab.web?.goForward(); closePanel() }
            items += Item(if (Core.isBookmarked(url)) "ブックマークを外す" else "ブックマークに追加") {
                Core.toggleBookmark(url, tab.label); closePanel()
            }
            items += Item("ページ内を検索") { closePanel(); findInPage() }
            items += Item("共有") {
                closePanel()
                startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url), null))
            }
        }
        for (e in Core.extensions()) if (e.getBoolean("on")) {
            val page = tab.running[e.getString("id")] ?: continue
            val commands = e.getJSONArray("commands")
            for (i in 0 until commands.length()) commands.getJSONObject(i).let { c ->
                items += Item(c.getString("title"), e.getString("name")) { page.postMessage(Core.extensionCommand(c.getString("id"))); closePanel() }
            }
        }
        items += Item("拡張機能") { extensionPanel() }
        items += Item("設定") { settingsPanel() }
        showPanel(null, items)
    }

    private fun tabPanel(): Unit = showPanel("タブ一覧", tabs.mapIndexed { i, t ->
        Item((if (i == active) "● " else "") + t.label, if (t.ai) "AI" else if (t.private) "プライベート" else "", { close(i); tabPanel() }) { select(i) }
    })

    private fun historyPanel() {
        val items = pageItems(Core.history())
        val clear = Item("履歴をすべて消去") { Core.clearHistory(); historyPanel() }
        showPanel("履歴", if (items.isEmpty()) items else listOf(clear) + items)
    }

    private fun settingsPanel() {
        val s = Core.settings()
        fun toggle(name: String, key: String) = Item(name, if (s.getBoolean(key)) "オン" else "オフ") {
            Core.setSettings(s.put(key, !s.getBoolean(key)))
            root.opaque = Core.settings().getBoolean("reduceTransparency")
            settingsPanel()
        }
        val engines = listOf("google" to "Google", "duckduckgo" to "DuckDuckGo", "bing" to "Bing")
        val now = engines.indexOfFirst { it.first == s.getString("engine") }.coerceAtLeast(0)
        showPanel("設定", listOf(
            Item("検索エンジン", engines[now].second) {
                Core.setSettings(s.put("engine", engines[(now + 1) % engines.size].first)); settingsPanel()
            },
            Item("デザイン", if (expressive) "M3 Expressive" else "ガラス") {
                Core.setSettings(s.put("look", if (expressive) "glass" else "expressive"))
                applyLook(); refresh(); settingsPanel()
            },
            if (expressive) Item("色", Shell.COLOURS[shell.colour % Shell.COLOURS.size]) {
                Core.setSettings(s.put("colour", (shell.colour + 1) % Shell.COLOURS.size))
                shell.colour = Core.settings().optInt("colour"); settingsPanel()
            } else toggle("透明度を下げる", "reduceTransparency"),
            toggle("動きを減らす", "reduceMotion"),
            Item("広告と追跡をブロック", if (shield) "オン" else "オフ") {
                Core.setSettings(s.put("shield", if (shield) "off" else "on")); startShield(); settingsPanel()
            },
            Item("このサイトではブロックしない", if (site() in trusted) "オン" else "オフ") {
                val site = site()
                if (site.isEmpty()) return@Item
                Core.setSettings(s.put("trusted", org.json.JSONArray(if (site in trusted) trusted - site else trusted + site)))
                startShield(); tab.web?.reload(); settingsPanel()
            },
            Item("AIの設定") { aiSettings() },
            Item("既定のブラウザにする") { makeDefault() },
            Item("ブックマークを取り込む", "HTML") { pick(BOOKMARKS, "text/html") },
        ))
    }

    private fun findInPage() {
        val web = tab.web ?: return
        val input = EditText(this).apply { isSingleLine = true; hint = "ページ内を検索" }
        val dialog = AlertDialog.Builder(this).setView(input)
            .setPositiveButton("次へ", null).setNeutralButton("前へ", null)
            .setNegativeButton("閉じる", null).setOnDismissListener { web.clearMatches() }.create()
        dialog.window?.setGravity(Gravity.TOP)
        dialog.window?.clearFlags(android.view.WindowManager.LayoutParams.FLAG_DIM_BEHIND)
        dialog.show()
        // Set after show, so that the buttons do not close the dialog.
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener { web.findNext(true) }
        dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener { web.findNext(false) }
        input.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: Editable) { web.findAllAsync(s.toString()) }
        })
    }

    // ---- Shield ----

    private fun site() = Uri.parse(tab.url).host ?: ""

    /** Loads the lists, and fetches those that are missing or old from their publishers. */
    private fun startShield() {
        val s = Core.settings()
        shield = s.optString("shield", "on") == "on"
        trusted = s.optJSONArray("trusted")?.let { a -> (0 until a.length()).map(a::getString).toSet() } ?: emptySet()
        if (!shield) return
        Core.shieldBuild()
        val wanted = Core.shieldWanted()
        if (wanted.isEmpty()) return
        thread {
            val got = wanted.mapNotNull { (file, url) -> runCatching { file to URL(url).readText() }.getOrNull() }
            runOnUiThread {
                got.forEach { (file, text) -> Core.shieldPut(file, text)?.let { android.util.Log.e("Shizuku", "$file: $it") } }
                if (got.isNotEmpty()) Core.shieldBuild()
            }
        }
    }

    /** What filter lists call the kind of a request; Android only lets us guess. */
    private fun kind(request: WebResourceRequest): String {
        val accept = request.requestHeaders["Accept"] ?: ""
        val path = request.url.path ?: ""
        return when {
            accept.startsWith("text/css") || path.endsWith(".css") -> "stylesheet"
            accept.startsWith("image/") || path.substringAfterLast('.') in setOf("png", "jpg", "jpeg", "gif", "webp", "avif", "svg") -> "image"
            accept.startsWith("text/html") -> "sub_frame"
            path.endsWith(".js") || path.endsWith(".mjs") -> "script"
            path.endsWith(".woff2") || path.endsWith(".woff") -> "font"
            else -> "xmlhttprequest"
        }
    }

    // ---- Extensions ----

    /** Puts the extensions that are on into a new page view. */
    private fun extend(web: WebView, tab: Tab) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) || !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
        for (e in Core.extensionScripts()) {
            val id = e.getString("id")
            WebViewCompat.addWebMessageListener(web, e.getString("listener"), setOf("*")) { _, message, _, main, page ->
                if (!main) return@addWebMessageListener
                val out = Core.extensionMessage(id, message.data ?: return@addWebMessageListener)
                if (!out.isNull("reply")) page.postMessage(out.getString("reply"))
                val effect = out.optJSONObject("effect") ?: return@addWebMessageListener
                when (effect.getString("do")) {
                    "hello" -> tab.running[id] = page
                    "openTab" -> open(effect.getString("url"), tab.private)
                    "copy" -> getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("", effect.getString("text")))
                    "notify" -> toast(effect.getString("text"))
                }
            }
            WebViewCompat.addDocumentStartJavaScript(web, e.getString("code"), setOf("*"))
        }
    }

    /** Pages get their extensions when their view is made, so the open ones start afresh. */
    private fun extensionsChanged(problem: String?) {
        problem?.let(::toast)
        freshPages()
        extensionPanel()
    }

    private fun freshPages() {
        // An AI's page stays as it is; it gets them when it is opened anew.
        for (t in tabs) if (!t.ai && !driven(t)) t.web?.let { pages.removeView(it); backstage.removeView(it); it.destroy(); t.web = null }
        if (tab.web == null && tab.url.isNotEmpty()) load(tab.url)
    }

    private fun offer(found: JSONObject) {
        if (found.has("problem")) return toast(found.getString("problem"))
        val grants = found.getJSONArray("grants")
        AlertDialog.Builder(this)
            .setTitle("「${found.getString("name")}」を${if (found.getBoolean("update")) "更新" else "追加"}しますか？")
            .setMessage(found.getString("description") + "\n\n" + (0 until grants.length()).joinToString("\n") { "・" + grants.getString(it) })
            .setPositiveButton("追加") { _, _ -> extensionsChanged(Core.installExtension()) }
            .setNegativeButton("キャンセル", null).show()
    }

    private fun extensionPanel() {
        val items = Core.extensions().map { e ->
            val id = e.getString("id"); val on = e.getBoolean("on")
            Item(e.getString("name"), if (on) "オン" else "オフ", { extensionsChanged(Core.removeExtension(id)) }) { extensionsChanged(Core.setExtension(id, !on)) }
        } + Core.gallery().map { e -> Item("＋ " + e.getString("name"), e.getString("description")) { offer(Core.readGallery(e.getString("id"))) } } +
            Item("ファイルから追加") { pick(EXTENSION, "*/*") }
        showPanel("拡張機能", items)
    }

    private fun pick(code: Int, type: String) {
        closePanel()
        @Suppress("DEPRECATION")
        startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(type), code)
    }

    private fun makeDefault() {
        val roles = getSystemService(RoleManager::class.java)
        if (roles.isRoleHeld(RoleManager.ROLE_BROWSER)) return toast("すでに既定のブラウザです")
        closePanel()
        @Suppress("DEPRECATION")
        startActivityForResult(roles.createRequestRoleIntent(RoleManager.ROLE_BROWSER), DEFAULT)
    }

    // ---- AI ----

    private fun type(title: String, note: String, yes: String, secret: Boolean = false, done: (String) -> Unit) {
        val input = EditText(this)
        if (secret) input.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        AlertDialog.Builder(this).setTitle(title).setMessage(note).setView(input)
            .setPositiveButton(yes) { _, _ -> input.text.toString().trim().takeIf { it.isNotEmpty() }?.let(done) }
            .setNegativeButton("キャンセル", null).show()
        input.requestFocus()
    }

    private fun askKey(then: () -> Unit = {}) = type(
        "Anthropic APIキー", "console.anthropic.com で作ったキーを入れてください。料金はAnthropicから請求されます。キーはこの端末の中で暗号化して保存します", "保存", true,
    ) { ai.key = it; then() }

    private fun wish(text: String) {
        if (ai.key.isEmpty()) return askKey { wish(text) }
        ai.wish(text)?.let(::toast)
        aiPanel()
    }

    private var aiShown = false
    /** What the panel of AIs elsewhere tells right now, if it is open. */
    private var remoteShown: String? = null

    private fun aiPanel() {
        val items = ai.lines.map { Item(if (it.kind == "problem") "⚠ ${it.text}" else if (it.kind == "doing") "› ${it.text}" else it.text, plain = true) {} }.toMutableList()
        if (ai.working) items += Item("■ 止める", "作業中…") { ai.stop() }
        else {
            items += Item(if (items.isEmpty()) "AIに頼む" else "続けて頼む") {
                type("AIに頼む", "してほしいことを書いてください。ログイン済みのサイトを使うときや、購入・送信などの前には確認が出ます", "頼む", done = ::wish)
            }
            if (ai.savable) items += Item("この手順を保存", "次からAIなしで実行") {
                type("手順を保存", "名前を付けてください。入力した文字も一緒に保存されます", "保存") { name -> toast(Core.agentSave(name) ?: "保存しました"); aiPanel() }
            }
            for (name in Core.agentSaved()) items += Item("▶ $name", "保存した手順", { Core.agentForget(name)?.let(::toast); aiPanel() }) { ai.run(name)?.let(::toast); aiPanel() }
            items += Item("AIの設定") { aiSettings() }
        }
        showPanel("AI", items)
        aiShown = true
    }

    private fun aiSettings() {
        val models = Core.agentModels()
        showPanel("AIの設定", listOf(
            Item("モデル", models[ai.model % models.size].second) { ai.model = (ai.model + 1) % models.size; aiSettings() },
            Item("確認なしで全部まかせる", if (free) "オン" else "オフ") { handOver() },
            Item("AIが入力できるログイン", "${ai.logins.size}件") { loginPanel() },
            Item("AIが入力できるカード", if (ai.card.isEmpty()) "未登録" else "登録済み", if (ai.card.isEmpty()) null else ({ ai.card = ""; aiSettings() })) {
                type("AIが入力できるカード", "番号 月/年 セキュリティコード 名義 の順に、空白で区切って入れてください。この端末の中で暗号化して保存し、AIには見せません", "保存", true) {
                    val problem = Core.agentCard(it).optString("problem")
                    if (problem.isEmpty()) ai.card = it else toast(problem)
                    aiSettings()
                }
            },
            Item("Anthropic APIキー", if (ai.key.isEmpty()) "未設定" else "設定済み") { askKey { aiSettings() } },
            Item("APIキーを消す") { ai.key = ""; aiSettings() },
            Item("PCや外のAIとつなぐ") { remotePanel() },
            Item("AIがした操作の記録") {
                val log = runCatching { filesDir.resolve("agent/log.tsv").readLines().takeLast(100).reversed() }.getOrDefault(emptyList())
                showPanel("AIの記録", log.map { Item(it.substringAfter('\t').replace('\t', ' '), plain = true) {} })
            },
        ))
    }

    private fun loginPanel() {
        val all = ai.logins
        showPanel("AIが入力できるログイン", listOf(Item("追加") {
            type("ログインを追加", "サイト ユーザー名 パスワード の順に、空白で区切って入れてください（例: example.com taro 12345）。この端末の中で暗号化して保存し、AIには見せません", "保存", true) {
                val parts = it.trim().split(Regex("\\s+"), 3)
                val site = parts[0].substringAfter("://").substringBefore('/').substringBefore(':').lowercase()
                if (parts.size < 3 || '.' !in site) toast("サイト ユーザー名 パスワード の順に入れてください")
                else ai.logins = ai.logins.filter { l -> l.site != site || l.user != parts[1] } + Ai.Login(site, parts[1], parts[2])
                loginPanel()
            }
        }) + all.map { l -> Item(l.site, l.user, { ai.logins = all - l; loginPanel() }, plain = true) {} })
    }

    // ---- Everything handed over ----

    /** The user's switch; nothing an AI can reach changes it. */
    private var free = false

    private fun handOver() {
        if (free) { free = Core.agentFree(false); return aiSettings() }
        AlertDialog.Builder(this).setTitle("確認なしで全部まかせますか？")
            .setMessage("AIは、あなたのログイン状態で、すべてのタブと設定を、確認なしで操作します。購入・送信・削除も、登録したログインやカードの入力もできます（値はAIに見せません）。悪意のあるページがAIをだますと、それも確認なしで行われます。\n\nいつでもここで戻せます。このあとAndroidが、カメラ・マイク・位置情報・写真を使ってよいか聞きます。AIに使わせないものは「許可しない」でかまいません")
            .setPositiveButton("まかせる") { _, _ ->
                free = Core.agentFree(true)
                aiSettings()
                val photos = if (android.os.Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES else Manifest.permission.READ_EXTERNAL_STORAGE
                val missing = listOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO, Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION, photos)
                    .filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
                if (missing.isNotEmpty()) requestPermissions(missing.toTypedArray(), nextRequest++)
            }
            .setNegativeButton("キャンセル", null).show()
    }

    override fun aiTake(tab: Int): Boolean {
        val t = aiTab(tab)?.takeIf { it.url.isNotEmpty() } ?: return false
        t.held = android.os.SystemClock.elapsedRealtime()
        if (t.web == null) {
            t.loading = true
            t.web = createWeb(t)
            if (t == this.tab) { pages.removeAllViews(); pages.addView(t.web, full()); refresh() }
            t.web?.loadUrl(t.url)
        }
        val web = t.web!!
        if (web.parent == null) { web.onResume(); behind(web) }
        web.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
        return true
    }

    override fun aiDialog(tab: Int, yes: Boolean, text: String) { aiTab(tab)?.agrees = if (yes) text else null }

    override fun aiSettled(what: String) = when (what) {
        "settings" -> {
            val s = Core.settings()
            root.opaque = s.getBoolean("reduceTransparency")
            shell.colour = s.optInt("colour")
            startShield(); applyLook(); refresh()
        }
        "extensions" -> freshPages()
        else -> {}
    }

    private class Kept(val name: String, val type: String, val uri: Uri?)

    /** Files this app has downloaded, newest first, then the photos if the user has let the app see them. */
    private fun files(all: Boolean): List<Kept> {
        val out = mutableListOf<Kept>()
        val downloads = getSystemService(DownloadManager::class.java)
        downloads.query(DownloadManager.Query())?.use { c ->
            while (c.moveToNext()) {
                val done = c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS)) == DownloadManager.STATUS_SUCCESSFUL
                if (!done && !all) continue
                val name = c.getString(c.getColumnIndexOrThrow(DownloadManager.COLUMN_TITLE)) ?: continue
                val id = c.getLong(c.getColumnIndexOrThrow(DownloadManager.COLUMN_ID))
                out += Kept(name + if (done) "" else "（まだ終わっていません）", c.getString(c.getColumnIndexOrThrow(DownloadManager.COLUMN_MEDIA_TYPE)) ?: "application/octet-stream",
                    if (done) downloads.getUriForDownloadedFile(id) else null)
            }
        }
        if (all) return out
        val images = android.provider.MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        runCatching {
            contentResolver.query(images, arrayOf("_id", "_display_name", "mime_type"), null, null, "date_added DESC")?.use { c ->
                while (c.moveToNext() && out.size < 200) out += Kept(c.getString(1) ?: continue, c.getString(2) ?: "image/*", android.content.ContentUris.withAppendedId(images, c.getLong(0)))
            }
        }
        return out
    }

    override fun aiFile(name: String): JSONObject {
        val file = files(false).find { it.name == name && it.uri != null } ?: error("「$name」はありません。browser_control の files で確かめてください")
        val size = contentResolver.openAssetFileDescriptor(file.uri!!, "r")?.use { it.length } ?: error("ファイルを読めません")
        check(size <= 10_000_000) { "10MBより大きいファイルは添付できません" }
        val data = contentResolver.openInputStream(file.uri)?.use { it.readBytes() } ?: error("ファイルを読めません")
        return JSONObject().put("name", file.name).put("type", file.type).put("data", android.util.Base64.encodeToString(data, android.util.Base64.NO_WRAP))
    }

    override fun aiControl(input: JSONObject): Any? {
        val id = input.optInt("tab", -1)
        fun word(key: String) = input.optString(key).trim()
        fun at() = tabs.indexOfFirst { it.id == id }.also { check(it >= 0) { "そのタブはもうありません" } }
        fun lines(all: List<String>) = all.joinToString("\n").ifEmpty { "ありません" }
        when (val what = word("do")) {
            "tabs" -> return lines(tabs.mapIndexed { i, t -> "${t.id} ${t.label} ${t.url}${if (i == active) "（前に出ている）" else ""}${if (t.private) "（プライベート）" else ""}" })
            "show" -> select(at())
            "new_tab" -> { open("", false); return "${tab.id}" }
            "reopen" -> {
                val url = closed.removeLastOrNull() ?: error("閉じたタブはありません")
                open(url, false)
                return "${tab.id}"
            }
            "downloads" -> return lines(files(true).map { it.name })
            "download" -> {
                val t = if (id < 0) tab else tabs[at()]
                check(URLUtil.isNetworkUrl(word("url"))) { "url がありません" }
                download(t, word("url"), t.web?.settings?.userAgentString ?: WebSettings.getDefaultUserAgent(this), null, null)
                return "始めました。downloads で確かめられます"
            }
            "files" -> return lines(files(false).map { it.name }.filter { it.contains(word("find"), true) }.take(100))
            "command" -> return command(word("name"), word("id"), if (id < 0) tab else tabs[at()])
            else -> error("「$what」はできません")
        }
        return null
    }

    private fun command(name: String, id: String, t: Tab): Any? {
        val all = "zoom_in / zoom_out（tab を指定）\nlogins（登録したログインのサイトと名前。パスワードは出ません）\nmake_default（既定のブラウザにする画面を出す）\nshare（共有の画面を出す）\n" +
            "extension_commands（拡張機能のコマンドの一覧）\nextension_command（id に「拡張機能のID/コマンドのID」）"
        val commands = Core.extensions().filter { it.getBoolean("on") && it.getString("id") in t.running }.flatMap { e ->
            val list = e.getJSONArray("commands")
            (0 until list.length()).map { Triple(e.getString("id"), list.getJSONObject(it).getString("id"), list.getJSONObject(it).getString("title")) }
        }
        when (name) {
            "" -> return all
            "zoom_in" -> t.web?.zoomIn()
            "zoom_out" -> t.web?.zoomOut()
            "logins" -> return ai.logins.joinToString("\n") { "${it.site} ${it.user}" }.ifEmpty { "ありません" }
            "make_default" -> makeDefault()
            "share" -> startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, t.url), null))
            "extension_commands" -> return commands.joinToString("\n") { "${it.first}/${it.second} ${it.third}" }.ifEmpty { "このページで使えるものはありません" }
            "extension_command" -> {
                val c = commands.find { "${it.first}/${it.second}" == id } ?: error("そのコマンドはありません")
                t.running.getValue(c.first).postMessage(Core.extensionCommand(c.second))
            }
            else -> error("「$name」という操作はありません。使えるもの:\n$all")
        }
        return null
    }

    // ---- AIs elsewhere ----

    private fun isPairing(text: String) = text.startsWith("shizuku:")
    private fun phoneName() = android.provider.Settings.Global.getString(contentResolver, android.provider.Settings.Global.DEVICE_NAME)?.ifBlank { null } ?: Build.MODEL

    /** Links come and go by themselves. */
    private val watchRemote: Runnable = Runnable {
        val shown = remoteShown ?: return@Runnable
        if (Core.remoteState().toString() != shown) remotePanel() else root.postDelayed(watchAgain, 1000)
    }
    private val watchAgain = Runnable { watchRemote.run() }

    private fun remotePanel() {
        val now = Core.remoteState()
        val relay = now.getJSONObject("relay")
        val computers = now.getJSONArray("computers")
        fun done(problem: String?) { problem?.let(::toast); ai.look(); remotePanel() }
        fun copy(text: String, note: String) {
            val clip = ClipData.newPlainText("", text)
            if (Build.VERSION.SDK_INT >= 33) clip.description.extras = android.os.PersistableBundle().apply { putBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE, true) }
            getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
            toast(note)
        }
        val items = mutableListOf(
            Item("PCのAIから、このスマホのShizukuを操作できます（同じWi-Fi）。PCの「スマホを追加」に出るQRコードを読み取ってください", plain = true) {},
            Item("QRコードを読み取る") { scan() },
        )
        for (i in 0 until computers.length()) computers.getJSONObject(i).let { c ->
            val id = c.getString("id")
            items += Item(c.getString("name"), c.getString("state"), { done(Core.remoteForget(id)) }) { if (c.getBoolean("on")) done(Core.remoteSet(id, false)) else alert { done(Core.remoteSet(id, true)) } }
        }
        items += Item("外のClaudeアプリからも操作できます。自分のCloudflareに中継を作って使います。同じスマホのClaudeアプリからでも使えます", plain = true) {}
        val url = relay.getString("url")
        if (url.isNotEmpty()) items += Item("外からの操作", relay.getString("state")) { val on = !relay.getBoolean("on"); if (on) alert { done(Core.relayOn(true)) } else done(Core.relayOn(false)) }
        items += Item("① 中継の鍵をコピー") { Core.relayKey().fold({ copy(it, "コピーしました。中継の DEVICE_KEY に貼り付けてください") }, { toast(it.message ?: "") }) }
        items += Item("② 自分の中継を作る", "Cloudflare") { closePanel(); open(DEPLOY, false) }
        items += Item("③ 中継のアドレスを入れる", url.removePrefix("https://")) {
            type("中継のアドレス", "作った中継のアドレスを入れてください\n例: https://shizuku-relay.○○.workers.dev\n\nアプリを入れ直したときは、アドレスのあとに空白を入れて、前にコピーした鍵も貼ると元に戻ります", "つなぐ") { alert { done(Core.relayAt(it)) } }
        }
        if (url.isNotEmpty()) {
            items += Item("④ ログイン番号を出す") {
                Core.relayLogin().fold({ code ->
                    AlertDialog.Builder(this).setTitle("${code.take(4)} ${code.drop(4)}")
                        .setMessage("Claudeのアプリで中継に接続すると出るページに、この番号を入れてください。10分間、1回だけ使えます。自分で始めた接続でなければ、入れないでください")
                        .setPositiveButton("番号をコピー") { _, _ -> copy(code, "コピーしました") }.setNegativeButton("閉じる", null).show()
                }, { toast(it.message ?: "") })
            }
            items += Item("Claudeに入れるアドレスをコピー") { copy("$url/mcp", "コピーしました。Claudeの「カスタムコネクタを追加」に貼り付けてください") }
            items += Item("つないだAIをすべて取り消す") { done(Core.relayRevoke()) }
            items += Item("中継の設定を消す") { done(Core.relayAt("")) }
        }
        showPanel("PCや外のAIとつなぐ", items)
        remoteShown = now.toString()
        root.removeCallbacks(watchRemote)
        root.removeCallbacks(watchAgain)
        root.postDelayed(watchRemote, 1000)
    }

    /** Notifications tell the user that the app is listening, and when a question waits. */
    private fun alert(then: () -> Unit) {
        val wanted = Manifest.permission.POST_NOTIFICATIONS
        if (Build.VERSION.SDK_INT < 33 || checkSelfPermission(wanted) == PackageManager.PERMISSION_GRANTED) return then()
        nextRequest++.let { waiting[it] = { yes -> if (!yes) toast("通知がオフなので、確認が必要なときに気づけません"); then() }; requestPermissions(arrayOf(wanted), it) }
    }

    private fun scan() {
        val byHand = { type("PCとつなぐ", "QRコードを読み取れないときは、コードの文字（shizuku:// で始まる）を貼り付けてください", "つなぐ", done = ::pair) }
        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(this, options).startScan()
            .addOnSuccessListener { it.rawValue?.let(::pair) }
            .addOnFailureListener { byHand() }
    }

    /** Never without asking: any page or picture can hold such a text. */
    private fun pair(text: String) {
        val offer = Core.remoteRead(text)
        offer.optString("problem").ifEmpty { null }?.let { return toast(it) }
        AlertDialog.Builder(this).setTitle("PC「${offer.getString("name")}」とつなぎますか？")
            .setMessage("このPCのAIが、このスマホのShizukuでページを開いて操作できるようになります。ログイン済みのサイトを使うときや、購入・送信などの前には、この画面で確認が出ます。\n\n自分のPCに出したQRコードでなければ、つながないでください。")
            .setPositiveButton("つなぐ") { _, _ -> alert { Core.remoteAccept(text)?.let(::toast); ai.look(); remotePanel() } }
            .setNegativeButton("キャンセル", null).show()
    }

    override fun aiRemote(on: Boolean) {
        remote = on
        Stay.set(this, on)?.let(::toast)
    }

    /** An AI may be at work, also while another app is in front. */
    private val awake get() = ai.working || remote
    private var remote = false

    /** Puts a page behind the one in front. Android neither lays out nor shows what a hidden window gets, so that is done here. */
    private fun behind(web: WebView) {
        backstage.addView(web, full())
        if (inFront || !awake) return
        val exactly = { size: Int -> View.MeasureSpec.makeMeasureSpec(size, View.MeasureSpec.EXACTLY) }
        web.measure(exactly(backstage.width), exactly(backstage.height))
        web.layout(0, 0, backstage.width, backstage.height)
        web.dispatchWindowVisibilityChanged(View.VISIBLE)
    }

    private fun aiTab(id: Int) = tabs.find { it.id == id }

    override fun aiOpen(url: String, own: Boolean, private: Boolean): Int? {
        if (tabs.size > 40 || (!own || private) && !WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) return null
        // Handed over, it is a tab like any other.
        val new = if (free) Tab(url, "", private) else Tab(url, "", !own, true)
        new.held = android.os.SystemClock.elapsedRealtime()
        new.web = createWeb(new)
        // Behind other apps the page has to go on.
        new.web?.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
        new.loading = true
        tabs += new
        behind(new.web!!)
        new.web?.loadUrl(url)
        refresh()
        return new.id
    }

    override fun aiCurrent() = tab.takeIf { (free || !it.ai && !it.private) && it.web != null && it.url.startsWith("http") }
        ?.let { JSONObject().put("tab", it.id).put("url", it.web?.url ?: it.url) }

    override fun aiLook(tab: Int): JSONObject? {
        val t = aiTab(tab) ?: return null
        t.held = android.os.SystemClock.elapsedRealtime()
        t.question?.invoke()
        val told = org.json.JSONArray(t.told.toList())
        t.told.clear()
        val url = t.web?.url ?: ""
        return JSONObject().put("url", url).put("loading", t.loading).put("error", t.error ?: JSONObject.NULL)
            .put("blank", url.isEmpty() || url == "about:blank").put("busy", 0).put("dialogs", told).put("opened", org.json.JSONArray(t.opened.toList()))
            .also { t.opened.clear() }
    }

    override fun aiGo(tab: Int, url: String): Boolean {
        val t = aiTab(tab) ?: return false
        t.loading = true
        t.error = null
        t.web?.loadUrl(url) ?: return false
        return true
    }

    override fun aiClose(tab: Int): Boolean {
        val i = tabs.indexOfFirst { it.id == tab }
        if (i >= 0) close(i, true)
        return i >= 0
    }

    override fun aiWeb(tab: Int) = aiTab(tab)?.web

    override fun aiAsk(title: String, text: String, done: (Boolean) -> Unit) {
        if (isFinishing) return done(false)
        if (!inFront) Stay.call(this, title)
        AlertDialog.Builder(this).setTitle(title).setMessage(text)
            .setPositiveButton("許可") { _, _ -> done(true) }
            .setNegativeButton("許可しない") { _, _ -> done(false) }
            .setOnCancelListener { done(false) }.show()
    }

    override fun aiChanged() {
        val open = shell.sheet != null || panel.visibility == View.VISIBLE
        if (aiShown && open) aiPanel() else if (!ai.working) toast("AIの作業が終わりました")
    }

    override fun onDestroy() {
        ai.end()
        Stay.set(this, false)
        super.onDestroy()
    }

    private companion object {
        const val DEPLOY = "https://deploy.workers.cloudflare.com/?url=https://github.com/chi20253032/browser/tree/claude/wizardly-allen-7c0nlc/relay"
        const val PRIVATE = "private"
        const val AI = "ai"
        const val FILES = 1
        const val EXTENSION = 2
        const val BOOKMARKS = 3
        const val DEFAULT = 4
    }
}
