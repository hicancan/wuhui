package top.hicancan.wuhui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.*
import androidx.core.net.toUri
import dev.linen.ui.*
import kotlinx.coroutines.*

class MainActivity : ComponentActivity() {
    val table: Table by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { Wuhui(table) }
    }
}

@Composable
fun words(k: String, vararg args: Pair<String, Any>) = LocalSkin.current.d.text(k, *args)

@Composable
fun Title(x: String, large: Boolean = false) {
    Text(
        x,
        Modifier.semantics { heading() },
        style =
            if (large) MaterialTheme.typography.titleLarge
            else MaterialTheme.typography.titleMedium,
    )
}

@Composable
fun Caption(x: String) {
    Text(x, color = Ink.muted, style = MaterialTheme.typography.labelMedium)
}

@Composable
fun Glyph(k: String, color: Color, modifier: Modifier = Modifier) {
    val d = LocalSkin.current.d
    val path = remember(k) { PathParser().parsePathString(d.str("glyph." + k)).toPath() }
    Canvas(modifier.size(22.dp)) {
        withTransform({
            scale(size.width / 24f, size.height / 24f, androidx.compose.ui.geometry.Offset.Zero)
        }) {
            drawPath(
                path,
                color,
                style = Stroke(1.6f, cap = StrokeCap.Round, join = StrokeJoin.Round),
            )
        }
    }
}

@Composable
private fun Wordmark() {
    val s = LocalSkin.current
    val mark = s.d.wordmark
    val path = remember(mark) { PathParser().parsePathString(mark.getString("d")).toPath() }
    val frame = remember(mark) { mark.getString("viewBox").split(' ').map { it.toFloat() } }
    Canvas(Modifier.size(34.dp, 24.dp), contentDescription = s.d.product.getString("name")) {
        val factor = minOf(size.width / frame[2], size.height / frame[3])
        withTransform({ scale(factor, factor, androidx.compose.ui.geometry.Offset.Zero) }) {
            drawPath(path, s.c("ink"))
        }
    }
}

