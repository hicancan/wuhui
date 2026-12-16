package top.hicancan.wuhui

import android.graphics.Paint
import androidx.compose.animation.core.*
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.*
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.*
import androidx.core.graphics.createBitmap
import kotlin.math.*

private fun finish(d: Design, face: String): ImageBitmap {
    val n = 192
    val r = n * .48f
    val cx = n * .5f
    val cy = n * .48f
    val prefix = "board.disc." + face + "."
    val bitmap = createBitmap(n, n)
    val canvas = android.graphics.Canvas(bitmap)
    val brush = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    val edge = d.num("board.disc.thickness") / d.num("board.disc.diameter") * r
    brush.color = d.color(prefix + "rim").toArgb()
    canvas.drawCircle(cx, cy + edge * .6f, r, brush)
    brush.shader =
        android.graphics.RadialGradient(
            cx - r * .4f,
            cy - r * .52f,
            r * 1.75f,
            intArrayOf(
                d.color(prefix + "lit").toArgb(),
                d.color(prefix + "mid").toArgb(),
                d.color(prefix + "core").toArgb(),
            ),
            null,
            android.graphics.Shader.TileMode.CLAMP,
        )
    canvas.drawCircle(cx, cy, r, brush)
    return bitmap.asImageBitmap()
}

private fun DrawScope.word(
    paint: Paint,
    label: String,
    x: Float,
    y: Float,
    sz: Float,
    color: Color,
) {
    paint.textSize = sz
    paint.color = color.toArgb()
    drawContext.canvas.nativeCanvas.drawText(
        label,
        x,
        y - (paint.ascent() + paint.descent()) / 2f,
        paint,
    )
}

private fun Modifier.felt(s: Skin, coords: Boolean, paint: Paint) = drawWithCache {
    val d = s.d
    val outer = size.width * if (coords) .038f else .007f
    val c = (size.width - 2 * outer) / 8.36f
    val start = outer + .18f * c
    val edge = size.width - 2 * outer
    val rad = CornerRadius(c * d.num("board.frameRadius"))
    val brush =
        Brush.linearGradient(
            listOf(s.b("feltLit"), s.b("felt"), s.b("feltShade")),
            Offset.Zero,
            Offset(size.width, size.height),
        )
    val lines =
        Path().apply {
            for (j in 0..8) {
                val a = start + j * c
                moveTo(a, start)
                lineTo(a, start + 8 * c)
                moveTo(start, a)
                lineTo(start + 8 * c, a)
            }
        }
    val stroke = Stroke(d.num("board.gridLine").dp.toPx())
    val ink = s.b("coord")
    val points =
        d.array("board.starPoints").let { arr ->
            List(arr.length()) { j ->
                val sq = arr.getString(j)
                Offset(start + (sq[0] - 'a' + .5f) * c, start + (sq[1] - '1' + .5f) * c)
            }
        }
    val starR = c * d.num("board.starDiameter") / 2
    onDrawBehind {
        drawRoundRect(s.b("edge"), Offset(outer, outer + 2.5.dp.toPx()), Size(edge, edge), rad)
        drawRoundRect(brush, Offset(outer, outer), Size(edge, edge), rad)
        drawPath(lines, s.b("grid"), style = stroke)
        points.forEach { drawCircle(s.b("star"), starR, it) }
        if (coords)
            for (j in 0..7) {
                word(
                    paint,
                    ('A' + j).toString(),
                    start + (j + .5f) * c,
                    outer * .43f,
                    outer * .78f,
                    ink,
                )
                word(
                    paint,
                    (j + 1).toString(),
                    outer * .43f,
                    start + (j + .5f) * c,
                    outer * .78f,
                    ink,
                )
            }
    }
}

private fun DrawScope.shadow(at: Offset, r: Float, thick: Float) {
    drawCircle(Color.Black.copy(alpha = .16f), r * 1.08f, at + Offset(thick / 2, thick * .9f))
    drawCircle(Color.Black.copy(alpha = .25f), r, at + Offset(0f, thick * .7f))
}

