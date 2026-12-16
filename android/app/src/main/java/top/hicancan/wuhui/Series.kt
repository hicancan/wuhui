package top.hicancan.wuhui

import android.os.SystemClock
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.*
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.*
import dev.linen.ui.*
import kotlin.math.*
import kotlinx.coroutines.delay

@Composable
private fun Remaining(t: Table, deadline: Long) {
    var ms by remember(deadline) { mutableLongStateOf(deadline - SystemClock.elapsedRealtime()) }
    LaunchedEffect(deadline) {
        while (ms > 0) {
            delay(100)
            ms = deadline - SystemClock.elapsedRealtime()
        }
    }
    Caption(
        words(
            "play.over.clock",
            "side" to t.design.side(t.view.positions.last().turn),
            "seconds" to "%.1f".format(max(0L, ms) / 1000.0),
        )
    )
}

@Composable
fun SeriesPage(t: Table, wide: Boolean) {
    val s = LocalSkin.current
    val sv = t.standing
    if (sv == null) {
        SeriesSetup(t, wide)
        return
    }
    val played = sv.current?.toInt() ?: sv.games.size
    BoxWithConstraints(Modifier.fillMaxSize().padding(horizontal = s.gap("l"))) {
        val compact = wide && maxHeight < 430.dp
        val limit =
            (maxHeight - if (compact) 16.dp else 116.dp).coerceIn(
                180.dp,
                s.d.num("size.boardMax").dp,
            )
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(s.gap("xl"))) {
            if (wide)
                Column(
                    Modifier.weight(1.25f)
                        .verticalScroll(rememberScrollState())
                        .padding(vertical = s.gap("s")),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    if (!compact) SeriesStatus(t, sv)
                    Board(t, Modifier.widthIn(max = limit).fillMaxWidth())
                }
            LazyColumn(
                Modifier.weight(1f),
                contentPadding = PaddingValues(vertical = s.gap("s")),
                verticalArrangement = Arrangement.spacedBy(s.gap("s")),
            ) {
                val summaryFirst = !wide && sv.current == null
                if (summaryFirst) item { Standing(t, sv) }
                if (!wide || compact) item { SeriesStatus(t, sv) }
                if (!wide) item { Board(t, Modifier.fillMaxWidth()) }
                if (!summaryFirst) item { Standing(t, sv) }
                if (played > 0) item { Title(words("series.results")) }
                items(played) { n ->
                    val game = sv.games[n]
                    val score = checkNotNull(game.score)
                    val result =
                        when (score.points) {
                            1.0 -> "series.win"
                            0.0 -> "series.loss"
                            else -> "series.draw"
                        }
                    val desc =
                        words("review.game", "n" to n + 1) +
                            " · " +
                            words(if (game.aBlack) "seat.plays_black" else "seat.plays_white")
                    KeyRow(
                        null,
                        desc,
                        game.opening.uppercase(),
                        chevron = true,
                        trailing = {
                            Plain(
                                words(result) +
                                    " " +
                                    (score.discs?.let { abs(it).toString() }
                                        ?: words("series.forfeit")),
                                color = Ink.text,
                            )
                        },
                        onClick = { t.reviewGame(n) },
                    )
                }
            }
        }
    }
}

