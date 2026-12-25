@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)

package app.shizuku

import android.os.Build
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.expressiveLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONArray
import org.json.JSONObject

/** What the Material controls show, and what they ask the activity to do. */
class Shell {
    class Sheet(val title: String?, val items: List<MainActivity.Item>)

    var on by mutableStateOf(false)
    var colour by mutableIntStateOf(0)
    var url by mutableStateOf("")
    var host by mutableStateOf("")
    var private by mutableStateOf(false)
    var tabs by mutableIntStateOf(1)
    var canGoBack by mutableStateOf(false)
    var progress by mutableFloatStateOf(1f)
    var sheet by mutableStateOf<Sheet?>(null)
    var suggestions by mutableStateOf(emptyList<MainActivity.Item>())

    var back: () -> Unit = {}
    var go: (String) -> Unit = {}
    var typed: (String) -> Unit = {}
    var menu: () -> Unit = {}
    var showTabs: () -> Unit = {}
    var newTab: () -> Unit = {}
    var reload: () -> Unit = {}
    var dismissed: () -> Unit = {}

    companion object {
        const val TOOLBAR = 64f
        val COLOURS = listOf("壁紙に合わせる", "ブルー", "バイオレット", "ピンク", "オレンジ", "グリーン", "ティール")
    }
}

/** The colours of the wallpaper where Android offers them, otherwise those of the other Shizuku apps. */
@Composable
private fun scheme(colour: Int, private: Boolean): ColorScheme {
    val dark = isSystemInDarkTheme() || private
    val context = LocalContext.current
    if (colour % Shell.COLOURS.size == 0 && Build.VERSION.SDK_INT >= 31) {
        return if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
    }
    return remember(colour, dark) {
        val t: JSONObject = Core.theme((colour % Shell.COLOURS.size - 1).coerceAtLeast(0), dark)
        fun of(name: String): Color {
            val c: JSONArray = t.getJSONArray(name)
            return Color(c.getDouble(0).toFloat(), c.getDouble(1).toFloat(), c.getDouble(2).toFloat())
        }
        (if (dark) darkColorScheme() else expressiveLightColorScheme()).copy(
            primary = of("primary"), onPrimary = of("onPrimary"),
            primaryContainer = of("primaryContainer"), onPrimaryContainer = of("onPrimaryContainer"),
            secondaryContainer = of("primaryContainer"), onSecondaryContainer = of("onPrimaryContainer"),
            tertiaryContainer = of("tertiaryContainer"), onTertiaryContainer = of("onSurface"),
            surface = of("surface"), onSurface = of("onSurface"), onSurfaceVariant = of("onSurface"),
            surfaceContainerLow = of("surface"), surfaceContainer = of("surfaceContainer"),
            surfaceContainerHigh = of("surfaceHigh"), surfaceContainerHighest = of("surfaceHigh"),
        )
    }
}

@Composable
fun ExpressiveChrome(shell: Shell) {
    if (!shell.on) return
    MaterialExpressiveTheme(colorScheme = scheme(shell.colour, shell.private), motionScheme = MotionScheme.expressive()) {
        Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
            Column(Modifier.statusBarsPadding()) {
                Toolbar(shell)
                if (shell.suggestions.isNotEmpty()) Rows(shell.suggestions, Modifier.padding(horizontal = 12.dp)) { shell.suggestions = emptyList() }
            }
        }
        shell.sheet?.let { sheet ->
            ModalBottomSheet(onDismissRequest = shell.dismissed) {
                sheet.title?.let {
                    Text(it, Modifier.padding(start = 24.dp, bottom = 12.dp), style = MaterialTheme.typography.headlineSmallEmphasized)
                }
                Rows(sheet.items, Modifier.padding(horizontal = 16.dp).padding(bottom = 24.dp)) {}
            }
        }
    }
}

