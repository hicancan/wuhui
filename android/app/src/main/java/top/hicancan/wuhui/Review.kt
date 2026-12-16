package top.hicancan.wuhui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import java.io.File
import java.text.DateFormat
import java.util.Date
import kotlin.math.*
import kotlinx.coroutines.launch

@Composable
fun Review(t: Table, wide: Boolean) {
    val s = LocalSkin.current
    val v = t.review
    var library by remember { mutableStateOf(false) }
    if (library) Books(t) { library = false }
    key(t.studyFile, v?.index) {
        val board = rememberScrollState()
        val scope = rememberCoroutineScope()
        var hidden by remember { mutableStateOf(false) }
        var all by remember { mutableStateOf(false) }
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
        Column(Modifier.fillMaxSize().padding(horizontal = s.gap("l"))) {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                if (canReturn)
                    TextButton(onClick = ::back) {
                        Glyph("prev", s.c("action"), Modifier.size(18.dp))
                        Text(words("play.moves"))
                    }
                else
                    TextButton(
                        onClick = {
                            t.refreshBooks()
                            library = true
                        }
                    ) {
                        Text(words("review.library"))
                    }
                Files(t)
            }
            if (t.loading) {
                LinearProgressIndicator(Modifier.fillMaxWidth())
                return@Column
            }
            if (v == null) return@Column
            fun jump(action: StudyAction) {
                // The explanation above the list changes height when the user picks a move.
                if (!wide && action !is StudyAction.Select) listTail = board.maxValue - board.value
                t.act(action)
                scope.launch { board.scrollTo(0) }
            }
            @Composable
            fun list() {
                if (!hidden) Decisions(t, v, ::jump, all) { all = it }
            }
            @Composable
            fun stage(limit: Dp) {
                if (v.count > 1u)
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        IconButton(
                            enabled = v.index > 0u,
                            onClick = { jump(StudyAction.Select(v.index - 1u)) },
                        ) {
                            Glyph("prev", s.c("action"))
                        }
                        Text(words("series.progress", "n" to v.index + 1u, "total" to v.count))
                        IconButton(
                            enabled = v.index + 1u < v.count,
                            onClick = { jump(StudyAction.Select(v.index + 1u)) },
                        ) {
                            Glyph("next", s.c("action"))
                        }
                    }
                Position(t, v, limit, hidden) { hidden = it }
            }
            if (wide)
                Row(
                    Modifier.fillMaxSize(),
                    horizontalArrangement = Arrangement.spacedBy(s.gap("xl")),
                ) {
                    Column(
                        Modifier.weight(1.1f).verticalScroll(board).padding(vertical = 8.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        stage(420.dp)
                    }
                    Column(
                        Modifier.weight(1f)
                            .verticalScroll(rememberScrollState())
                            .padding(vertical = 8.dp)
                    ) {
                        list()
                    }
                }
            else
                Column(
                    Modifier.fillMaxWidth().verticalScroll(board).padding(bottom = 18.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    stage(540.dp)
                    list()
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
private fun Position(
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
    var compare by remember(v.at) { mutableStateOf(false) }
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
    Board(t, Modifier.widthIn(max = limit).fillMaxWidth(), v, hidden, ::place)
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
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                TextButton(
                    onClick = {
                        answer = null
                        t.act(StudyAction.Return)
                    }
                ) {
                    Text(if (i < n) words("review.back", "n" to i + 1) else words("review.return"))
                }
                if (last >= 0)
                    TextButton(
                        onClick = {
                            answer = null
                            t.act(StudyAction.Undo)
                        }
                    ) {
                        Text(words("review.undo"))
                    }
                p.legal.singleOrNull()?.mv?.let { mv ->
                    Button(onClick = { place(mv) }) {
                        Text(words("review.play_move", "move" to d.square(mv)))
                    }
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                if (last >= 0)
                    FilledTonalButton(
                        onClick = {
                            answer = null
                            t.act(StudyAction.Keep)
                        }
                    ) {
                        Text(words("review.keep"))
                    }
                if (draft.result == null)
                    TextButton(onClick = t::practiceHere) { Text(words("review.practice")) }
            }
            return@Column
        }
        if (hidden) {
            Title(words("review.guess"), true)
            TextButton(onClick = { conceal(false) }) { Text(words("review.show")) }
            return@Column
        }
        Title(
            when {
                a != null -> d.moment(v, a)
                i == n && g.result != null -> d.result(g.result, p)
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
                    c == null -> ""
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
            if (c != null && a.best != null && best != null) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    TextButton(onClick = { compare = !compare }) { Text(words("review.compare")) }
                    Button(onClick = { place(a.best) }) {
                        Text(words("review.try_move", "move" to best))
                    }
                }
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
                        enabled = at in 0..n && at != i,
                        onClick = { t.act(StudyAction.Seek(at.toUInt())) },
                    ) {
                        Glyph(name, s.c(if (at in 0..n && at != i) "ink" else "faint"))
                    }
                }
            }
        if (p.legal.isNotEmpty())
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                if (a?.best != null)
                    TextButton(onClick = { conceal(true) }) { Text(words("review.quiz")) }
                else
                    TextButton(onClick = { t.act(StudyAction.Begin) }) { Text(words("review.try")) }
                TextButton(onClick = t::practiceHere) { Text(words("review.practice")) }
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
        Modifier.fillMaxWidth().padding(vertical = s.gap("m")),
        verticalArrangement = Arrangement.spacedBy(s.gap("s")),
    ) {
        HorizontalDivider()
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
        v.draft?.let { line ->
            Text(line.plies.joinToString("  ") { d.square(it.mv) })
            return@Column
        }
        if (v.openingLen > 0u) Caption(words("review.opening", "n" to v.openingLen))
        if (v.decisions > 0u) {
            Caption(
                words("review.checked", "n" to v.rows.size, "total" to v.decisions) +
                    " · " +
                    words("review.proved", "n" to v.losses.sumOf { it.proved })
            )
            LinearProgressIndicator(
                progress = { v.rows.size.toFloat() / v.decisions.toFloat() },
                modifier = Modifier.fillMaxWidth(),
            )
            for (i in setOf(v.lastChance, v.largest ?: v.largestKnown, v.previousLoss)) {
                val a = v.rows.find { it.ply == i } ?: continue
                Row(
                    Modifier.fillMaxWidth()
                        .background(
                            if (i == v.at) s.c("actionContainer") else Color.Transparent,
                            RoundedCornerShape(10.dp),
                        )
                        .clickable { jump(StudyAction.Seek(a.ply)) }
                        .padding(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Caption(words("play.move_number", "n" to a.ply + 1u))
                    Text(d.moment(v, a), Modifier.weight(1f))
                    Caption(
                        measured(a.bestValue, a.before) + " → " + measured(a.playedValue, a.after)
                    )
                }
            }
        }
        if (v.decisions > 0u) Chart(t, 130.dp, v) { jump(StudyAction.Seek(it.toUInt())) }
        if (v.saved.isNotEmpty()) {
            Title(words("review.saved"))
            v.saved.forEachIndexed { i, line ->
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        words("review.before", "n" to line.at + 1u) +
                            "   " +
                            line.moves.joinToString(" ") { d.square(it) },
                        Modifier.weight(1f)
                            .clickable { jump(StudyAction.Revisit(i.toUInt())) }
                            .padding(vertical = 12.dp),
                    )
                    TextButton(onClick = { t.act(StudyAction.Remove(i.toUInt())) }) {
                        Text(words("action.remove"))
                    }
                }
            }
        }
        if (v.decisions == 0u) {
            if (g.plies.size > v.openingLen.toInt()) Caption(words("review.untouched"))
            return@Column
        }
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Title(words("review.decisions"))
            TextButton(onClick = { showAll(!all) }) {
                Text(words(if (all) "review.key" else "review.all"))
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(s.gap("s"))) {
            for (loss in v.losses) Surface(
                Modifier.weight(1f),
                color = s.c("surface"),
                shape = RoundedCornerShape(d.num("radius.card").dp),
            ) {
                Column(
                    Modifier.padding(s.gap("m")),
                    verticalArrangement = Arrangement.spacedBy(s.gap("xs")),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        SideDisc(loss.side)
                        Text(d.side(loss.side))
                    }
                    if (loss.checked > 0u)
                        Text(
                            if (loss.proved == loss.checked)
                                words(
                                    "review.total_lost",
                                    "discs" to discInteger(loss.cents / 100.0),
                                    "count" to loss.mistakes,
                                )
                            else
                                words(
                                    "review.loss",
                                    "n" to
                                        ((if (loss.lower != loss.upper) "≈" else "") +
                                            discInteger(loss.cents / 100.0)),
                                ),
                            fontSize = d.num("type.label.size").sp,
                        )
                    if (loss.lower < loss.upper && loss.lower > 0)
                        Caption(words("review.minimum", "n" to loss.lower / 100))
                }
            }
        }
        if (v.rows.size < v.decisions.toInt() || v.losses.any { it.proved != it.checked })
            Caption(words("review.estimates"))
        val rows = if (all) v.rows.sortedBy { it.ply } else v.rows.filter { it.regret > 0 }
        if (v.rows.size == v.decisions.toInt() && rows.isEmpty()) Caption(words("review.none"))
        rows.forEach { a ->
            Column(
                Modifier.fillMaxWidth()
                    .clickable { jump(StudyAction.Seek(a.ply)) }
                    .padding(vertical = s.gap("s"))
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    SideDisc(a.side)
                    Text(
                        words("review.position", "n" to a.ply + 1u, "move" to d.square(a.played)),
                        fontWeight = FontWeight.SemiBold,
                    )
                    if (a.best != null && a.best != a.played)
                        Caption(
                            words(
                                if (a.bestProved && a.loss.lower > 0) "review.better"
                                else "play.suggest",
                                "move" to d.square(a.best),
                            )
                        )
                }
                Text(
                    if (a.loss.upper == 0) words("review.zero")
                    else
                        words(
                            "review.mistake",
                            "discs" to
                                (if (a.loss.proved) "" else "≈") + discInteger(a.regret / 100.0),
                        ),
                    color = s.c(if (a.regret > 0) "regret" else "muted"),
                )
            }
        }
    }
}

