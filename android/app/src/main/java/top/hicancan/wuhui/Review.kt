package top.hicancan.wuhui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.*
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.*
import dev.linen.ui.*
import java.io.File
import java.text.DateFormat
import java.util.Date
import kotlin.math.*
import kotlinx.coroutines.launch

@Composable
fun Review(t: Table, wide: Boolean) {
    val s = LocalSkin.current
    val v = t.review
    var library by rememberSaveable { mutableStateOf(false) }
    if (library) Books(t) { library = false }
    key(t.studyFile, v?.index) {
        val board = rememberScrollState()
        val scope = rememberCoroutineScope()
        var hidden by rememberSaveable { mutableStateOf(false) }
        var all by rememberSaveable { mutableStateOf(false) }
        var listTail by remember(wide) { mutableStateOf<Int?>(null) }
        val canReturn = listTail != null && v?.draft == null && !hidden
        fun back() {
            if (hidden) {
                hidden = false
                return
            }
            val tail = listTail ?: return
            listTail = null
            scope.launch { board.scrollTo((board.maxValue - tail).coerceAtLeast(0)) }
        }
        BackHandler(!library && (hidden || canReturn), ::back)
        Column(Modifier.fillMaxSize()) {
            FlowRow(
                Modifier.fillMaxWidth().padding(horizontal = s.gap("l")),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                TextAction(words("review.library"), { library = true })
                if (canReturn) TextAction(words("review.backToList"), ::back)
                Files(t)
            }
            if (t.loading) {
                ProgressLine(words("review.analyzing"), Modifier.padding(horizontal = s.gap("l")))
                return@Column
            }
            if (v == null) {
                EmptyState(words("review.empty"), Modifier.padding(horizontal = s.gap("l"))) {
                    ActionButton(words("review.paste"), onClick = { library = true })
                }
                return@Column
            }
            fun jump(action: StudyAction) {
                // The explanation above the list changes height when the user picks a move.
                if (!wide && action !is StudyAction.Select) listTail = board.maxValue - board.value
                t.act(action)
                scope.launch { board.scrollTo(0) }
            }
            BoardPage(
                wide,
                board,
                board = { height ->
                    if (v.count > 1u)
                        Row(
                            Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            IconButton(
                                enabled = v.index > 0u,
                                modifier =
                                    Modifier.semantics {
                                        contentDescription = s.d.text("review.prev_game")
                                    },
                                onClick = { jump(StudyAction.Select(v.index - 1u)) },
                            ) {
                                Glyph("prev", if (v.index > 0u) Ink.brand else Ink.faint)
                            }
                            Text(words("series.progress", "n" to v.index + 1u, "total" to v.count))
                            IconButton(
                                enabled = v.index + 1u < v.count,
                                modifier =
                                    Modifier.semantics {
                                        contentDescription = s.d.text("review.next_game")
                                    },
                                onClick = { jump(StudyAction.Select(v.index + 1u)) },
                            ) {
                                Glyph("next", if (v.index + 1u < v.count) Ink.brand else Ink.faint)
                            }
                        }
                    val limit =
                        if (wide)
                            (height - if (v.count > 1u) 122.dp else 62.dp).coerceAtLeast(184.dp)
                        else s.d.num("size.boardMax").dp
                    Position(t, v, limit, hidden) { hidden = it }
                },
            ) {
                if (!hidden) Decisions(t, v, ::jump, all) { all = it }
            }
        }
    }
}

private fun Design.outcome(line: LineView, side: Side): String {
    val black = line.result?.blackDiscs ?: return result(line.result, line.positions.last())
    if (black == 0) return text("review.draw")
    val key =
        if (side == Side.BLACK) if (black > 0) "black_win" else "black_loss"
        else if (black > 0) "white_loss" else "white_win"
    return text("review." + key, "n" to abs(black))
}

