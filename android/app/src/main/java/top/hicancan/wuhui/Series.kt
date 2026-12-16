package top.hicancan.wuhui

import android.os.SystemClock
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.unit.dp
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
        SeriesSetup(t)
        return
    }
    BoxWithConstraints(Modifier.fillMaxSize().padding(horizontal = s.gap("l"))) {
        val limit = (maxHeight - 112.dp).coerceIn(148.dp, s.d.num("size.boardMax").dp)
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(s.gap("xl"))) {
            if (wide)
                Column(
                    Modifier.weight(1.25f).verticalScroll(rememberScrollState()),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    SeriesBoard(t, sv, limit)
                }
            LazyColumn(
                Modifier.weight(1f),
                contentPadding = PaddingValues(vertical = s.gap("s")),
                verticalArrangement = Arrangement.spacedBy(s.gap("s")),
            ) {
                if (!wide && sv.current != null) item { SeriesBoard(t, sv, limit) }
                item { Standing(t, sv) }
                if (!wide && sv.current == null) item { SeriesBoard(t, sv, limit) }
                val played = sv.current?.toInt() ?: sv.games.size
                if (played > 0) item { Title(words("series.results")) }
                items(played) { n ->
                    val game = sv.games[n]
                    val score = checkNotNull(game.score)
                    Row(
                        Modifier.fillMaxWidth()
                            .clickable { t.reviewGame(n) }
                            .heightIn(min = s.d.num("size.target").dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(words("review.game", "n" to n + 1))
                        Caption(game.opening.uppercase())
                        Caption(words(if (game.aBlack) "seat.plays_black" else "seat.plays_white"))
                        val result =
                            when (score.points) {
                                1.0 -> "series.win"
                                0.0 -> "series.loss"
                                else -> "series.draw"
                            }
                        Text(
                            words(result) +
                                " " +
                                (score.discs?.toString() ?: words("series.forfeit")) +
                                " ›",
                            color = s.c("action"),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SeriesSetup(t: Table) {
    val s = LocalSkin.current
    val d = s.d
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(s.gap("l")),
        verticalArrangement = Arrangement.spacedBy(s.gap("m")),
    ) {
        Title(words("series.title"), true)
        Caption(words("series.setup"))
        val plan = t.plan
        Row(horizontalArrangement = Arrangement.spacedBy(s.gap("s"))) {
            OutlinedButton(onClick = { t.picker = 2 }) { Text(d.seat(plan.a)) }
            OutlinedButton(onClick = { t.picker = 3 }) {
                Text(d.seat(plan.b, plan.a == Seat.Human))
            }
        }
        Stepper(
            words("series.pairs"),
            plan.pairs.toString(),
            { t.plan = plan.copy(pairs = max(1u, plan.pairs - 1u)) },
            { t.plan = plan.copy(pairs = min(t.options.openings - plan.first, plan.pairs + 1u)) },
        )
        Stepper(
            words("series.per_move"),
            words("unit.seconds", "n" to plan.seconds),
            { t.plan = plan.copy(seconds = max(1u, plan.seconds - 1u)) },
            { t.plan = plan.copy(seconds = min(t.options.maxSeconds, plan.seconds + 1u)) },
        )
        Button(onClick = t::startSeries) {
            Text(words("action.start") + "   " + words("series.games", "n" to plan.pairs * 2u))
        }
    }
}

@Composable
private fun SeriesBoard(t: Table, sv: SeriesView, limit: androidx.compose.ui.unit.Dp) {
    val s = LocalSkin.current
    val d = s.d
    val n = sv.current?.toInt() ?: sv.games.lastIndex
    val firstBlack = sv.games[n].aBlack
    val twoPeople = sv.a == Seat.Human && sv.b == Seat.Human
    Column(
        Modifier.widthIn(max = limit).fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(s.gap("s")),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Caption(words("series.progress", "n" to n + 1, "total" to sv.total))
            t.deadline?.let { Remaining(t, it) }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Caption(
                words("seat.plays_black") + "  " + d.seat(t.view.black, twoPeople && !firstBlack)
            )
            Caption(
                words("seat.plays_white") + "  " + d.seat(t.view.white, twoPeople && firstBlack)
            )
        }
        Board(t, Modifier.fillMaxWidth())
        if (sv.current == null) t.view.result?.let { Caption(d.result(t.view)) }
    }
}

@Composable
private fun Standing(t: Table, sv: SeriesView) {
    val d = t.design
    Column(verticalArrangement = Arrangement.spacedBy(LocalSkin.current.gap("s"))) {
        Title(
            words(
                "seat.versus",
                "first" to d.seat(sv.a),
                "second" to d.seat(sv.b, sv.a == Seat.Human),
            )
        )
        Title(
            sv.wins.toString() +
                " " +
                words("series.win") +
                "   " +
                sv.draws +
                " " +
                words("series.draw") +
                "   " +
                sv.losses +
                " " +
                words("series.loss")
        )
        Caption(words("series.perspective"))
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
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            if (sv.current == null)
                OutlinedButton(onClick = t::resetSeries) { Text(words("series.new")) }
            else if (sv.games.size.toUInt() < sv.total)
                OutlinedButton(onClick = t::finishPair) { Text(words("series.finish")) }
            Spacer(Modifier.weight(1f))
            if (sv.games.first().score != null) Files(t, false)
        }
    }
}

@Composable
private fun Stepper(k: String, value: String, less: () -> Unit, more: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(k, Modifier.weight(1f))
        TextButton(onClick = less) { Text("−") }
        Text(value)
        TextButton(onClick = more) { Text("+") }
    }
}
