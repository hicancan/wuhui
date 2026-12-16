package top.hicancan.wuhui

import android.app.Application
import android.content.Context
import android.os.SystemClock
import androidx.compose.runtime.*
import androidx.core.content.edit
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.File
import java.time.Duration
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.random.Random
import kotlinx.coroutines.*
import okhttp3.*

class Table(app: Application) : AndroidViewModel(app) {
    private val prefs = app.getSharedPreferences("table", Context.MODE_PRIVATE)
    val design = Design(app)
    val flags = mutableStateMapOf<String, Boolean>()
    var theme by mutableStateOf(prefs.getString("theme", "system")!!)
        private set

    fun themeTo(x: String) {
        theme = x
        prefs.edit { putString("theme", x) }
    }

    fun enabled(key: String) =
        flags[key] ?: prefs.getBoolean(key, key in setOf("show_legal", "show_coords", "haptics"))

    fun toggle(key: String) {
        val x = !enabled(key)
        flags[key] = x
        prefs.edit { putBoolean(key, x) }
        if (key == "show_suggestion" && tab == "play") practice.drive()
    }

    var urls by mutableStateOf(prefs.getStringSet("urls", emptySet())!!.sorted())
        private set

    private fun saveUrls(values: List<String>) {
        urls = values
        prefs.edit { putStringSet("urls", values.toSet()) }
    }

    fun forget(url: String) = saveUrls(urls - url)

    private val sockets = OkHttpClient.Builder().callTimeout(Duration.ofSeconds(30)).build()
    var tab by mutableStateOf("play")
        private set

    var errorKey by mutableStateOf<String?>(null)
    var picker by mutableStateOf<Int?>(null)
    var options by mutableStateOf(seriesOptions(null))
        private set
    private var savedDraw: Opening.Xot? = null
    var plan: SeriesPlan
        get() = options.plan
        set(value) {
            val seed = (value.opening as? Opening.Xot)?.seed
            val current = plan.opening as? Opening.Xot
            val source = if (seed == current?.seed) options else seriesOptions(seed)
            options = source.copy(plan = value)
        }
    private var series: Series? = null
    private var seriesFile: File? = null
    var standing by mutableStateOf<SeriesView?>(null)
        private set

    private val library = Library(app) { viewModelScope.launch { errorKey = "storage.failed" } }
    private val reviewer = Engine(8u, 1u)
    private val practice = Session(restored(), false)
    private var contest by mutableStateOf<Session?>(null)
    private val table
        get() = contest?.takeIf { tab == "series" } ?: practice

    val view
        get() = table.view

    val turn
        get() = table.turn

    val passSide
        get() = table.passSide

    val analysis
        get() = table.analysis

    val paused
        get() = table.paused

    val deadline
        get() = table.deadline

    val hint
        get() = !table.fixed && table.hint

    fun seat(side: Side) = if (side == Side.BLACK) view.black else view.white

    private fun localSeat(side: String, fallback: Seat): Seat {
        val name = prefs.getString(side, null) ?: return fallback
        return Level.entries.firstOrNull { it.name == name }?.let { Seat.Wuhui(it) } ?: Seat.Human
    }

    private fun restored(): Match {
        val black = localSeat("black", practiceSeat(Side.BLACK))
        val white = localSeat("white", practiceSeat(Side.WHITE))
        try {
            library.resume()?.let {
                return Match.restore(it, black, white)
            }
        } catch (_: Exception) {
            errorKey = "storage.failed"
        }
        return Match(Start.Initial, black, white, null)
    }

    private fun rememberSeats() {
        val v = practice.view
        fun name(x: Seat) = (x as? Seat.Wuhui)?.level?.name ?: "human"
        prefs.edit { putString("black", name(v.black)).putString("white", name(v.white)) }
    }

    private var study: Study? = null
    var studyFile by mutableStateOf<File?>(null)
        private set

    var review by mutableStateOf<StudyView?>(null)
        private set