private fun Design.moment(v: StudyView, a: AuditView): String =
    when {
        a.ply == v.lastChance -> text("review.last_win")
        a.ply == v.largest -> text("review.largest")
        a.ply == v.largestKnown -> text("review.largest_known")
        a.lostLead -> text("review.lead_lost", "side" to side(a.side))
        a.loss.upper == 0 -> text("review.good")
        a.regret > 0 ->
            text(
                "review.mistake",
                "discs" to ((if (a.loss.proved) "" else "≈") + discInteger(a.regret / 100.0)),
            )
        else -> text("review.position", "n" to a.ply + 1u, "move" to square(a.played))
    }

@Composable
private fun ColumnScope.Position(
    t: Table,
    v: StudyView,
    limit: Dp,
    hidden: Boolean,
    conceal: (Boolean) -> Unit,
) {
    val s = LocalSkin.current
    val d = s.d
    val g = v.original
    val i = v.at.toInt()
    val draft = v.draft
    val p = draft?.positions?.last() ?: g.positions[i]
    val a = v.rows.find { it.ply == v.at }
    val c = v.comparison
    val side = d.side(p.turn)
    val other = d.side(if (p.turn == Side.BLACK) Side.WHITE else Side.BLACK)
    val n = g.plies.size
    val last = draft?.plies?.indexOfLast { it.mv.toInt() != 64 } ?: -1
    val title =
        when {
            draft != null && last >= 0 ->
                d.text(
                    "review.trying",
                    "side" to d.side(draft.positions[last].turn),
                    "move" to d.square(draft.plies[last].mv),
                )
            draft != null -> d.text("review.try")
            i < n -> d.text("review.before", "n" to i + 1)
            g.result != null -> d.text("review.end")
            i == 0 -> d.text("review.start")
            else -> d.text("review.latest")
        }
    var compare by rememberSaveable(v.at) { mutableStateOf(false) }
    var answer by remember(v.at) { mutableStateOf<UByte?>(null) }
    fun place(mv: UByte) {
        if (hidden) {
            answer = mv
            conceal(false)
        }
        t.act(StudyAction.Place(mv))
    }
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(s.gap("s")),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f)) { Title(title) }
        SideDisc(Side.BLACK)
        Text(p.blackCount.toString())
        SideDisc(Side.WHITE)
        Text(p.whiteCount.toString())
    }
    Board(
        t,
        Modifier.align(Alignment.CenterHorizontally).widthIn(max = limit).fillMaxWidth(),
        v,
        hidden,
        ::place,
    )
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(s.gap("xs"))) {
        if (draft != null) {
            val passed = draft.plies.lastOrNull()?.mv?.toInt() == 64
            Title(
                when {
                    draft.result != null -> d.outcome(draft, g.positions[i].turn)
                    passed -> d.text("review.stopped", "side" to other)
                    else -> d.text("review.turn", "side" to side)
                },
                true,
            )
            if (answer != null && a?.best != null)
                Text(
                    if (answer == a.best) words("review.correct")
                    else
                        words(
                            "review.answer",
                            "move" to d.square(answer!!),
                            "best" to d.square(a.best),
                        )
                )
            if (passed)
                Text(
                    words("review.passed", "side" to other, "other" to side) +
                        (p.legal.singleOrNull()?.let {
                            d.text("review.only", "move" to d.square(it.mv))
                        } ?: "")
                )
            if (g.result != null)
                Caption(words("review.original", "result" to d.outcome(g, g.positions[i].turn)))
            val forced = p.legal.singleOrNull()?.mv
            FlowRow(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(s.gap("l")),
            ) {
                if (forced != null)
                    ActionButton(words("review.play_move", "move" to d.square(forced)), true) {
                        place(forced)
                    }
                if (last >= 0)
                    ActionButton(words("review.keep"), go = forced == null) {
                        answer = null
                        t.act(StudyAction.Keep)
                    }
                if (last >= 0)
                    TextAction(
                        words("review.undo"),
                        {
                            answer = null
                            t.act(StudyAction.Undo)
                        },
                    )
                TextAction(
                    if (i < n) words("review.back", "n" to i + 1) else words("review.return"),
                    {
                        answer = null
                        t.act(StudyAction.Return)
                    },
                    muted = true,
                )
                if (draft.result == null)
                    TextAction(words("review.practice"), t::practiceHere, muted = true)
            }
            return@Column
        }
        if (hidden) {
            Title(words("review.guess"), true)
            TextAction(words("review.show"), { conceal(false) })
            return@Column
        }
        Title(
            when {
                a != null -> d.moment(v, a)
                i == n && g.result != null -> d.result(g.result, p)
                i < n && i >= v.openingLen.toInt() && p.legal.size > 1 && t.auditing ->
                    d.text("review.pending")
                p.legal.size == 1 -> d.text("review.forced", "move" to d.square(p.legal.first().mv))
                p.legal.isEmpty() -> d.text("review.stopped", "side" to side)
                else -> d.text("review.turn", "side" to side)
            },
            true,
        )
        if (a != null) {
            val move = d.square(a.played)
            val best = a.best?.let { d.square(it) }
            val first =
                if (a.ply == v.lastChance)
                    d.text(
                        "review.played_outcome",
                        "move" to move,
                        "result" to d.outcome(g, a.side),
                    )
                else d.text("review.played_line", "played" to move)
            val detail =
                when {
                    best == null -> d.text("review.unknown")
                    c == null || a.best == a.played -> ""
                    c.playedFlips == c.bestFlips ->
                        d.text("review.same_flips", "best" to best, "n" to c.bestFlips)
                    else ->
                        d.text(
                            if (a.bestProved && a.loss.lower > 0) "review.better"
                            else "play.suggest",
                            "move" to best,
                        )
                }
            Text(first + detail)
            if (a.best != null && best != null)
                ActionButton(words("review.try_move", "move" to best), true) { place(a.best) }
            if (c != null && a.best != null && best != null && a.best != a.played) {
                Disclosure(words("review.compare"), compare) { compare = it }
                if (compare) {
                    Caption(words("review.value", "side" to side))
                    Text(
                        move +
                            "  " +
                            measured(a.playedValue, a.after) +
                            "       " +
                            best +
                            "  " +
                            (if (a.bestProved) measured(a.bestValue, a.before)
                            else "≈" + signedDiscs(a.bestValue))
                    )
                    if (c.forcesPass)
                        Text(
                            words("review.next", "move" to best, "side" to other) +
                                (c.nextOnly?.let { d.text("review.only", "move" to d.square(it)) }
                                    ?: "")
                        )
                }
            }
        } else if (i < n)
            Caption(
                words(
                    if (i < v.openingLen.toInt()) "review.prescribed" else "review.played_line",
                    "played" to d.square(g.plies[i].mv),
                )
            )
        if (n > 0)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                listOf("first" to 0, "prev" to i - 1, "next" to i + 1, "last" to n).forEach {
                    (name, at) ->
                    IconButton(
                        modifier =
                            Modifier.semantics { contentDescription = d.text("action." + name) },
                        enabled = at in 0..n && at != i,
                        onClick = { t.act(StudyAction.Seek(at.toUInt())) },
                    ) {
                        Glyph(name, s.c(if (at in 0..n && at != i) "ink" else "faint"))
                    }
                }
            }
        if (p.legal.isNotEmpty())
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                if (a?.best != null) TextAction(words("review.quiz"), { conceal(true) })
                else ActionButton(words("review.try"), true) { t.act(StudyAction.Begin) }
                TextAction(words("review.practice"), t::practiceHere, muted = true)
            }
    }
}

