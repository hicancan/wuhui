package top.hicancan.wuhui

import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.*
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import kotlin.math.*

@Composable
fun Play(t: Table, wide: Boolean) {
    val s = LocalSkin.current
    if (wide)
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val compact = maxHeight < 450.dp
            val boardLimit =
                (maxHeight - if (compact) 104.dp else 240.dp).coerceIn(
                    128.dp,
                    s.d.num("size.boardMax").dp,
                )
            val chartHeight = if (compact) (maxHeight - 140.dp).coerceIn(96.dp, 160.dp) else 184.dp
            Row(
                Modifier.fillMaxSize().padding(horizontal = s.gap("l")),
                horizontalArrangement = Arrangement.spacedBy(s.gap("xl")),
            ) {
                Column(
                    Modifier.weight(1.25f)
                        .verticalScroll(rememberScrollState())
                        .padding(vertical = s.gap("xs")),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Stage(t, compact, boardLimit)
                }
                Column(
                    Modifier.weight(1f)
                        .verticalScroll(rememberScrollState())
                        .padding(vertical = s.gap("xs")),
                    verticalArrangement =
                        Arrangement.spacedBy(if (compact) s.gap("xs") else s.gap("l")),
                ) {
                    Inspector(t, chartHeight)
                }
            }
        }
    else
        Column(
            Modifier.fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = s.gap("l"), vertical = s.gap("s")),
            verticalArrangement = Arrangement.spacedBy(s.gap("s")),
        ) {
            Stage(t)
            Inspector(t)
        }
}

@Composable
private fun Stage(
    t: Table,
    compact: Boolean = false,
    boardLimit: Dp = LocalSkin.current.d.num("size.boardMax").dp,
) {
    val s = LocalSkin.current
    val d = s.d
    val p = t.view.positions[t.view.plies.size]
    val v = t.view
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        for (side in listOf(Side.BLACK, Side.WHITE)) {
            val black = side == Side.BLACK
            val active = v.result == null && p.turn == side
            Column(
                Modifier.clickable { t.picker = if (black) 0 else 1 }
                    .padding(vertical = s.gap("xs")),
                horizontalAlignment = if (black) Alignment.Start else Alignment.End,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(s.gap("s")),
                ) {
                    @Composable
                    fun disc() {
                        val mat = "board.disc." + if (black) "black." else "white."
                        Spacer(
                            Modifier.size(22.dp)
                                .clip(CircleShape)
                                .background(
                                    Brush.radialGradient(
                                        listOf(
                                            d.color(mat + "lit"),
                                            d.color(mat + "mid"),
                                            d.color(mat + "core"),
                                        )
                                    )
                                )
                                .border(1.dp, s.c(if (active) "action" else "line"), CircleShape)
                        )
                    }
                    if (black) disc()
                    Text(
                        (if (black) p.blackCount else p.whiteCount).toString(),
                        fontSize =
                            d.num(if (compact) "type.heading.size" else "type.title.size").sp,
                    )
                    if (!black) disc()
                    if (compact)
                        Text(
                            d.seat(t.seat(side), !black && v.black == Seat.Human),
                            fontWeight = FontWeight.SemiBold,
                        )
                }
                if (!compact)
                    Text(
                        d.seat(t.seat(side), !black && v.black == Seat.Human),
                        fontWeight = FontWeight.SemiBold,
                    )
                if (!compact)
                    Caption(
                        if (
                            active && t.seat(side) == Seat.Human && (black || v.black != Seat.Human)
                        )
                            words("play.turn.yours")
                        else words(if (black) "seat.plays_black" else "seat.plays_white")
                    )
            }
        }
    }
    Board(t, Modifier.widthIn(max = boardLimit).fillMaxWidth())
    val observed = positionScore(t)
    val black = observed?.first ?: 0
    val fraction = (.5 + .5 * tanh(black / 2000.0)).toFloat()
    if (observed != null)
        Row(
            Modifier.fillMaxWidth()
                .height(d.num("board.valueBar.height").dp)
                .clip(CircleShape)
                .background(s.c("line"))
        ) {
            Spacer(Modifier.fillMaxWidth(fraction).fillMaxHeight().background(s.c("ink")))
        }
    Row(
        Modifier.fillMaxWidth().padding(vertical = s.gap("s")),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Caption(if (observed == null) d.side(p.turn) else d.lead(black, observed.second))
        Caption(
            words(
                "play.move_number",
                "n" to (t.view.plies.size + if (t.view.result == null) 1 else 0),
            )
        )
    }
    Row(Modifier.fillMaxWidth()) {
        for ((glyph, key) in
            listOf(
                "undo" to "action.undo",
                "branch" to "nav.review",
                "hint" to "action.hint",
                "new" to "action.new",
            )) {
            val enabled =
                when (glyph) {
                    "undo" -> v.undoAt != null
                    "branch" -> v.plies.isNotEmpty()
                    "hint" -> t.turn is Turn.Human && !t.paused
                    else -> true
                }
            Column(
                Modifier.weight(1f)
                    .clickable(enabled) {
                        when (glyph) {
                            "undo" -> t.undo()
                            "branch" -> t.current()
                            "hint" -> t.hints()
                            else -> t.newGame()
                        }
                    }
                    .padding(vertical = s.gap("s")),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Glyph(
                    glyph,
                    s.c(
                        if (!enabled) "faint"
                        else if (glyph == "new" || (glyph == "hint" && t.hint)) "action" else "ink"
                    ),
                )
                Text(
                    words(key),
                    fontSize = d.num("type.caption.size").sp,
                    color = s.c(if (enabled) "ink" else "faint"),
                )
            }
        }
    }
    if ((t.paused || v.black != Seat.Human && v.white != Seat.Human) && v.result == null)
        TextButton(onClick = t::pause) {
            Text(words(if (t.paused) "action.resume" else "action.pause"))
        }
}

