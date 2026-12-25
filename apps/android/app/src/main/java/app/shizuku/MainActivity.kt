package app.shizuku

import android.Manifest
import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.app.AlertDialog
import android.app.DownloadManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.os.Environment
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
import android.view.animation.OvershootInterpolator
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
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
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

class MainActivity : ComponentActivity() {
    private class Tab(var url: String, var title: String, val private: Boolean) {
        var web: WebView? = null
        val label get() = title.ifEmpty { if (url.isEmpty()) if (private) "プライベートタブ" else "新しいタブ" else Core.host(url) }
    }

    private val tabs = mutableListOf<Tab>()
    private var active = 0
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
            runCatching { ProfileStore.getInstance().deleteProfile(PRIVATE) }
        }
        window.setDecorFitsSystemWindows(false)
        build()
        setContentView(root)
        root.opaque = Core.settings().getBoolean("reduceTransparency")
        applyLook()

        val (saved, index) = Core.tabs()
        saved.forEach { tabs += Tab(it.url, it.title, false) }
        val link = intent?.data?.toString()
        if (link != null || tabs.isEmpty()) tabs += Tab(link ?: "", "", false)
        select(if (link != null) tabs.lastIndex else index.coerceIn(0, tabs.lastIndex))
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = back()
        })
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.data?.toString()?.let { open(it, false) }
    }

    override fun onPause() {
        super.onPause()
        save()
        CookieManager.getInstance().flush()
    }

    private fun save() {
        val keep = tabs.filter { !it.private && it.url.isNotEmpty() }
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
                MotionEvent.ACTION_DOWN -> 1.08f
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> 1f
                else -> null
            }
            if (to != null && !calm) {
                v.animate().scaleX(to).scaleY(to).setDuration(260).setInterpolator(OvershootInterpolator(2.5f)).start()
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
        right = label("⋯", 24f).apply { gravity = Gravity.CENTER; contentDescription = "メニュー" }
        panel = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; visibility = View.GONE }
        loadBar = View(this).apply { setBackgroundColor(Color.rgb(41, 122, 245)); visibility = View.GONE }

        val h = dp(50f)
        root.addView(bar, FrameLayout.LayoutParams(-1, h, Gravity.BOTTOM))
        root.addView(left, FrameLayout.LayoutParams(h, h, Gravity.BOTTOM or Gravity.START))
        root.addView(right, FrameLayout.LayoutParams(h, h, Gravity.BOTTOM or Gravity.END))
        root.addView(panel, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
        root.addView(loadBar, FrameLayout.LayoutParams(0, dp(2.5f), Gravity.TOP))
        val frost = Core.tokens.getDouble("frostBar").toFloat()
        listOf(bar, left, right).forEach { root.glass(it, 25f, frost) }
        root.glass(panel, Core.tokens.getDouble("panelRadius").toFloat(), Core.tokens.getDouble("frostPanel").toFloat())

        press(left) { back() }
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
        listOf(bar, left, right).forEach { it.visibility = if (expressive) View.GONE else View.VISIBLE }
        material.visibility = if (expressive) View.VISIBLE else View.GONE
        loadBar.visibility = View.GONE
        inset()
        paintHome()
    }

    private fun inset() {
        val top = if (expressive) dp(Shell.TOOLBAR) else 0
        content.setPadding(content.paddingLeft, topInset + top, content.paddingRight, keyboard)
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
        val m = dp(12f); val h = dp(50f - 14f * t); val side = dp(50f)
        fun mix(a: Float, b: Float) = a + (b - a) * t
        val width = root.width.takeIf { it > 0 } ?: resources.displayMetrics.widthPixels
        val gap = mix((m * 2 + side).toFloat(), width * 0.27f).toInt()
        bar.layoutParams = (bar.layoutParams as FrameLayout.LayoutParams).apply {
            height = h; leftMargin = gap; rightMargin = gap; bottomMargin = bottomInset + m
        }
        for ((v, start) in listOf(left to true, right to false)) {
            v.layoutParams = (v.layoutParams as FrameLayout.LayoutParams).apply {
                this.width = mix(side.toFloat(), h.toFloat()).toInt(); height = h
                val x = mix(m.toFloat(), gap.toFloat()).toInt()
                if (start) leftMargin = x else rightMargin = x
                bottomMargin = bottomInset + m
            }
            (v as TextView).setTextColor(Color.argb((255 * (1 - t).coerceIn(0f, 1f)).toInt(), Color.red(ink), Color.green(ink), Color.blue(ink)))
            v.isEnabled = t < 0.5f
        }
        panel.layoutParams = (panel.layoutParams as FrameLayout.LayoutParams).apply {
            leftMargin = m; rightMargin = m; bottomMargin = bottomInset + m * 2 + h
        }
    }

    private fun setCompact(on: Boolean) {
        if (compact == on || expressive) return
        compact = on
        val (a, b) = if (on) 0f to 1f else 1f to 0f
        if (calm) return place(b)
        ValueAnimator.ofFloat(a, b).apply {
            duration = 380
            interpolator = OvershootInterpolator(1.1f)
            addUpdateListener { place(it.animatedValue as Float) }
        }.start()
    }

    private fun refresh() {
        shell.url = tab.url
        shell.host = if (tab.url.isEmpty()) "" else Core.host(tab.url)
        shell.private = tab.private
        shell.tabs = tabs.size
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
        tabs.getOrNull(active)?.web?.onPause()
        active = i
        pages.removeAllViews()
        if (tab.web == null && tab.url.isNotEmpty()) load(tab.url) else tab.web?.let { pages.addView(it, full()); it.onResume() }
        address.clearFocus()
        loadBar.visibility = View.GONE
        shell.progress = 1f
        setCompact(false)
        refresh()
    }

    private fun close(i: Int) {
        val gone = tabs.removeAt(i)
        gone.web?.let { pages.removeView(it); it.destroy() }
        if (gone.private && tabs.none { it.private }) {
            // Chromium lets go of the profile a moment after its last view.
            root.postDelayed({ runCatching { ProfileStore.getInstance().deleteProfile(PRIVATE) } }, 500)
        }
        if (tabs.isEmpty()) tabs += Tab("", "", false)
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
        if (tab.private) WebViewCompat.setProfile(this, PRIVATE)
        settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            setSupportMultipleWindows(true)
            builtInZoomControls = true
            displayZoomControls = false
            useWideViewPort = true
            loadWithOverviewMode = true
            allowFileAccess = false
            allowContentAccess = false
        }
        setPadding(0, 0, 0, 0)
        setOnScrollChangeListener { v, _, y, _, old ->
            if (v == this@MainActivity.tab.web && !address.hasFocus()) {
                if (y < dp(8f) || y - old < -dp(4f)) setCompact(false) else if (y - old > dp(4f)) setCompact(true)
            }
        }
        setDownloadListener { url, agent, disposition, type, _ -> download(tab, url, agent, disposition, type) }
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val url = request.url
                if (url.scheme == "http" || url.scheme == "https") return false
                if (request.hasGesture()) external(url)
                return true
            }
            override fun doUpdateVisitedHistory(view: WebView, url: String, reload: Boolean) {
                tab.url = url
                if (tab == this@MainActivity.tab) refresh()
            }
            override fun onPageStarted(view: WebView, url: String, icon: Bitmap?) {
                tab.url = url
                if (tab == this@MainActivity.tab) { setCompact(false); refresh() }
            }
            override fun onPageFinished(view: WebView, url: String) {
                tab.title = view.title ?: ""
                if (!tab.private) Core.visit(url, tab.title)
                if (tab == this@MainActivity.tab) refresh()
            }
            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) toast("ページを開けません: ${error.description}")
            }
            override fun onRenderProcessGone(view: WebView, detail: android.webkit.RenderProcessGoneDetail): Boolean {
                pages.removeView(view)
                view.destroy()
                tab.web = null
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
                if (!gesture) return false
                val new = Tab("", "", tab.private)
                new.web = createWeb(new)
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
            override fun onPermissionRequest(request: PermissionRequest) {
                val names = mapOf(
                    PermissionRequest.RESOURCE_VIDEO_CAPTURE to ("カメラ" to Manifest.permission.CAMERA),
                    PermissionRequest.RESOURCE_AUDIO_CAPTURE to ("マイク" to Manifest.permission.RECORD_AUDIO),
                )
                val wanted = request.resources.filter { it in names }
                if (wanted.isEmpty()) return request.deny()
                val what = wanted.joinToString("、") { names.getValue(it).first }
                ask(request.origin.toString(), what, wanted.map { names.getValue(it).second }) { ok ->
                    if (ok) request.grant(wanted.toTypedArray()) else request.deny()
                }
            }
            override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) {
                val needed = listOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)
                ask(origin, "位置情報", needed) { callback.invoke(origin, it, false) }
            }
            override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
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

    override fun onRequestPermissionsResult(code: Int, permissions: Array<out String>, results: IntArray) {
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
        if (!URLUtil.isNetworkUrl(url)) return toast("この形式はダウンロードできません")
        val name = URLUtil.guessFileName(url, disposition, type)
        val request = DownloadManager.Request(Uri.parse(url))
            .setTitle(name)
            .addRequestHeader("User-Agent", agent)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
        val cookies = if (tab.private) ProfileStore.getInstance().getProfile(PRIVATE)?.cookieManager else CookieManager.getInstance()
        cookies?.getCookie(url)?.let { request.addRequestHeader("Cookie", it) }
        getSystemService(DownloadManager::class.java).enqueue(request)
        toast("ダウンロードを開始: $name")
    }

    private fun toast(text: String) = Toast.makeText(this, text, Toast.LENGTH_LONG).show()

    // ---- Panels ----

    class Item(val text: String, val note: String = "", val end: (() -> Unit)? = null, val action: () -> Unit)

    private fun showPanel(title: String?, items: List<Item>) {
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
        // Tall lists scroll inside a panel of at most half the screen.
        val limit = minOf(items.size.coerceAtLeast(1) * dp(46f) + dp(16f), (root.height - bottomInset) / 2)
        panel.addView(ScrollView(this).apply { addView(list) }, LinearLayout.LayoutParams(-1, limit))
        if (panel.visibility == View.VISIBLE) return
        panel.visibility = View.VISIBLE
        if (calm) return
        panel.post {
            panel.pivotX = panel.width.toFloat(); panel.pivotY = panel.height.toFloat()
        }
        panel.alpha = 0f; panel.scaleX = 0.6f; panel.scaleY = 0.6f
        panel.animate().alpha(1f).scaleX(1f).scaleY(1f).setDuration(340).setInterpolator(OvershootInterpolator(1.2f)).start()
    }

    private fun closePanel() {
        shell.sheet = null
        panel.animate().cancel()
        panel.alpha = 1f; panel.scaleX = 1f; panel.scaleY = 1f
        panel.visibility = View.GONE
    }

    private fun pageItems(list: List<Core.Page>) =
        list.map { p -> Item(p.title.ifEmpty { p.url }, Core.host(p.url)) { load(p.url) } }

    private fun suggestions(text: String) {
        val items = pageItems(Core.suggest(text))
        if (expressive) { shell.suggestions = items; return }
        if (items.isEmpty()) closePanel() else showPanel(null, items)
    }

    private fun mainPanel() {
        val url = tab.url
        val items = mutableListOf(
            Item("新しいタブ") { open("", false) },
            Item("タブ一覧", "${tabs.size}") { tabPanel() },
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
        items += Item("設定") { settingsPanel() }
        showPanel(null, items)
    }

    private fun tabPanel(): Unit = showPanel("タブ一覧", tabs.mapIndexed { i, t ->
        Item((if (i == active) "● " else "") + t.label, if (t.private) "プライベート" else "", { close(i); tabPanel() }) { select(i) }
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

    private companion object {
        const val PRIVATE = "private"
        const val FILES = 1
    }
}