@Composable
private fun Decisions(
    t: Table,
    v: StudyView,
    jump: (StudyAction) -> Unit,
    all: Boolean,
    showAll: (Boolean) -> Unit,
) {
    val s = LocalSkin.current
    val d = s.d
    val g = v.original
    fun player(x: Player?, side: Side) =
        when (x) {
            is Player.Wuhui -> d.seat(Seat.Wuhui(x.level))
            Player.Remote -> d.text("seat.remote")
            else -> d.side(side)
        }
    Column(
        Modifier.fillMaxWidth().topHairline(Ink.line).padding(vertical = s.gap("m")),
        verticalArrangement = Arrangement.spacedBy(s.gap("m")),
    ) {
        if (v.draft != null) {
            if (v.draft.plies.isNotEmpty()) {
                Title(words("review.try"))
                Text(v.draft.plies.joinToString("  ") { d.square(it.mv) })
            }
            return@Column
        }
        Title(
            if (v.black == null && v.white == null) words("review.original_moves")
            else
                words(
                    "seat.versus",
                    "first" to player(v.black, Side.BLACK),
                    "second" to player(v.white, Side.WHITE),
                )
        )
        if (g.result != null) Caption(d.result(g.result, g.positions.last()))
        if (v.openingLen > 0u) Caption(words("review.opening", "n" to v.openingLen))
        if (v.decisions > 0u) {
            ProgressLine(
                words("review.checked", "n" to v.rows.size, "total" to v.decisions) +
                    " · " +
                    words("review.proved", "n" to v.losses.sumOf { it.proved }),
                fraction = v.rows.size.toFloat() / v.decisions.toFloat(),
            )
            Column {
                for (i in setOf(v.lastChance, v.largest ?: v.largestKnown, v.previousLoss)) {
                    val a = v.rows.find { it.ply == i } ?: continue
                    KeyRow(
                        null,
                        d.moment(v, a),
                        words("play.move_number", "n" to a.ply + 1u),
                        color = if (i == v.at) Ink.brand else Ink.text,
                        chevron = true,
                        trailing = {
                            Caption(
                                measured(a.bestValue, a.before) +
                                    " → " +
                                    measured(a.playedValue, a.after)
                            )
                        },
                        onClick = { jump(StudyAction.Seek(a.ply)) },
                    )
                }
            }
            Chart(t, 120.dp, v) { jump(StudyAction.Seek(it.toUInt())) }
        }
        if (v.saved.isNotEmpty()) {
            Title(words("review.saved"))
            Column {
                v.saved.forEachIndexed { i, line ->
                    KeyRow(
                        null,
                        words("review.before", "n" to line.at + 1u),
                        line.moves.joinToString(" ") { d.square(it) },
                        trailing = {
                            TextAction(
                                words("action.remove"),
                                { t.act(StudyAction.Remove(i.toUInt())) },
                                muted = true,
                            )
                        },
                        onClick = { jump(StudyAction.Revisit(i.toUInt())) },
                    )
                }
            }
        }
        if (v.decisions == 0u) {
            if (g.plies.size > v.openingLen.toInt()) Caption(words("review.untouched"))
            return@Column
        }
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Title(words("review.decisions"))
            TextFilter(
                words("review.decisions"),
                listOf(false to words("review.key"), true to words("review.all")),
                all,
                onSelect = showAll,
            )
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(s.gap("m"))) {
            for (loss in v.losses) {
                Column(
                    Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(s.gap("xs")),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(s.gap("s")),
                    ) {
                        SideDisc(loss.side)
                        Text(d.side(loss.side))
                    }
                    if (loss.checked > 0u) {
                        val discs = discInteger(loss.cents / 100.0)
                        Text(
                            if (loss.proved == loss.checked)
                                words(
                                    "review.total_lost",
                                    "discs" to discs,
                                    "count" to loss.mistakes,
                                )
                            else
                                words(
                                    "review.loss",
                                    "n" to ((if (loss.lower != loss.upper) "≈" else "") + discs),
                                ),
                            style = MaterialTheme.typography.labelMedium,
                        )
                    }
                    if (loss.lower < loss.upper && loss.lower > 0)
                        Caption(words("review.minimum", "n" to loss.lower / 100))
                }
            }
        }
        if (v.rows.size < v.decisions.toInt() || v.losses.any { it.proved != it.checked })
            Caption(words("review.estimates"))
        val rows = if (all) v.rows.sortedBy { it.ply } else v.rows.filter { it.regret > 0 }
        if (v.rows.size == v.decisions.toInt() && rows.isEmpty()) Caption(words("review.none"))
        Column {
            rows.forEach { a ->
                val best =
                    a.best
                        ?.takeIf { it != a.played }
                        ?.let {
                            d.text(
                                if (a.bestProved && a.loss.lower > 0) "review.better"
                                else "play.suggest",
                                "move" to d.square(it),
                            )
                        }
                val loss =
                    if (a.loss.upper == 0) words("review.zero")
                    else
                        words(
                            "review.mistake",
                            "discs" to
                                ((if (a.loss.proved) "" else "≈") + discInteger(a.regret / 100.0)),
                        )
                KeyRow(
                    null,
                    words("review.position", "n" to a.ply + 1u, "move" to d.square(a.played)),
                    note = best,
                    color = if (a.ply == v.at) Ink.brand else Ink.text,
                    leading = { SideDisc(a.side) },
                    trailing = {
                        Plain(loss, 13.sp, if (a.regret > 0) s.c("regret") else Ink.muted)
                    },
                    onClick = { jump(StudyAction.Seek(a.ply)) },
                )
            }
        }
    }
}