    var books by mutableStateOf(emptyList<File>())
        private set

    private var auditJob: Job? = null
    val auditing
        get() = review?.let { it.rows.size < it.decisions.toInt() } ?: false

    private var opening by mutableStateOf<Job?>(null)
    val loading
        get() = opening != null

    /** What a check for a newer release found: the site's product.json is the released product. */
    sealed interface Update {
        data object Checking : Update

        data object Latest : Update

        data object Offline : Update

        data class Found(val version: String, val url: String) : Update
    }

    var update by mutableStateOf<Update?>(null)

    private fun order(version: String): Int {
        require(Regex("""[1-9][0-9]?\.(0|[1-9][0-9]?)\.(0|[1-9][0-9]?)""").matches(version))
        return version.split('.').fold(0) { code, part -> code * 100 + part.toInt() }
    }

    /** On start a newer release is offered once; asked from settings, every answer is shown. */
    fun checkUpdate(asked: Boolean) {
        if (asked) update = Update.Checking
        viewModelScope.launch {
            val found =
                withContext(Dispatchers.IO) {
                    runCatching {
                            val product = design.product
                            val request =
                                Request.Builder()
                                    .url(product.getString("origin") + "/product.json")
                                    .header("Cache-Control", "no-cache")
                                    .build()
                            val released =
                                sockets.newCall(request).execute().use {
                                    check(it.isSuccessful)
                                    org.json.JSONObject(requireNotNull(it.body).string())
                                }
                            check(released.getString("id") == product.getString("id"))
                            val version = released.getString("version")
                            if (order(version) > order(product.getString("version"))) {
                                val url = released.getJSONObject("downloads").getString("android")
                                check(
                                    url ==
                                        product.getString("downloadOrigin") +
                                            "/android/wuhui-$version.apk"
                                )
                                Update.Found(version, url)
                            } else Update.Latest
                        }
                        .getOrDefault(Update.Offline)
                }
            if (asked) {
                if (update == Update.Checking) update = found
            } else if (
                found is Update.Found &&
                    prefs.getString("offered", "") != found.version &&
                    update == null
            ) {
                prefs.edit { putString("offered", found.version) }
                update = found
            }
        }
    }

    init {
        practice.drive()
        checkUpdate(asked = false)
    }