@Composable
private fun SeriesSetup(t: Table, wide: Boolean) {
    val s = LocalSkin.current
    val d = s.d
    val p = t.plan
    val maxPairs = t.options.openings
    var seed by remember { mutableStateOf(p.seed.toString()) }
    var pairs by rememberSaveable { mutableStateOf(p.pairs.toString()) }
    var seconds by rememberSaveable { mutableStateOf(p.seconds.toString()) }
    fun number(value: String) = value.takeIf { it.all { c -> c in '0'..'9' } }?.toUIntOrNull()
    val validSeed = number(seed) == p.seed
    val validPairs = pairs.toUIntOrNull()?.let { it in 1u..maxPairs } == true
    val validSeconds = seconds.toUIntOrNull()?.let { it in 1u..t.options.maxSeconds } == true
    val pairRange = "1–" + maxPairs
    val timeRange = words("unit.seconds", "n" to "1–" + t.options.maxSeconds)
    BoardPage(
        wide,
        board = { height ->
            val preview = t.options.preview
            val limit = if (wide) height - 56.dp else (height - 512.dp).coerceAtMost(360.dp)
            Column(
                Modifier.align(Alignment.CenterHorizontally)
                    .widthIn(max = limit.coerceAtLeast(154.dp))
                    .fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Board(t, Modifier.fillMaxWidth(), preview = preview)
                Caption(
                    words("series.preview") +
                        " · " +
                        words("play.turn.side", "side" to d.side(preview.turn))
                )
            }
        },
    ) {
        Heading(words("series.title"), words("series.setup"))
        Column {
            for ((i, seat) in listOf(p.a, p.b).withIndex()) {
                val black = i == 0
                KeyRow(
                    null,
                    d.seat(seat, !black && p.a == Seat.Human),
                    note = if (seat is Seat.Remote) seat.url else null,
                    leading = { SideDisc(if (black) Side.BLACK else Side.WHITE, 21.dp) },
                    trailing = {
                        Caption(
                            words(
                                "series.firstColor",
                                "side" to
                                    words(if (black) "seat.plays_black" else "seat.plays_white"),
                            )
                        )
                    },
                    chevron = true,
                    onClick = { t.picker = i + 2 },
                )
            }
        }
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(s.gap("m")),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Field(
                seed,
                words("series.seed"),
                { input ->
                    seed = input
                    number(input)?.let { t.plan = t.plan.copy(seed = it) }
                },
                Modifier.weight(1f),
                problem = "0–${UInt.MAX_VALUE}".takeUnless { validSeed },
                help = words("series.seedHint"),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            )
            TextAction(
                words("series.shuffle"),
                {
                    t.shuffle()
                    seed = t.plan.seed.toString()
                },
                refresh = true,
            )
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(s.gap("m"))) {
            Field(
                pairs,
                words("series.pairs"),
                { input ->
                    pairs = input
                    input
                        .toUIntOrNull()
                        ?.takeIf { it in 1u..maxPairs }
                        ?.let { t.plan = t.plan.copy(pairs = it) }
                },
                Modifier.weight(1f),
                problem = pairRange.takeUnless { validPairs },
                help = pairRange,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            )
            Field(
                seconds,
                words("series.per_move"),
                { input ->
                    seconds = input
                    input
                        .toUIntOrNull()
                        ?.takeIf { it in 1u..t.options.maxSeconds }
                        ?.let { t.plan = t.plan.copy(seconds = it) }
                },
                Modifier.weight(1f),
                problem = timeRange.takeUnless { validSeconds },
                help = timeRange,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            )
        }
        val total = if (validPairs) " · " + words("series.games", "n" to p.pairs * 2u) else ""
        ActionButton(
            words("series.start") + total,
            true,
            Modifier.fillMaxWidth(),
            enabled = validSeed && validPairs && validSeconds,
            onClick = t::startSeries,
        )
    }
}

@Composable
private fun SeriesStatus(t: Table, sv: SeriesView) {
    val n = sv.current?.toInt() ?: sv.games.lastIndex
    Column(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Caption(words("series.progress", "n" to n + 1, "total" to sv.total))
            t.deadline?.takeIf { sv.current != null }?.let { Remaining(t, it) }
        }
        Players(t, sv.games[n].aBlack)
        if (sv.current == null) t.view.result?.let { Caption(t.design.result(t.view)) }
    }
}

@Composable
private fun Standing(t: Table, sv: SeriesView) {
    val d = t.design
    val s = LocalSkin.current
    Column(verticalArrangement = Arrangement.spacedBy(s.gap("s"))) {
        Title(
            words(
                "seat.versus",
                "first" to d.seat(sv.a),
                "second" to d.seat(sv.b, sv.a == Seat.Human),
            )
        )
        SelectionContainer { Caption(words("series.seed") + " " + sv.seed) }
        val results =
            listOf(sv.wins to "series.win", sv.draws to "series.draw", sv.losses to "series.loss")
        val scores = results.map { (n, key) -> n.toString() + " " + d.text(key) }
        if (sv.wins + sv.draws + sv.losses > 0u) {
            Title(scores.joinToString("   "), true)
            if (results.count { it.first > 0u } > 1)
                SegmentedBar(
                    listOf(
                        ProgressSegment(sv.wins.toInt(), Ink.brand, scores[0]),
                        ProgressSegment(sv.draws.toInt(), Ink.line, scores[1]),
                        ProgressSegment(sv.losses.toInt(), Ink.muted, scores[2]),
                    )
                )
            Caption(words("series.perspective"))
        }
        sv.paired?.let { p ->
            Caption(
                words("series.margin_per_game", "discs" to "%.2f".format(p.margin)) +
                    " · " +
                    words("series.counted", "n" to p.count)
            )
            if (p.aMin > 0uL)
                Caption(words("series.lower", "seat" to words("series.first"), "n" to p.aMin))
            if (p.bMin > 0uL)
                Caption(words("series.lower", "seat" to words("series.second"), "n" to p.bMin))
        }
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            if (sv.current == null)
                ActionButton(words("series.new"), go = true, onClick = t::resetSeries)
            else if (sv.games.size.toUInt() < sv.total)
                TextAction(words("series.finish"), t::finishPair)
            if (sv.games.first().score != null) Files(t, false)
        }
    }
}