@Composable
private fun Books(t: Table, close: () -> Unit) {
    var position by remember { mutableStateOf("") }
    var removing by remember { mutableStateOf<File?>(null) }
    val format = remember { DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.MEDIUM) }
    AlertDialog(
        onDismissRequest = close,
        title = { Title(words("review.library")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                TextButton(
                    onClick = {
                        close()
                        t.current()
                    }
                ) {
                    Text(words("review.current"))
                }
                OutlinedTextField(
                    position,
                    { position = it },
                    label = { Text(words("review.paste")) },
                )
                TextButton(
                    onClick = {
                        runCatching {
                            t.diagram(position)
                            close()
                        }
                            .onFailure { t.errorKey = "review.invalid" }
                    },
                    enabled = position.isNotBlank(),
                ) {
                    Text(words("review.diagram"))
                }
                for (file in t.books) Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        format.format(Date(file.lastModified())),
                        Modifier.weight(1f)
                            .clickable {
                                close()
                                t.open(file)
                            }
                            .padding(vertical = 14.dp),
                    )
                    if (file != t.studyFile)
                        TextButton(onClick = { removing = file }) { Text(words("action.remove")) }
                }
            }
        },
        confirmButton = { TextButton(onClick = close) { Text(words("action.done")) } },
    )
    removing?.let { file ->
        AlertDialog(
            onDismissRequest = { removing = null },
            text = {
                Text(
                    words(
                        "review.confirm_remove",
                        "title" to format.format(Date(file.lastModified())),
                    )
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        t.remove(file)
                        removing = null
                    }
                ) {
                    Text(words("action.remove"))
                }
            },
            dismissButton = {
                TextButton(onClick = { removing = null }) { Text(words("action.cancel")) }
            },
        )
    }
}

@Composable
private fun SideDisc(side: Side) {
    val s = LocalSkin.current
    val mat = "board.disc." + if (side == Side.BLACK) "black." else "white."
    Spacer(
        Modifier.size(15.dp)
            .clip(CircleShape)
            .background(
                Brush.radialGradient(
                    listOf(s.d.color(mat + "lit"), s.d.color(mat + "mid"), s.d.color(mat + "core"))
                )
            )
            .border(1.dp, s.c("faint"), CircleShape)
    )
}