    /** Every running contest owns its own search, elapsed time and outstanding reply. */
    private inner class Session(var game: Match, val fixed: Boolean) : AutoCloseable {
        private val engine = Engine(16u, 1u)
        var view by mutableStateOf(game.view())
        var turn by mutableStateOf<Turn?>(null)
        var analysis by mutableStateOf<Analysis?>(null)
        var passSide by mutableStateOf<Side?>(null)
        var paused by mutableStateOf(false)
        var deadline by mutableStateOf<Long?>(null)
        var hint by mutableStateOf(false)
        private var passJob: Job? = null
        private var work: Job? = null
        private var clock: Job? = null
        private var generation = 0
        private var needsReset = false

        fun halt() {
            ++generation
            work?.cancel()
            clock?.cancel()
            engine.stop()
            game.cancel()
            turn = null
            deadline = null
            analysis = null
        }

        fun replace(next: Match) {
            halt()
            passJob?.cancel()
            passSide = null
            paused = false
            hint = false
            game.close()
            game = next
            view = game.view()
            if (fixed) startContest() else drive(clear = true, save = true)
        }

        // Both colours get fresh search tables before the referee starts the first clock.
        fun startContest() {
            val black = view.black is Seat.Wuhui
            val white = view.white is Seat.Wuhui
            if (!black && !white) return drive()
            work = viewModelScope.launch {
                withContext(Dispatchers.Default) { engine.reset(black, white) }
                drive()
            }
        }

        fun place(m: UByte) {
            val t = turn as? Turn.Human ?: return
            if (paused || m !in t.legal) return
            game.play(t.ticket, Reply(m, null, null, false))
            drive(save = true)
        }

        fun drive(clear: Boolean = false, save: Boolean = false) {
            halt()
            needsReset = needsReset || clear
            val id = generation
            val n = view.plies.size
            val t = game.turn()
            turn = t
            view = game.view()
            if (!fixed && (save || n != view.plies.size)) library.practice(game.export())
            (n until view.plies.size)
                .lastOrNull { view.plies[it].mv.toInt() == 64 }
                ?.let { i ->
                    passJob?.cancel()
                    passSide = view.positions[i].turn
                    passJob = viewModelScope.launch {
                        delay(design.num("motion.pass").toLong())
                        passSide = null
                    }
                }
            deadline = view.clocks?.limitMs?.toLong()?.let { SystemClock.elapsedRealtime() + it }
            if (!fixed && (paused || tab != "play")) return
            deadline?.let { expires ->
                clock = viewModelScope.launch {
                    delay((expires - SystemClock.elapsedRealtime()).coerceAtLeast(0) + 2)
                    if (id == generation) drive()
                }
            }
            work = viewModelScope.launch {
                try {
                    if (needsReset) {
                        withContext(Dispatchers.Default) { engine.reset(false, false) }
                        if (id != generation) return@launch
                        needsReset = false
                    }
                    when (t) {
                        is Turn.Human ->
                            if (!fixed && (hint || enabled("show_suggestion"))) {
                                val alternatives = hint
                                val r =
                                    withContext(Dispatchers.Default) {
                                        engine.hint(t.position, alternatives)
                                    }
                                if (id == generation) analysis = r
                            }
                        is Turn.Engine,
                        is Turn.Remote -> {
                            val active = game
                            val ticket =
                                if (t is Turn.Engine) t.ticket else (t as Turn.Remote).ticket
                            val expires = deadline
                            val began = SystemClock.elapsedRealtime()
                            val reply =
                                withContext(Dispatchers.Default) {
                                    val answer =
                                        try {
                                            if (t is Turn.Engine) engine.think(t.position, t.budget)
                                            else remote(t as Turn.Remote, expires)
                                        } catch (e: Exception) {
                                            if (!fixed) throw e
                                            ensureActive()
                                            active.fail(ticket)
                                            return@withContext null
                                        }
                                    // A busy display must never charge the player for a frame.
                                    ensureActive()
                                    if (fixed) active.play(ticket, answer.reply)
                                    answer.reply
                                }
                            if (!fixed) {
                                if (view.black != Seat.Human && view.white != Seat.Human)
                                    delay(
                                        (design.num("motion.flip").toLong() -
                                                (SystemClock.elapsedRealtime() - began))
                                            .coerceAtLeast(0)
                                    )
                                if (id != generation) return@launch
                                active.play(ticket, checkNotNull(reply))
                            }
                            if (id == generation) drive(save = true)
                        }
                        is Turn.Over ->
                            if (fixed && standing?.current != null) {
                                yield()
                                if (id == generation) advance()
                            }
                    }
                } catch (e: Exception) {
                    if (e is CancellationException && e !is TimeoutCancellationException) throw e
                    if (id != generation) return@launch
                    paused = true
                    errorKey = if (t is Turn.Remote) "seat.remote.failed" else "file.failed"
                }
            }
        }

        override fun close() {
            halt()
            passJob?.cancel()
            game.close()
            engine.close()
        }
    }

    private fun archive() {
        if (practice.view.plies.isEmpty() && practice.view.result == null) return
        val bytes = practice.game.export()
        library.write(library.snapshot(bytes), bytes, keepNotes = true)
    }

    fun newGame() {
        archive()
        val v = practice.view
        tab = "play"
        errorKey = null
        practice.replace(Match(Start.Initial, v.black, v.white, null))
    }