@Composable
fun Wuhui(t: Table) {
    val dark =
        when (t.theme) {
            "dark" -> true
            "light" -> false
            else -> isSystemInDarkTheme()
        }
    val window = requireNotNull(LocalActivity.current).window
    SideEffect {
        val bars = androidx.core.view.WindowCompat.getInsetsController(window, window.decorView)
        bars.isAppearanceLightStatusBars = !dark
        bars.isAppearanceLightNavigationBars = !dark
    }
    val s = remember(t, dark) { Skin(t.design, dark) }
    val pal = if (dark) DarkColors else LightColors
    CompositionLocalProvider(LocalSkin provides s) {
        LinenTheme(
            colors =
                pal.copy(
                    primary = s.c("brand"),
                    onPrimary = s.c("onBrand"),
                    background = s.c("paper"),
                    onBackground = s.c("ink"),
                    surface = s.c("paper"),
                    onSurface = s.c("ink"),
                    surfaceContainer = s.c("surface"),
                    surfaceContainerLow = s.c("surface"),
                    surfaceContainerHigh = s.c("surfaceRaised"),
                    primaryContainer = s.c("brandContainer"),
                    secondaryContainer = s.c("surfaceSunken"),
                    onSecondaryContainer = s.c("ink"),
                    onPrimaryContainer = s.c("onBrandContainer"),
                    surfaceTint = s.c("brand"),
                    surfaceDim = s.c("surfaceSunken"),
                    surfaceContainerHighest = s.c("surfaceSunken"),
                    onSurfaceVariant = s.c("muted"),
                    outline = s.c("faint"),
                    outlineVariant = s.c("line"),
                )
        ) {
            Surface(Modifier.fillMaxSize()) {
                BoxWithConstraints(Modifier.safeDrawingPadding().fillMaxSize()) {
                    val wide =
                        maxWidth >= Linen.Layout.compact.dp &&
                            (maxWidth > maxHeight || maxWidth >= Linen.Layout.wide.dp)
                    val panel =
                        if (wide) Linen.Layout.content.dp
                        else s.d.num("size.boardMax").dp + 2 * s.gap("l")
                    Column(
                        Modifier.fillMaxHeight().widthIn(max = panel).align(Alignment.TopCenter)
                    ) {
                        Row(
                            Modifier.fillMaxWidth()
                                .heightIn(min = Linen.Size.target.dp)
                                .bottomHairline(Ink.line)
                                .padding(horizontal = s.gap("l")),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(s.gap("s")),
                        ) {
                            Wordmark()
                            Caption(s.d.product.getString("latin"))
                            if (wide) {
                                Spacer(Modifier.width(s.gap("m")))
                                Navigation(t)
                            }
                        }
                        t.errorKey?.let { error ->
                            Box(Modifier.padding(horizontal = s.gap("l"))) {
                                Notice(words(error), MaterialTheme.colorScheme.error) {
                                    TextAction(words("action.done"), { t.errorKey = null })
                                }
                            }
                        }
                        Box(
                            Modifier.weight(1f).fillMaxWidth(),
                            contentAlignment = Alignment.TopCenter,
                        ) {
                            key(t.tab) {
                                when (t.tab) {
                                    "play" -> Play(t, wide)
                                    "series" -> SeriesPage(t, wide)
                                    "review" -> Review(t, wide)
                                    else -> Settings(t)
                                }
                            }
                        }
                        if (!wide) {
                            Box(
                                Modifier.fillMaxWidth()
                                    .topHairline(Ink.line)
                                    .padding(horizontal = s.gap("l"), vertical = s.gap("xs"))
                            ) {
                                Navigation(t)
                            }
                        }
                    }
                    t.picker?.let { Chooser(t, it) }
                    t.update?.let { UpdateDialog(t, it) }
                }
            }
        }
    }
}

@Composable
private fun Navigation(t: Table) {
    BoxWithConstraints {
        val tabs = listOf("play", "series", "review", "settings").map { it to words("nav." + it) }
        val gap =
            ((maxWidth - Linen.Size.target.dp * tabs.size) / (tabs.size - 1)).coerceIn(6.dp, 56.dp)
        TextTabs(tabs, t.tab, gap, onSelect = t::navigate)
    }
}

