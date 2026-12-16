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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.*
import dev.linen.ui.*
import java.util.Locale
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
                        game.opening.uppercase().ifEmpty { words("series.standard") },
                        chevron = true,
                        trailing = {
                            Plain(
                                words(result) +
                                    when (val discs = score.discs) {
                                        null -> " · " + words("series.forfeit")
                                        0 -> ""
                                        else -> " " + abs(discs)
                                    },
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
    val draw = p.opening as? Opening.Xot
    val maxPairs = t.options.openings
    var editing by rememberSaveable(draw != null) { mutableStateOf(false) }
    var seed by remember(draw?.seed) { mutableStateOf(draw?.seed?.toString().orEmpty()) }
    var pairs by remember(draw != null) { mutableStateOf(draw?.pairs?.toString().orEmpty()) }
    var seconds by rememberSaveable { mutableStateOf(p.seconds.toString()) }
    fun number(value: String) = value.takeIf { it.all { c -> c in '0'..'9' } }?.toUIntOrNull()
    val validSeed = draw == null || number(seed) == draw.seed
    val validPairs = draw == null || number(pairs) == draw.pairs
    val validSeconds = number(seconds) == p.seconds
    val pairRange = "1–" + maxPairs
    val timeRange = words("unit.seconds", "n" to "1–" + t.options.maxSeconds)
    BoardPage(
        wide,
        board = { height ->
            val preview = t.options.preview
            val room = if (draw == null) 450.dp else 484.dp
            val limit = if (wide) height - 56.dp else (height - room).coerceAtMost(360.dp)
            Column(
                Modifier.align(Alignment.CenterHorizontally)
                    .widthIn(max = limit.coerceAtLeast(154.dp))
                    .fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Board(t, Modifier.fillMaxWidth(), preview = preview)
                Row(
                    horizontalArrangement = Arrangement.spacedBy(s.gap("s")),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Caption(words(if (draw == null) "series.standard" else "series.preview"))
                    SideDisc(Side.BLACK, 14.dp)
                    Caption(preview.blackCount.toString())
                    SideDisc(Side.WHITE, 14.dp)
                    Caption(preview.whiteCount.toString())
                }
            }
        },
    ) {
        Heading(
            words("series.title"),
            words(if (draw == null) "series.standardHint" else "series.setup"),
        )
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Choice(
                words("series.opening"),
                listOf(
                    ChoiceOption(false, words("series.standard")),
                    ChoiceOption(true, words("series.xot")),
                ),
                draw != null,
                onSelect = t::randomOpening,
            )
            if (draw != null) {
                TextAction(words("series.shuffle"), t::shuffle, refresh = true)
                TextAction(
                    words(if (editing) "action.done" else "series.editSeed"),
                    { editing = !editing },
                    enabled = validSeed,
                )
            }
        }
        if (draw != null) Caption(words("series.xotHint"))
        if (draw != null && editing)
            Field(
                seed,
                words("series.seed"),
                { input ->
                    seed = input
                    number(input)?.let { t.plan = t.plan.copy(opening = draw.copy(seed = it)) }
                },
                Modifier.fillMaxWidth(),
                problem = "0–${UInt.MAX_VALUE}".takeUnless { validSeed },
                help = words("series.seedHint"),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            )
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
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(s.gap("m"))) {
            if (draw != null)
                Field(
                    pairs,
                    words("series.pairs"),
                    { input ->
                        pairs = input
                        number(input)
                            ?.takeIf { it in 1u..maxPairs }
                            ?.let { t.plan = t.plan.copy(opening = draw.copy(pairs = it)) }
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
                    number(input)
                        ?.takeIf { it in 1u..t.options.maxSeconds }
                        ?.let { t.plan = t.plan.copy(seconds = it) }
                },
                Modifier.weight(1f),
                problem = timeRange.takeUnless { validSeconds },
                help = timeRange,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            )
        }
        val total =
            if (validPairs) " · " + words("series.games", "n" to (draw?.pairs ?: 1u) * 2u)
            else ""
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
    val a = d.seat(sv.a)
    val b = d.seat(sv.b, sv.a == Seat.Human)
    fun points(wins: UInt) =
        (wins + sv.draws / 2u).toString() + if (sv.draws % 2u == 1u) ".5" else ""
    fun percent(value: Double) = "%.1f".format(Locale.ROOT, value * 100).removeSuffix(".0") + "%"
    fun margin(value: Double) =
        (if (value > 0) "+" else "") + "%.2f".format(Locale.ROOT, value).trimEnd('0').trimEnd('.')
    Column(verticalArrangement = Arrangement.spacedBy(s.gap("s"))) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(s.gap("s")),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Plain(a, 16.sp, Ink.brand, FontWeight.SemiBold)
                Caption(words("series.first"))
            }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Title(points(sv.wins) + " : " + points(sv.losses), true)
                Caption(words("series.points"))
            }
            Column(Modifier.weight(1f), horizontalAlignment = Alignment.End) {
                Plain(b, 16.sp, Ink.text, FontWeight.Medium)
                Caption(words("series.second"))
            }
        }
        sv.rate?.let { rate ->
            FlowRow(
                Modifier.fillMaxWidth().topHairline(Ink.line).padding(top = s.gap("s")),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                val results =
                    listOf(sv.wins to "series.win", sv.draws to "series.draw", sv.losses to "series.loss")
                Plain(
                    words("series.first") + "  " +
                        results.joinToString("  ") { (n, key) -> n.toString() + " " + d.text(key) },
                    color = Ink.brand,
                )
                Plain(words("series.rate") + " " + percent(rate))
            }
            val paired = sv.paired
            if (paired != null || sv.forfeits > 0u)
                Caption(
                    listOfNotNull(
                            paired?.let {
                                words(
                                    "series.margin_per_game",
                                    "discs" to margin(it.margin),
                                )
                            },
                            words("series.counted", "n" to (paired?.count ?: 0u)),
                        )
                        .joinToString(" · ")
                )
            if (sv.forfeits > 0u) Caption(words("series.forfeits", "n" to sv.forfeits))
            sv.score95?.let {
                Caption(words("series.score95") + " " + percent(it.low) + "–" + percent(it.high))
                Caption(words("series.intervalHint"))
            }
            when (sv.assessment) {
                Assessment.PLAYING, Assessment.FORFEITS -> Unit
                Assessment.ONE_PAIR -> Plain(words("series.one_pair"))
                Assessment.STOPPED -> Plain(words("series.stopped"))
                Assessment.UNCERTAIN -> Plain(words("series.uncertain"))
                Assessment.FIRST, Assessment.SECOND -> {
                    val first = sv.assessment == Assessment.FIRST
                    val seat = words(if (first) "series.first" else "series.second")
                    Plain(words("series.advantage", "seat" to seat))
                }
            }
            if (sv.current == null && paired != null && (paired.aMin != 0uL || paired.bMin != 0uL))
                Caption(words("series.lower", "a" to paired.aMin, "b" to paired.bMin))
        }
        sv.seed?.let { SelectionContainer { Caption(words("series.seed") + " " + it) } }
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            if (sv.current == null)
                ActionButton(words("series.new"), go = true, onClick = t::resetSeries)
            else if (sv.games.size.toUInt() < sv.total)
                TextAction(words("series.finish"), t::finishPair)
            if (sv.games.first().score != null) Files(t, false)
        }
    }
}