    fun select(slot: Int, chosen: Seat) {
        if (chosen is Seat.Remote && chosen.url !in urls) saveUrls(urls + chosen.url)
        picker = null
        when (slot) {
            2 -> plan = plan.copy(a = chosen)
            3 -> plan = plan.copy(b = chosen)
            else -> {
                practice.game.setSeat(if (slot == 0) Side.BLACK else Side.WHITE, chosen)
                errorKey = null
                practice.paused = false
                practice.drive(clear = true)
                rememberSeats()
            }
        }
    }

    fun finishPair() {
        val s = series ?: return
        s.finishPair()
        standing = s.view()
    }

    fun randomOpening(random: Boolean) {
        val current = plan.opening as? Opening.Xot
        if ((current != null) == random) return
        if (current != null) savedDraw = current
        val opening =
            if (random) savedDraw ?: Opening.Xot(seed = Random.nextInt().toUInt(), pairs = 1u)
            else Opening.Standard
        plan = plan.copy(opening = opening)
    }

    fun shuffle() {
        val draw = plan.opening as? Opening.Xot ?: return
        val previous = options.preview.position
        do {
            plan = plan.copy(opening = draw.copy(seed = Random.nextInt().toUInt()))
        } while (options.preview.position == previous)
    }

    fun resetSeries() {
        if (standing?.current != null) return
        contest?.close()
        series?.close()
        contest = null
        series = null
        seriesFile = null
        standing = null
        shuffle()
    }

    fun startSeries() {
        if (standing != null) return
        val s = Series(plan)
        series = s
        standing = s.view()
        seriesFile = library.file()
        contest = Session(s.game(), true)
        contest!!.startContest()
    }

    private suspend fun advance() {
        val s = series ?: return
        val next = s.nextGame()
        library.archive(seriesFile!!, s.export())
        standing = s.view()
        if (next != null) contest!!.replace(next)
    }

    fun place(m: UByte) {
        table.place(m)
    }

    fun undo() {
        if (tab != "play" || practice.view.undoAt == null) return
        practice.game.undo()
        practice.paused = false
        practice.drive(clear = true, save = true)
    }

    fun pause() {
        practice.paused = !practice.paused
        errorKey = null
        practice.drive()
    }

    fun hints() {
        practice.hint = !practice.hint
        practice.drive()
    }

    fun navigate(next: String) {
        if (tab == next) return
        if (tab == "play") practice.halt()
        if (tab == "review") stopReview()
        tab = next
        when (next) {
            "play" -> practice.drive()
            "review" ->
                if (study != null) inspect()
                else {
                    val saved = prefs.getString("study", null)
                    if (saved != null) open(library.file(saved))
                    else if (practice.view.plies.isNotEmpty() || practice.view.result != null)
                        current()
                }
        }
    }

    fun refreshBooks() {
        viewModelScope.launch { books = library.books() }
    }

    /** Read only the visible shelf entries. The portable record owns the score and length. */
    suspend fun bookSummary(file: File): String =
        try {
            val bytes = library.read(file, null)
            val v = withContext(Dispatchers.Default) { Study.open(bytes).use { it.view() } }
            val g = v.original
            val p = g.positions.last()
            when {
                v.count > 1u -> design.text("series.games", "n" to v.count)
                g.plies.isEmpty() ->
                    design.text("review.start") +
                        " · " +
                        design.text("review.turn", "side" to design.side(p.turn))
                else ->
                    listOfNotNull(
                            design.text("review.record", "n" to g.plies.size),
                            g.result?.let { design.result(it, p) },
                        )
                        .joinToString(" · ")
            }
        } catch (e: Exception) {
            if (e is CancellationException) throw e
            design.text("review.file_failed")
        }

    fun remove(file: File) {
        if (file != studyFile) {
            library.remove(file)
            refreshBooks()
        }
    }

    fun load(bytes: ByteArray) = open(library.snapshot(bytes), source = bytes)

    fun diagram(position: String) = attach(Study.diagram(position.trim()), library.file())

    fun bytes(): ByteArray =
        when (tab) {
            "review" -> requireNotNull(study).export()
            "series" -> requireNotNull(series).export()
            else -> practice.game.export()
        }