@Composable
private fun Books(t: Table, close: () -> Unit) {
    var position by rememberSaveable { mutableStateOf("") }
    var invalid by rememberSaveable { mutableStateOf(false) }
    var diagram by rememberSaveable { mutableStateOf(t.review == null) }
    var removing by remember { mutableStateOf<File?>(null) }
    val format = remember { DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.MEDIUM) }
    val s = LocalSkin.current
    fun name(file: File) = format.format(Date(file.lastModified()))
    LaunchedEffect(t) { t.refreshBooks() }
    PlainSheet(words("review.library"), close) {
        LazyColumn(Modifier.imePadding().weight(1f, fill = false)) {
            item {
                KeyRow(
                    null,
                    words("review.current"),
                    chevron = true,
                    leading = { LineIcon("BookOpen") },
                    onClick = {
                        close()
                        t.current()
                    },
                )
                Disclosure(words("review.paste"), diagram, Modifier.topHairline(Ink.line)) {
                    diagram = it
                }
            }
            if (diagram)
                item {
                    Field(
                        position,
                        words("review.diagram"),
                        {
                            position = it
                            invalid = false
                        },
                        help = words("review.format"),
                        problem = if (invalid) words("review.invalid") else null,
                        minLines = 2,
                        maxLines = 4,
                    )
                    ActionButton(
                        words("review.open"),
                        true,
                        Modifier.padding(vertical = s.gap("s")),
                        enabled = position.isNotBlank(),
                    ) {
                        runCatching {
                            t.diagram(position)
                            close()
                        }
                            .onFailure { invalid = true }
                    }
                }
            items(t.books, key = { it.name }) { file ->
                val current = file == t.studyFile
                val summary by
                    produceState(s.d.text("review.file"), file) {
                        value = t.bookSummary(file)
                    }
                KeyRow(
                    null,
                    summary,
                    note = name(file),
                    color = if (current) Ink.brand else Ink.text,
                    trailing =
                        if (current) null
                        else
                            ({
                                TextAction(
                                    words("action.remove"),
                                    { removing = file },
                                    muted = true,
                                )
                            }),
                    onClick = {
                        close()
                        if (!current) t.open(file)
                    },
                )
            }
        }
        TextAction(words("action.done"), close)
    }
    removing?.let { file ->
        ConfirmDialog(
            words("action.remove"),
            words("review.confirm_remove", "title" to name(file)),
            words("action.remove"),
            words("action.cancel"),
            { removing = null },
            destructive = true,
        ) {
            t.remove(file)
            removing = null
        }
    }
}
