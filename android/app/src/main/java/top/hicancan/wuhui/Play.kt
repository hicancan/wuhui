package top.hicancan.wuhui

import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.*
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.*
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import dev.linen.ui.*
import kotlin.math.*

/** Phones keep a single reading order. A second column gives the board its own scroll area. */
@Composable
fun BoardPage(
    wide: Boolean,
    scroll: ScrollState = rememberScrollState(),
    board: @Composable ColumnScope.(Dp) -> Unit,
    details: @Composable ColumnScope.(Dp) -> Unit,
) {
    val s = LocalSkin.current
    BoxWithConstraints(Modifier.fillMaxSize().padding(horizontal = s.gap("l"))) {
        val height = maxHeight
        val gap = Arrangement.spacedBy(s.gap("m"))
        if (wide) {
            Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(s.gap("xl"))) {
                Column(
                    Modifier.weight(1.25f).verticalScroll(scroll).padding(vertical = s.gap("s")),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = gap,
                ) {
                    board(height)
                }
                Column(
                    Modifier.weight(1f)
                        .verticalScroll(rememberScrollState())
                        .padding(vertical = s.gap("l")),
                    verticalArrangement = gap,
                ) {
                    details(height)
                }
            }
        } else {
            Column(
                Modifier.fillMaxWidth().verticalScroll(scroll).padding(vertical = s.gap("s")),
                verticalArrangement = gap,
            ) {
                board(height)
                details(height)
            }
        }
    }
}

@Composable
fun Play(t: Table, wide: Boolean) {
    BoardPage(
        wide,
        board = { height ->
            val compact = wide && height < 430.dp
            if (!compact) Players(t)
            val limit =
                if (!wide) t.design.num("size.boardMax").dp
                else if (compact) height - 16.dp else height - 86.dp
            Board(
                t,
                Modifier.align(Alignment.CenterHorizontally)
                    .widthIn(max = limit.coerceAtLeast(180.dp))
                    .fillMaxWidth(),
            )
        },
    ) { height ->
        if (wide && height < 430.dp) Players(t)
        Status(t)
        Inspector(t)
    }
}

/** Names follow the stones. The second human keeps their identity when colours swap. */
@Composable
fun Players(t: Table, firstBlack: Boolean? = null) {
    val s = LocalSkin.current
    val v = t.view
    val p = v.positions.last()
    val twoPeople = v.black == Seat.Human && v.white == Seat.Human
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(s.gap("m"))) {
        for (side in Side.entries) {
            val black = side == Side.BLACK
            val slot = if (black) 0 else 1
            val active = v.result == null && p.turn == side
            val label = s.d.seat(t.seat(side), twoPeople && black != (firstBlack ?: true))
            val action =
                if (firstBlack == null) Modifier.clickable(role = Role.Button) { t.picker = slot }
                else Modifier
            Row(
                Modifier.weight(1f).then(action).heightIn(min = Linen.Size.target.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement =
                    Arrangement.spacedBy(s.gap("s"), if (black) Alignment.Start else Alignment.End),
            ) {
                @Composable
                fun count() {
                    if (black) SideDisc(side, 21.dp)
                    Plain(
                        (if (black) p.blackCount else p.whiteCount).toString(),
                        22.sp,
                        if (active) Ink.brand else Ink.text,
                        FontWeight.SemiBold,
                    )
                    if (!black) SideDisc(side, 21.dp)
                }
                if (black) count()
                Column(
                    Modifier.weight(1f, fill = false),
                    horizontalAlignment = if (black) Alignment.Start else Alignment.End,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Plain(
                            label,
                            14.sp,
                            Ink.text,
                            FontWeight.Medium,
                            Modifier.weight(1f, fill = false),
                        )
                        if (firstBlack == null) Chevron(expanded = true)
                    }
                    Caption(words(if (black) "seat.plays_black" else "seat.plays_white"))
                }
                if (!black) count()
            }
        }
    }
}