@Composable
fun Chooser(t: Table, slot: Int) {
    val s = LocalSkin.current
    val d = s.d
    var remote by rememberSaveable(slot) { mutableStateOf(false) }
    var address by rememberSaveable(slot) { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    var checking by remember(slot) { mutableStateOf<Job?>(null) }
    var status by remember(slot) { mutableStateOf<String?>(null) }
    fun cancel() {
        checking?.cancel()
        status = null
    }
    fun pick(x: Seat) {
        cancel()
        if (x !is Seat.Remote) {
            t.select(slot, x)
            return
        }
        status = "seat.remote.connecting"
        checking = scope.launch {
            val ok = runCatching { t.probe(x.url) }.getOrNull()
            if (!isActive || t.picker != slot) return@launch
            when (ok) {
                true -> t.select(slot, x)
                false -> status = "seat.remote.incompatible"
                null -> status = "seat.remote.failed"
            }
        }
    }
    val selected =
        when (slot) {
            0 -> t.view.black
            1 -> t.view.white
            2 -> t.plan.a
            else -> t.plan.b
        }
    val seat =
        words(
            when (slot) {
                0 -> "seat.plays_black"
                1 -> "seat.plays_white"
                2 -> "series.first"
                else -> "series.second"
            }
        )
    val second = slot == 1 && t.view.black == Seat.Human || slot == 3 && t.plan.a == Seat.Human
    val connecting = status == "seat.remote.connecting"
    val valid =
        remember(address) {
            runCatching {
                    val u = java.net.URI(address.trim())
                    u.scheme in listOf("ws", "wss") &&
                        !u.host.isNullOrBlank() &&
                        u.userInfo == null &&
                        u.fragment == null
                }
                .getOrDefault(false)
        }
    fun close() {
        cancel()
        t.picker = null
    }
    fun connect() {
        if (valid && !connecting) pick(Seat.Remote(address.trim()))
    }
    val title = words("seat.title") + " · " + seat
    PlainSheet(
        if (remote) words("seat.remote") else title,
        ::close,
        back =
            if (remote)
                ({
                    cancel()
                    remote = false
                })
            else null,
        backLabel = title,
    ) {
        key(remote) {
            Column(Modifier.imePadding().verticalScroll(rememberScrollState())) {
                if (!remote) {
                    @Composable
                    fun Option(x: Seat, icon: String, note: String? = null) {
                        KeyRow(
                            null,
                            d.seat(x, second),
                            note,
                            color = if (selected == x) Ink.brand else Ink.text,
                            leading = { Glyph(icon, if (selected == x) Ink.brand else Ink.muted) },
                            trailing = { RadioButton(selected == x, onClick = null) },
                            onClick = { pick(x) },
                        )
                    }
                    Option(Seat.Human, "human")
                    Level.entries.forEach {
                        Option(
                            Seat.Wuhui(it),
                            "engine",
                            d.text("level." + it.name.lowercase() + ".note"),
                        )
                    }
                    t.urls.forEach { Option(Seat.Remote(it), "remote", it) }
                    KeyRow(
                        null,
                        words("seat.remote.add"),
                        chevron = true,
                        leading = { Glyph("remote", Ink.muted) },
                        onClick = {
                            cancel()
                            remote = true
                        },
                    )
                    if (connecting) ProgressLine(words("seat.remote.connecting"))
                    else status?.let { Notice(words(it), MaterialTheme.colorScheme.error) }
                } else {
                    Field(
                        address,
                        words("seat.remote.add"),
                        {
                            cancel()
                            address = it
                        },
                        hint = words("seat.remote.placeholder"),
                        problem = status?.takeUnless { connecting }?.let { words(it) },
                        keyboardOptions =
                            KeyboardOptions(
                                keyboardType = KeyboardType.Uri,
                                imeAction = ImeAction.Done,
                            ),
                        keyboardActions = KeyboardActions(onDone = { connect() }),
                    )
                    Spacer(Modifier.height(s.gap("s")))
                    if (connecting) ProgressLine(words("seat.remote.connecting"))
                    else
                        ActionButton(
                            words("action.done"),
                            true,
                            Modifier.fillMaxWidth(),
                            valid,
                            ::connect,
                        )
                }
            }
        }
    }
}

private fun Context.openLink(t: Table, link: String) {
    try {
        startActivity(Intent(Intent.ACTION_VIEW, link.toUri()))
    } catch (_: ActivityNotFoundException) {
        t.errorKey = "file.failed"
    }
}

@Composable
fun Settings(t: Table) {
    val s = LocalSkin.current
    val ctx = LocalContext.current
    var license by rememberSaveable { mutableStateOf(false) }
    if (license)
        PlainSheet(words("settings.license"), { license = false }) {
            val document = remember {
                ctx.assets.open("LICENSE").bufferedReader().use { it.readText() }
            }
            Text(document, Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()))
            TextAction(words("action.done"), { license = false })
        }
    val themes =
        listOf("system", "light", "dark").map { ChoiceOption(it, words("settings.theme." + it)) }
    Column(
        Modifier.widthIn(max = Linen.Layout.reading.dp)
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(s.gap("l")),
        verticalArrangement = Arrangement.spacedBy(s.gap("xl")),
    ) {
        Heading(words("nav.settings"))
        Column(verticalArrangement = Arrangement.spacedBy(s.gap("s"))) {
            Title(words("settings.appearance"))
            Choice(words("settings.appearance"), themes, t.theme, onSelect = t::themeTo)
        }
        Column {
            Title(words("settings.board"))
            Spacer(Modifier.height(s.gap("s")))
            for (key in
                listOf(
                    "show_legal",
                    "show_suggestion",
                    "show_coords",
                    "show_details",
                    "haptics",
                    "sound",
                )) ToggleRow(words("settings." + key), t.enabled(key)) { t.toggle(key) }
        }
        Column {
            Title(words("settings.engines"))
            Spacer(Modifier.height(s.gap("s")))
            if (t.urls.isEmpty()) Caption(words("settings.engines.none"))
            else
                t.urls.forEach { url ->
                    KeyRow(
                        null,
                        url,
                        trailing = { TextAction(words("action.remove"), { t.forget(url) }) },
                    )
                }
        }
        Column {
            Title(words("settings.about"))
            Spacer(Modifier.height(s.gap("s")))
            val product = s.d.product
            KeyRow(
                null,
                words("settings.version", "version" to product.getString("version")),
                trailing = {
                    TextAction(
                        words("update.check"),
                        { t.checkUpdate(asked = true) },
                        refresh = true,
                    )
                },
            )
            KeyRow(null, words("settings.license"), chevron = true, onClick = { license = true })
            for ((k, path) in
                listOf("integration" to "/protocol/", "other_clients" to "/download/")) {
                KeyRow(
                    null,
                    words("settings." + k),
                    chevron = true,
                    onClick = {
                        ctx.openLink(t, product.getString("origin") + path)
                    },
                )
            }
        }
    }
}

