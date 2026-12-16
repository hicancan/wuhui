package top.hicancan.wuhui

import android.content.Context
import androidx.compose.runtime.*
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import java.util.Locale
import kotlin.math.abs
import org.json.JSONObject

internal fun discInteger(discs: Double): Int {
    val magnitude = kotlin.math.floor(kotlin.math.abs(discs) + 0.5).toInt()
    return if (discs < 0) -magnitude else magnitude
}

internal val Interval.proved: Boolean
    get() = lower == upper

internal fun measured(score: Int, range: Interval) =
    (if (range.proved) "" else "≈") + signedDiscs(score)

internal fun candidate(x: MoveEval): String {
    x.score?.let {
        return measured(it, x.interval)
    }
    val (lo, hi) = x.interval
    return when {
        lo == -6400 -> "≤" + signedDiscs(hi)
        hi == 6400 -> "≥" + signedDiscs(lo)
        else -> "${lo / 100}…${hi / 100}"
    }
}

internal fun signedDiscs(centi: Int): String {
    val n = discInteger(centi / 100.0)
    return if (n > 0) "+$n" else n.toString()
}

class Design(ctx: Context) {
    private fun json(ctx: Context, name: String) =
        ctx.assets.open(name).bufferedReader().use { JSONObject(it.readText()) }

    private val words = json(ctx, "strings.json")
    private val tokens = json(ctx, "tokens.json")
    val product = json(ctx, "product.json")
    val wordmark = json(ctx, "wordmark.json")
    private val nums = HashMap<String, Float>()
    private val colors = HashMap<String, Color>()

    private fun item(path: String): Any =
        path.split(".").fold(tokens as Any) { a, k -> (a as JSONObject).get(k) }

    fun text(k: String, vararg args: Pair<String, Any>): String =
        args.fold(words.getString(k)) { v, p ->
            v.replace("{" + p.first + "}", p.second.toString())
        }

    fun num(k: String): Float = nums.getOrPut(k) { (item(k) as Number).toFloat() }

    fun str(k: String) = item(k).toString()

    fun array(k: String) = item(k) as org.json.JSONArray

    fun color(k: String): Color =
        colors.getOrPut(k) {
            val x = str(k).removePrefix("#")
            Color((if (x.length == 6) ("ff" + x) else (x.takeLast(2) + x.take(6))).toLong(16))
        }

    fun seat(s: Seat, second: Boolean = false): String =
        when (s) {
            Seat.Human -> text(if (second) "seat.opponent" else "seat.you")
            is Seat.Remote -> text("seat.remote")
            is Seat.Wuhui ->
                text("seat.wuhui", "level" to text("level." + s.level.name.lowercase()))
        }

    fun square(m: UByte) =
        if (m.toInt() == 64) text("move.pass") else moveName(m).uppercase(Locale.ROOT)

    fun lead(black: Int, exact: Boolean): String {
        val side = if (black > 0) "black" else "white"
        return when {
            black == 0 -> text(if (exact) "play.sure.draw" else "play.lead.even")
            exact -> text("play.sure." + side + "_wins", "discs" to discInteger(abs(black) / 100.0))
            else -> text("play.lead." + side, "discs" to discInteger(abs(black) / 100.0))
        }
    }

    fun result(v: GameView) = result(v.result, v.positions.last())

    fun result(r: GameResult?, p: PositionView): String {
        if (r == null) return ""
        r.forfeit?.let { loss ->
            return text(
                when (loss.cause) {
                    is Fault.Illegal -> "play.over.illegal"
                    is Fault.Timeout -> "play.over.time"
                    is Fault.SeatFailure -> "play.over.failure"
                },
                "side" to side(loss.side),
            )
        }
        return text(
            "play.over." +
                when (r.blackPoints) {
                    1.0 -> "black"
                    0.0 -> "white"
                    else -> "draw"
                },
            "black" to p.blackCount,
            "white" to p.whiteCount,
        )
    }

    fun side(s: Side) = text(if (s == Side.BLACK) "side.black" else "side.white")
}

class Skin(val d: Design, val dark: Boolean) {
    val mode = if (dark) "dark" else "light"

    fun c(k: String) = d.color("color." + mode + "." + k)

    fun b(k: String) = d.color("board." + mode + "." + k)

    fun gap(k: String) = d.num("space." + k).dp
}

val LocalSkin = staticCompositionLocalOf<Skin> { error("Missing theme") }