private fun positionScore(t: Table): Pair<Int, Boolean>? {
    t.view.result?.blackDiscs?.let {
        return it * 100 to true
    }
    val reply = t.analysis?.reply ?: return null
    val score = reply.value ?: return null
    return (score * if (t.view.positions.last().turn == Side.BLACK) 1 else -1) to reply.exact
}

@Composable
private fun Inspector(t: Table, chartHeight: Dp = 184.dp) {
    val d = t.design
    val s = LocalSkin.current
    if (t.enabled("show_suggestion") || t.hint) {
        val r = t.analysis
        val best = r?.reply?.best
        if (best != null) {
            val flips = t.view.positions.last().legal.find { it.mv == best }?.flips
            Title(
                words("play.suggest", "move" to d.square(best)) +
                    if (flips != null) "，" + words("play.flips", "n" to flips) else "",
                true,
            )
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
        } else if (t.turn is Turn.Engine)
            Caption(words("play.thinking", "name" to d.seat(t.seat(t.view.positions.last().turn))))
    }
    if (t.view.plies.isEmpty() && t.view.result == null) {
        if (t.turn is Turn.Human && t.analysis == null) {
            val side = t.view.positions.last().turn
            Title(d.text("play.opening", "side" to d.side(side)), true)
            Caption(words("play.opening_rule"))
            TextButton(onClick = { t.picker = if (side == Side.BLACK) 1 else 0 }) {
                Text(words("play.switch"))
            }
        }
        return
    }
    if (t.view.plies.any { it.value != null } || t.view.result?.blackDiscs != null)
        Chart(t, chartHeight)
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Title(words("play.moves"))
    }
    if (t.view.plies.isNotEmpty()) {
        val state = rememberLazyListState()
        LaunchedEffect(t.view.plies.size) {
            state.scrollToItem(((t.view.plies.size - 1).coerceAtLeast(0)) / 4)
        }
        LazyColumn(Modifier.fillMaxWidth().heightIn(min = 48.dp, max = 210.dp), state = state) {
            items((t.view.plies.size + 3) / 4) { row ->
                Row {
                    for (n in 0..3) {
                        val j = row * 4 + n
                        if (j < t.view.plies.size)
                            Text(
                                (j + 1).toString() + " " + d.square(t.view.plies[j].mv),
                                Modifier.weight(1f)
                                    .background(
                                        if (t.view.plies.size == j + 1) s.c("actionContainer")
                                        else Color.Transparent,
                                        RoundedCornerShape(6.dp),
                                    )
                                    .clickable { t.current(j) }
                                    .padding(6.dp),
                                fontSize = d.num("type.label.size").sp,
                            )
                        else Spacer(Modifier.weight(1f))
                    }
                }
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
        points.find { it.first == index }?.let { drawCircle(s.c("action"), 4.dp.toPx(), at(it)) }
    }
    Caption(words("play.chart.white"))
}