@Composable
private fun Status(t: Table) {
    val d = t.design
    val s = LocalSkin.current
    val v = t.view
    val p = v.positions.last()
    val finished = v.result
    if (finished != null) {
        val margin = finished.blackDiscs?.let { abs(it) }
        val extra =
            if (margin != null && margin != abs(p.blackCount.toInt() - p.whiteCount.toInt()))
                words("play.over.margin_with_empty", "discs" to margin)
            else null
        Heading(d.result(v), extra)
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(s.gap("l")),
            verticalArrangement = Arrangement.spacedBy(s.gap("s")),
        ) {
            ActionButton(words("play.over.review"), true) { t.current() }
            TextAction(words("play.over.again"), t::newGame)
            if (v.undoAt != null) TextAction(words("action.undo"), t::undo, muted = true)
        }
        return
    }
    val human = t.turn is Turn.Human
    val opening = human && !t.paused && v.plies.isEmpty() && t.analysis == null && !t.hint
    val status =
        when {
            t.paused -> d.text("play.turn.side", "side" to d.side(p.turn))
            !human -> d.text("play.thinking", "name" to d.seat(t.seat(p.turn)))
            opening -> d.text("play.opening", "side" to d.side(p.turn))
            (t.hint || t.enabled("show_suggestion")) && t.analysis == null ->
                d.text("play.hint_pending")
            v.black == Seat.Human && v.white == Seat.Human ->
                d.text("play.turn.side", "side" to d.side(p.turn))
            else -> d.text("play.turn.yours")
        }
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(s.gap("m")),
    ) {
        Box(Modifier.weight(1f)) { Title(status) }
        Caption(words("play.move_number", "n" to v.plies.size + 1))
    }
    if (opening) Caption(words("play.opening_rule"))
    val r = t.analysis
    r?.reply?.best?.let { best ->
        val flips = p.legal.find { it.mv == best }?.flips
        val suggestion =
            words("play.suggest", "move" to d.square(best)) +
                if (flips != null) "，" + words("play.flips", "n" to flips) else ""
        val score = r.reply.value?.let { it * if (p.turn == Side.BLACK) 1 else -1 }
        Notice(suggestion, Ink.text) {
            if (score != null) Caption(d.lead(score, r.reply.exact))
        }
        if (t.hint)
            r.higherEstimate?.let {
                Caption(
                    words(
                        if (it.fewer > 0u) "play.shallower" else "play.higher",
                        "move" to d.square(it.mv),
                        "n" to it.fewer,
                    )
                )
            }
        if (t.enabled("show_details"))
            Caption(
                words(
                    "play.details",
                    "depth" to r.depth,
                    "seconds" to "%.2f".format(r.elapsedMs / 1000),
                )
            )
    }
    FlowRow(
        Modifier.fillMaxWidth().topHairline(Ink.line),
        horizontalArrangement = Arrangement.spacedBy(s.gap("s"), Alignment.CenterHorizontally),
    ) {
        if (t.paused || v.black != Seat.Human && v.white != Seat.Human)
            TextAction(words(if (t.paused) "action.resume" else "action.pause"), t::pause)
        if (t.paused || v.black == Seat.Human || v.white == Seat.Human)
            TextAction(
                words("action.hint"),
                t::hints,
                Modifier.semantics { selected = t.hint },
                enabled = human && !t.paused,
                muted = !t.hint,
            )
        if (opening)
            TextAction(words("play.switch"), { t.picker = if (p.turn == Side.BLACK) 1 else 0 })
        if (v.plies.isNotEmpty()) {
            TextAction(words("action.undo"), t::undo, enabled = v.undoAt != null, muted = true)
            TextAction(words("nav.review"), { t.current() }, muted = true)
        }
        TextAction(words("action.new"), t::newGame, muted = true)
    }
}