private fun DrawScope.face(at: Offset, r: Float, sprite: ImageBitmap) {
    val px = (r * 2).roundToInt()
    drawImage(
        sprite,
        dstOffset = IntOffset((at.x - r).roundToInt(), (at.y - r).roundToInt()),
        dstSize = IntSize(px, px),
    )
}

@Composable
private fun MovingDisc(
    square: Int,
    last: Int,
    old: Byte,
    stone: Byte,
    cell: Dp,
    origin: Dp,
    mat: Pair<ImageBitmap, ImageBitmap>,
    d: Design,
    reduced: Boolean,
) {
    val placed = square == last
    val p = remember { Animatable(0f) }
    val curve =
        remember(d) {
            val a = d.array("motion.curve.flip")
            CubicBezierEasing(
                a.getDouble(0).toFloat(),
                a.getDouble(1).toFloat(),
                a.getDouble(2).toFloat(),
                a.getDouble(3).toFloat(),
            )
        }
    val ring = max(abs(square % 8 - last % 8), abs(square / 8 - last / 8))
    val tilt =
        remember(square, last) {
            Math.toDegrees(
                    atan2((square / 8 - last / 8).toDouble(), (square % 8 - last % 8).toDouble())
                )
                .toFloat()
        }
    val duration =
        if (reduced) 160 else d.num(if (placed) "motion.place" else "motion.flip").toInt()
    val delay =
        if (reduced || placed) 0
        else (d.num("motion.flipDelay") + d.num("motion.flipStagger") * (ring - 1)).toInt()
    LaunchedEffect(Unit) {
        p.animateTo(1f, tween(duration, delay, easing = if (placed) FastOutSlowInEasing else curve))
    }
    val diameter = d.num("board.disc.diameter")
    val thickness = d.num("board.disc.thickness")
    val lift = d.num("motion.flipLift")
    val mark = d.num("board.marks.lastMove.diameter") / 2
    val opacity = d.num("board.marks.lastMove.opacity")
    val slot =
        Modifier.offset(origin + cell * (square % 8), origin + cell * (square / 8)).size(cell)
    Canvas(slot.graphicsLayer()) {
        shadow(center, size.width * diameter / 2, size.width * thickness)
    }
    Box(
        slot.graphicsLayer {
            val f = p.value
            translationY =
                when {
                    reduced -> 0f
                    placed -> -(1 - f) * 26.dp.toPx()
                    else -> -sin(PI * f).toFloat() * size.width * lift
                }
            rotationZ = if (placed || reduced) 0f else tilt
            alpha = if (placed && reduced) f else 1f
        }
    ) {
        Box(
            Modifier.fillMaxSize().graphicsLayer {
                cameraDistance = 12 * size.width
                rotationY = if (placed || reduced) 0f else 180f * p.value
            }
        ) {
            for (front in if (placed) listOf(false) else listOf(true, false)) {
                val isBlack = (if (front) old else stone).toInt() > 0
                Canvas(
                    Modifier.fillMaxSize().graphicsLayer {
                        val f = p.value
                        alpha =
                            when {
                                placed -> 1f
                                reduced && front -> 1 - f
                                reduced -> f
                                front && f < .5f || !front && f >= .5f -> 1f
                                else -> 0f
                            }
                        rotationZ = if (placed || reduced) 0f else -tilt
                        rotationY = if (!front && !placed && !reduced) 180f else 0f
                    }
                ) {
                    face(center, size.width * diameter / 2, if (isBlack) mat.first else mat.second)
                    if (placed)
                        drawCircle(
                            (if (isBlack) Color.White else Color.Black).copy(alpha = opacity),
                            size.width * mark,
                            center,
                        )
                }
            }
        }
    }
}