@Composable
fun UpdateDialog(t: Table, u: Table.Update) {
    val ctx = LocalContext.current
    val version = t.design.product.getString("version")
    val close = { t.update = null }
    if (u is Table.Update.Found) {
        ConfirmDialog(
            words("update.found", "version" to u.version),
            words("update.found.detail", "current" to version),
            words("update.download"),
            words("update.later"),
            close,
        ) {
            close()
            ctx.openLink(t, u.url)
        }
    } else {
        PlainSheet(words("update.check"), close) {
            if (u == Table.Update.Checking) ProgressLine(words("update.checking"))
            else if (u == Table.Update.Offline)
                ErrorNotice(words("update.offline"), words("action.retry")) {
                    t.checkUpdate(asked = true)
                }
            else
                Notice(
                    words("update.latest") + " · " + words("settings.version", "version" to version)
                )
            TextAction(words("action.done"), close)
        }
    }
}

@Composable
fun Files(t: Table, allowImport: Boolean = true) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val open =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null)
                scope.launch {
                    runCatching {
                        val bytes =
                            withContext(Dispatchers.IO) {
                                ctx.contentResolver.openInputStream(uri)!!.use {
                                    it.readBytes()
                                }
                            }
                        t.load(bytes)
                    }
                        .onFailure { t.errorKey = "file.failed" }
                }
        }
    val save =
        rememberLauncherForActivityResult(
            ActivityResultContracts.CreateDocument("application/octet-stream")
        ) { uri ->
            if (uri != null)
                scope.launch {
                    runCatching {
                        val bytes = t.bytes()
                        withContext(Dispatchers.IO) {
                            ctx.contentResolver.openOutputStream(uri, "wt")!!.use {
                                it.write(bytes)
                            }
                        }
                    }
                        .onFailure { t.errorKey = "file.failed" }
                }
        }
    Row(horizontalArrangement = Arrangement.spacedBy(LocalSkin.current.gap("m"))) {
        if (allowImport)
            TextAction(
                words("action.import"),
                { open.launch(arrayOf("*/*")) },
                enabled = !t.loading,
            )
        val ready =
            if (allowImport) !t.loading && t.review != null
            else t.standing?.games?.any { it.score != null } == true
        TextAction(words("action.export"), { save.launch("wuhui.games") }, enabled = ready)
    }
}