@Composable
private fun Inspector(t: Table) {
    val s = LocalSkin.current
    val d = s.d
    val v = t.view
    if (v.plies.isEmpty()) return
    val chart = v.plies.any { it.value != null } || v.result?.blackDiscs != null
    var expanded by rememberSaveable { mutableStateOf(false) }
    val last = v.plies.last()
    Disclosure(
        words("play.moves"),
        expanded,
        Modifier.topHairline(Ink.line),
        note = words("play.last") + " · " + d.square(last.mv),
    ) {
        expanded = it
    }
    if (expanded) {
        if (chart) Chart(t, 128.dp)
        v.plies.chunked(4).forEachIndexed { row, moves ->
            Row(Modifier.fillMaxWidth()) {
                moves.forEachIndexed { col, ply ->
                    val i = row * 4 + col
                    Box(
                        Modifier.weight(1f)
                            .background(
                                if (v.plies.lastIndex == i) s.c("brandContainer")
                                else Color.Transparent,
                                MaterialTheme.shapes.small,
                            )
                            .clickable { t.current(i) }
                            .heightIn(min = Linen.Size.target.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Plain((i + 1).toString() + "  " + d.square(ply.mv), 13.sp)
                    }
                }
                if (moves.size < 4) Spacer(Modifier.weight((4 - moves.size).toFloat()))
            }
        }
    }
}

@Composable
fun Chart(
    t: Table,
    chartHeight: Dp = 184.dp,
    study: StudyView? = null,
    select: (Int) -> Unit = { t.current(it) },
) {
    val s = LocalSkin.current
    val positions = study?.original?.positions ?: t.view.positions
    val plies = study?.original?.plies ?: t.view.plies
    val index = study?.at?.toInt() ?: t.view.plies.size
    val result = if (study == null) t.view.result else study.original.result
    val points =
        remember(plies, study?.rows, result) {
            buildList {
                plies.forEachIndexed { i, ply ->
                    val score =
                        if (study == null) ply.value
                        else study.rows.find { it.ply.toInt() == i }?.bestValue
                    score?.let { add(i to it * (if (positions[i].turn == Side.BLACK) 1 else -1)) }
                }
                result?.blackDiscs?.let { add(plies.size to it * 100) }
            }
        }
    val limit = max(400, points.maxOfOrNull { abs(it.second) } ?: 400).toFloat()
    Title(words(if (study == null) "play.chart" else "review.chart_title"))
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Caption(words("play.chart.black"))
        if (index > 0) Caption(words("play.move_number", "n" to index))
    }
    val onSelect by rememberUpdatedState(select)
    fun locate(x: Float, width: Int) {
        if (width <= 0) return
        val at = (x / width * plies.size).roundToInt().coerceIn(0, plies.size)
        onSelect(at)
    }
    Canvas(
        Modifier.fillMaxWidth()
            .height(chartHeight)
            .pointerInput(plies.size) { detectTapGestures { locate(it.x, size.width) } }
            .pointerInput(plies.size) {
                var held = 0f
                detectHorizontalDragGestures(
                    onDragStart = { held = it.x },
                    onDragEnd = { locate(held, size.width) },
                ) { c, _ ->
                    held = c.position.x
                    c.consume()
                }
            }
    ) {
        val mid = size.height / 2
        drawLine(s.c("line"), Offset(0f, mid), Offset(size.width, mid), 1.dp.toPx())
        val n = max(1, plies.size)
        fun at(pair: Pair<Int, Int>) =
            Offset(size.width * pair.first / n, mid - mid * .88f * pair.second / limit)
        points.zipWithNext().forEach { (a, b) ->
            if (a.first + 1 == b.first) drawLine(s.c("ink"), at(a), at(b), 1.6.dp.toPx())
        }
        points.forEach { drawCircle(s.c("muted"), 1.8.dp.toPx(), at(it)) }
        val x = size.width * index / n
        drawLine(s.c("faint"), Offset(x, 0f), Offset(x, size.height), 1.dp.toPx())
        points.find { it.first == index }?.let { drawCircle(s.c("brand"), 4.dp.toPx(), at(it)) }
    }
    Caption(words("play.chart.white"))
}