@Composable
fun Board(
    t: Table,
    modifier: Modifier = Modifier,
    study: StudyView? = null,
    hidden: Boolean = false,
    play: ((UByte) -> Unit)? = null,
) {
    val s = LocalSkin.current
    val d = s.d
    val v = t.view
    val positions = study?.draft?.positions ?: study?.original?.positions ?: v.positions
    val i =
        when {
            study == null -> positions.lastIndex
            study.draft != null -> positions.lastIndex
            else -> study.at.toInt()
        }
    val p = positions[i]
    val plies = study?.draft?.plies ?: study?.original?.plies ?: v.plies
    val prev = positions.getOrNull(i - if (plies.getOrNull(i - 1)?.mv?.toInt() == 64) 2 else 1)
    val last = p.last?.toInt() ?: -1
    val liveGame = study == null && !t.paused
    val hints = t.analysis?.takeIf { liveGame && t.hint }
    val best =
        t.analysis?.reply?.best?.toInt()?.takeIf {
            liveGame && (t.hint || t.enabled("show_suggestion"))
        }
    val mistake = study?.rows?.find { !hidden && study.draft == null && it.ply.toInt() == i }
    val materials = remember(d) { finish(d, "black") to finish(d, "white") }
    val cells = p.cells
    val view = LocalView.current
    val animate = (liveGame || study?.draft != null) && last in 0..63 && prev != null
    val moving =
        remember(p.position, animate) {
            if (!animate) emptySet()
            else
                cells.indices.filterTo(mutableSetOf()) { n ->
                    cells[n].toInt() != 0 && cells[n] != prev.cells[n]
                }
        }
    val reduced =
        remember(view, p.position) {
            android.provider.Settings.Global.getFloat(
                view.context.contentResolver,
                "animator_duration_scale",
                1f,
            ) == 0f
        }
    LaunchedEffect(p.position) {
        if (animate) {
            if (t.enabled("haptics"))
                view.performHapticFeedback(
                    if (android.os.Build.VERSION.SDK_INT >= 30)
                        android.view.HapticFeedbackConstants.CONFIRM
                    else android.view.HapticFeedbackConstants.VIRTUAL_KEY
                )
            if (t.enabled("sound")) view.playSoundEffect(android.view.SoundEffectConstants.CLICK)
        }
    }
    val showCoords = t.enabled("show_coords")
    val showLegal = t.enabled("show_legal")
    val live = play != null || liveGame && t.turn is Turn.Human
    val paint = remember {
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            textAlign = Paint.Align.CENTER
            typeface =
                android.graphics.Typeface.create(
                    "sans-serif-medium",
                    android.graphics.Typeface.NORMAL,
                )
        }
    }
    BoxWithConstraints(modifier.aspectRatio(1f)) {
        val outer = maxWidth * if (showCoords) .038f else .007f
        val cell = (maxWidth - outer * 2) / 8.36f
        val origin = outer + cell * .18f
        Spacer(Modifier.fillMaxSize().graphicsLayer().felt(s, showCoords, paint))
        Spacer(
            Modifier.fillMaxSize().graphicsLayer().drawWithCache {
                val c = cell.toPx()
                val start = origin.toPx()
                val discR = c * d.num("board.disc.diameter") / 2
                val thick = c * d.num("board.disc.thickness")
                val mover = if (p.turn == Side.BLACK) Color.Black else Color.White
                val values = hints?.moveEvals.orEmpty().associateBy { it.action.toInt() }
                val scores = values.values.mapNotNull { it.score }
                val lo = scores.minOrNull() ?: 0
                val hi = scores.maxOrNull() ?: 0
                val legal = p.legal.mapTo(mutableSetOf()) { it.mv.toInt() }
                val legalR = c * d.num("board.marks.legal.diameter") / 2
                val legalAlpha = d.num("board.marks.legal.opacity")
                val ring = Stroke(c * d.num("board.marks.recommended.ring"))
                val ringOpacity = d.num("board.marks.recommended.ringOpacity")
                val ringR = c * d.num("board.marks.recommended.diameter") / 2
                val heatMin = d.num("board.marks.heat.lightMin")
                val heatMax = d.num("board.marks.heat.lightMax")
                val labels = values.mapValues { (_, e) -> candidate(e) }
                onDrawBehind {
                    cells.forEachIndexed { n, stone ->
                        val cx = start + (n % 8 + .5f) * c
                        val cy = start + (n / 8 + .5f) * c
                        val at = Offset(cx, cy)
                        if (stone.toInt() == 0) {
                            val eval = values[n]
                            if (eval != null) {
                                val ratio =
                                    if (eval.score == null) 0f
                                    else if (hi == lo) 1f
                                    else (eval.score - lo).toFloat() / (hi - lo)
                                drawRect(
                                    Color.White.copy(alpha = heatMin + ratio * (heatMax - heatMin)),
                                    Offset(cx - c / 2, cy - c / 2),
                                    Size(c, c),
                                )
                                val label = labels.getValue(n)
                                word(
                                    paint,
                                    label,
                                    cx,
                                    cy,
                                    c * minOf(.28f, 1.5f / label.length),
                                    Color.White,
                                )
                            } else if (showLegal && n in legal) {
                                if (p.turn == Side.BLACK)
                                    drawCircle(Color.White.copy(alpha = .33f), legalR + 1f, at)
                                drawCircle(mover.copy(alpha = legalAlpha), legalR, at)
                            }
                            if (
                                mistake?.played?.toInt() == n &&
                                    mistake.best != null &&
                                    mistake.best != mistake.played
                            ) {
                                drawCircle(mover.copy(alpha = .2f), discR, at)
                                val q = c * .13f
                                drawLine(
                                    s.c("regret"),
                                    at - Offset(q, q),
                                    at + Offset(q, q),
                                    2.dp.toPx(),
                                )
                                drawLine(
                                    s.c("regret"),
                                    at + Offset(-q, q),
                                    at + Offset(q, -q),
                                    2.dp.toPx(),
                                )
                            }
                            if (best == n || mistake?.best?.toInt() == n)
                                drawCircle(mover.copy(alpha = ringOpacity), ringR, at, style = ring)
                        } else if (n !in moving) {
                            val black = stone.toInt() > 0
                            shadow(at, discR, thick)
                            face(at, discR, if (black) materials.first else materials.second)
                            if (n == last)
                                drawCircle(
                                    (if (black) Color.White else Color.Black).copy(
                                        alpha = d.num("board.marks.lastMove.opacity")
                                    ),
                                    c * d.num("board.marks.lastMove.diameter") / 2,
                                    at,
                                )
                        }
                    }
                }
            }
        )
        for (n in moving) key(p.position, n) {
            MovingDisc(n, last, prev!!.cells[n], cells[n], cell, origin, materials, d, reduced)
        }
        if (live)
            p.legal.forEach { placement ->
                val square = placement.mv
                val n = square.toInt()
                Box(
                    Modifier.offset(origin + cell * (n % 8), origin + cell * (n / 8))
                        .size(cell)
                        .clickable { if (play != null) play(square) else t.place(square) }
                        .semantics {
                            contentDescription = d.square(square)
                            stateDescription = d.text("play.legal", "n" to placement.flips)
                        }
                )
            }
        if (study == null) {
            t.passSide
                ?.takeIf { v.result == null }
                ?.let {
                    val other = if (it == Side.BLACK) Side.WHITE else Side.BLACK
                    Surface(
                        Modifier.align(Alignment.TopCenter).padding(top = s.gap("xl")),
                        shape = RoundedCornerShape(50),
                        tonalElevation = 4.dp,
                    ) {
                        Text(
                            d.text("play.pass", "side" to d.side(it), "other" to d.side(other)),
                            Modifier.padding(s.gap("m")),
                        )
                    }
                }
            if (v.result != null && t.tab == "play")
                Surface(
                    Modifier.align(Alignment.Center),
                    shape = RoundedCornerShape(d.num("radius.card").dp),
                    shadowElevation = 5.dp,
                    color = s.c("surfaceRaised"),
                ) {
                    Column(
                        Modifier.padding(s.gap("xl")),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(d.result(v), fontSize = d.num("type.title.size").sp)
                        Row {
                            TextButton(onClick = { t.current() }) {
                                Text(d.text("play.over.review"))
                            }
                            TextButton(onClick = { t.newGame() }) {
                                Text(d.text("play.over.again"))
                            }
                        }
                    }
                }
        }
    }
}