    fun current(at: Int? = null) {
        val bytes = practice.game.export()
        val focus = at?.let { StudyAction.Seek(it.toUInt()) }
        open(library.snapshot(bytes), focus, bytes)
    }

    fun open(file: File, focus: StudyAction? = null, source: ByteArray? = null) {
        if (tab == "play") practice.halt()
        tab = "review"
        opening?.cancel()
        opening = viewModelScope.launch {
            try {
                val bytes = library.read(file, source)
                val next = withContext(Dispatchers.Default) { Study.open(bytes) }
                if (tab == "review") attach(next, file, focus) else next.close()
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                errorKey = "review.file_failed"
            } finally {
                if (opening == coroutineContext[Job]) opening = null
            }
        }
    }

    fun reviewGame(index: Int) {
        val s = series ?: return
        val bytes = s.export()
        val file = if (standing?.current == null) seriesFile!! else library.snapshot(bytes)
        val focus = StudyAction.Select(index.toUInt())
        open(file, focus, bytes)
    }

    private fun attach(next: Study, file: File, focus: StudyAction? = null) {
        if (focus != null) next.act(focus)
        if (tab == "play") practice.halt()
        stopReview()
        study?.close()
        errorKey = null
        study = next
        studyFile = file
        review = next.view()
        tab = "review"
        persistStudy()
        inspect()
    }

    private fun persistStudy() {
        val file = studyFile ?: return
        val data = study?.export() ?: return
        library.write(file, data)
        prefs.edit { putString("study", file.nameWithoutExtension) }
    }

    fun act(action: StudyAction) {
        val current = study ?: return
        try {
            if (action is StudyAction.Select) stopReview()
            review = current.act(action)
            persistStudy()
            if (action is StudyAction.Select) inspect()
        } catch (_: WuhuiException) {
            errorKey = "review.invalid"
        }
    }

    fun practiceHere() {
        val next = study?.practice(practice.view.black, practice.view.white) ?: return
        archive()
        stopReview()
        tab = "play"
        practice.replace(next)
    }

    private fun stopReview() {
        opening?.cancel()
        auditJob?.cancel()
        reviewer.stop()
    }

    private fun inspect() {
        val current = study ?: return
        auditJob = viewModelScope.launch {
            do {
                val more = withContext(Dispatchers.Default) { current.auditStep(reviewer) }
                ensureActive()
                if (tab != "review" || current != study) break
                review = current.view()
            } while (more)
        }
    }

    suspend fun probe(url: String): Boolean =
        withTimeout(3500) { acceptsPong(exchange(url, ping())) }

    private suspend fun remote(t: Turn.Remote, expires: Long?): Analysis {
        // Only untimed practice has a transport timeout of its own.
        val wait = expires?.let { (it - SystemClock.elapsedRealtime()).coerceAtLeast(0) + 2 } ?: 30_000L
        return withTimeout(wait) { readReply(exchange(t.url, t.request), t.ticket) }
    }

    private suspend fun exchange(url: String, request: String): String =
        suspendCancellableCoroutine { cont ->
            val ws =
                sockets.newWebSocket(
                    Request.Builder().url(url).build(),
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send(request)
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            if (cont.isActive) cont.resume(text)
                            webSocket.close(1000, null)
                        }

                        override fun onFailure(
                            webSocket: WebSocket,
                            t: Throwable,
                            response: Response?,
                        ) {
                            if (cont.isActive) cont.resumeWithException(t)
                        }

                        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                            if (cont.isActive) cont.resumeWithException(java.io.IOException())
                        }
                    },
                )
            cont.invokeOnCancellation { ws.cancel() }
        }

    override fun onCleared() {
        stopReview()
        practice.close()
        contest?.close()
        series?.close()
        study?.close()
        reviewer.close()
        sockets.dispatcher.executorService.shutdown()
        library.close()
    }
}