@Composable
private fun Toolbar(shell: Shell) {
    var field by remember { mutableStateOf(TextFieldValue()) }
    var editing by remember { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    Box {
        Row(
            Modifier.fillMaxWidth().height(Shell.TOOLBAR.dp).padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            AnimatedVisibility(!editing && shell.canGoBack) {
                IconButton(onClick = shell.back, shapes = IconButtonDefaults.shapes()) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, "戻る")
                }
            }
            Surface(Modifier.weight(1f).height(48.dp), shape = CircleShape, color = MaterialTheme.colorScheme.surface) {
                Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                    val insecure = !editing && shell.url.startsWith("http://")
                    val icon = when {
                        editing || shell.url.isEmpty() -> Icons.Filled.Search
                        insecure -> Icons.Filled.Warning
                        else -> Icons.Filled.Lock
                    }
                    Icon(icon, if (insecure) "安全ではありません" else null, Modifier.size(18.dp))
                    Box(Modifier.weight(1f).padding(start = 10.dp), contentAlignment = Alignment.CenterStart) {
                        val style = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface)
                        if (!editing || field.text.isEmpty()) {
                            Text(
                                if (editing || shell.url.isEmpty()) "検索またはアドレスを入力" else shell.host,
                                style = style, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
                        }
                        BasicTextField(
                            field,
                            {
                                val changed = it.text != field.text
                                field = it
                                if (changed && editing) shell.typed(it.text)
                            },
                            Modifier.fillMaxWidth().onFocusChanged {
                                if (it.isFocused == editing) return@onFocusChanged
                                editing = it.isFocused
                                field = if (editing) TextFieldValue(shell.url, TextRange(0, shell.url.length)) else TextFieldValue()
                                shell.suggestions = emptyList()
                            },
                            singleLine = true, textStyle = style, cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
                            keyboardActions = KeyboardActions(onGo = {
                                val text = field.text
                                focus.clearFocus()
                                shell.go(text)
                            }),
                        )
                    }
                    if (editing) {
                        IconButton({ focus.clearFocus() }) { Icon(Icons.Filled.Close, "入力をやめる") }
                    } else if (shell.url.isNotEmpty()) {
                        IconButton(shell.reload) {
                            if (shell.progress < 1f) Icon(Icons.Filled.Close, "中止") else Icon(Icons.Filled.Refresh, "再読み込み")
                        }
                    }
                }
            }
            AnimatedVisibility(!editing) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = shell.newTab, shapes = IconButtonDefaults.shapes()) { Icon(Icons.Filled.Add, "新しいタブ") }
                    IconButton(onClick = shell.showTabs, shapes = IconButtonDefaults.shapes()) {
                        Surface(shape = RoundedCornerShape(7.dp), color = Color.Transparent,
                            border = BorderStroke(2.dp, MaterialTheme.colorScheme.onSurface), modifier = Modifier.size(24.dp)) {
                            Box(contentAlignment = Alignment.Center) {
                                Text(if (shell.tabs > 99) ":D" else "${shell.tabs}", style = MaterialTheme.typography.labelSmallEmphasized)
                            }
                        }
                    }
                    FilledTonalIconButton(onClick = shell.menu, shapes = IconButtonDefaults.shapes()) { Icon(Icons.Filled.MoreVert, "メニュー") }
                }
            }
        }
        if (shell.progress < 1f) {
            LinearWavyProgressIndicator({ shell.progress }, Modifier.fillMaxWidth().align(Alignment.BottomCenter))
        }
    }
}

@Composable
private fun Rows(items: List<MainActivity.Item>, modifier: Modifier, chosen: () -> Unit) {
    LazyColumn(modifier, verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap)) {
        if (items.isEmpty()) item { Text("まだ何もありません", Modifier.padding(12.dp)) }
        itemsIndexed(items) { i, item ->
            if (item.plain) {
                Text(item.text, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.bodyLarge)
                return@itemsIndexed
            }
            SegmentedListItem(
                onClick = { chosen(); item.action() },
                shapes = ListItemDefaults.segmentedShapes(index = i, count = items.size),
                supportingContent = item.note.takeIf { it.isNotEmpty() }?.let { { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) } },
                trailingContent = item.end?.let { end -> { IconButton(end) { Icon(Icons.Filled.Close, "閉じる") } } },
            ) { Text(item.text, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        }
    }
}
