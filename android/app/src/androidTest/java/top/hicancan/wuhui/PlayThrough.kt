package top.hicancan.wuhui

import android.app.Instrumentation
import android.content.Intent
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.*
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PlayThrough {
    private val SeriesPlan.draw
        get() = opening as Opening.Xot

    private val inst = InstrumentationRegistry.getInstrumentation()
    private val args = InstrumentationRegistry.getArguments()
    private val device = UiDevice.getInstance(inst)
    private lateinit var screen: ActivityScenario<MainActivity>

    private fun <R> onTable(f: (Table) -> R): R {
        var result: Result<R>? = null
        screen.onActivity { result = runCatching { f(it.table) } }
        return result!!.getOrThrow()
    }

    private fun until(ms: Long = 15000, f: () -> Boolean) {
        val end = android.os.SystemClock.elapsedRealtime() + ms
        while (!f()) {
            check(android.os.SystemClock.elapsedRealtime() < end) {
                "Timed out waiting for the table"
            }
            Thread.sleep(45)
        }
    }

    private fun shot(name: String, settle: Long = 220) {
        if (args.getString("capture") != "true") return
        Thread.sleep(settle)
        val folder = File(inst.targetContext.filesDir, "acceptance").apply { mkdirs() }
        val fd = inst.uiAutomation.executeShellCommand("screencap -p")
        android.os.ParcelFileDescriptor.AutoCloseInputStream(fd).use { source ->
            File(folder, name + ".png").outputStream().use { sink ->
                check(source.copyTo(sink) > 1024)
            }
        }
    }

    private fun two(name: String) {
        for (k in listOf("light", "dark")) {
            onTable { it.themeTo(k) }
            shot(name + "-" + k)
        }
    }

    private fun tap(selector: BySelector, ms: Long = 6000) {
        until(ms) {
            try {
                val point = device.findObject(selector)?.visibleCenter
                point != null && device.click(point.x, point.y)
            } catch (_: StaleObjectException) {
                false
            }
        }
    }

    private fun tapLegal() {
        val legal = onTable { t ->
            (t.turn as? Turn.Human)?.legal?.firstOrNull()?.let { t.design.square(it) }
        }
        if (legal != null) {
            val node = device.wait(Until.findObject(By.desc(legal)), 3000)
            if (node != null)
                try {
                    node.click()
                } catch (_: StaleObjectException) {
                    /* The semantics tree changed between lookup and tap. */
                }
        }
    }

    private fun record(label: String) {
        onTable { t ->
            val v = t.view
            assertTrue(v.positions.last().terminal)
            assertNull(v.result!!.forfeit)
            assertNotNull(v.result.blackDiscs)
            val p = v.positions.last()
            File(inst.targetContext.filesDir, label + ".games").writeBytes(t.bytes())
            println(
                label +
                    " " +
                    v.plies.size +
                    " plies " +
                    p.blackCount +
                    ":" +
                    p.whiteCount +
                    " pass=" +
                    v.plies.count { it.mv.toInt() == 64 }
            )
        }
    }

    @Test
    fun physicalGames() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable {
                it.select(0, Seat.Human)
                it.select(1, Seat.Wuhui(Level.EXPERT))
                it.newGame()
                it.themeTo("light")
            }
            until { onTable { it.turn is Turn.Human } }
            shot("opening")
            val seat = onTable { it.design.seat(it.view.white) }
            tap(By.text(seat))
            two("seat")
            val novice = onTable { it.design.seat(Seat.Wuhui(Level.NOVICE)) }
            tap(By.text(novice))
            repeat(8) {
                until { onTable { it.turn is Turn.Human } }
                val before = onTable { it.view.plies.size }
                until {
                    if (onTable { it.view.plies.size <= before }) tapLegal()
                    onTable { it.view.plies.size > before }
                }
            }
            until { onTable { it.turn is Turn.Human } }
            two("play")
            device.setOrientationLeft()
            Thread.sleep(550)
            shot("landscape")
            device.setOrientationNatural()
            Thread.sleep(550)
            onTable { it.hints() }
            until { onTable { it.analysis?.moveEvals?.isNotEmpty() == true } }
            two("hint")
            onTable { it.hints() }
            val end = android.os.SystemClock.elapsedRealtime() + 180000
            while (!onTable { it.view.result != null }) {
                check(android.os.SystemClock.elapsedRealtime() < end)
                tapLegal()
                Thread.sleep(75)
            }
            record("person-wuhui")
            two("ending")
            onTable { it.current() }
            until { onTable { !it.loading && it.review != null && !it.auditing } }
            two("review")
            val section = onTable { it.design.text("review.decisions") }
            repeat(8) {
                if (!device.hasObject(By.text(section)))
                    device.swipe(
                        device.displayWidth / 2,
                        device.displayHeight * 3 / 4,
                        device.displayWidth / 2,
                        device.displayHeight / 3,
                        20,
                    )
            }
            two("review-losses")
            val lastRow = onTable { t ->
                t.review!!
                    .rows
                    .last { it.regret > 0 }
                    .let { row ->
                        t.design.text(
                            "review.position",
                            "n" to row.ply.toInt() + 1,
                            "move" to t.design.square(row.played),
                        )
                    }
            }
            until {
                if (!device.hasObject(By.text(lastRow)))
                    device.swipe(
                        device.displayWidth / 2,
                        device.displayHeight * 3 / 4,
                        device.displayWidth / 2,
                        device.displayHeight / 3,
                        18,
                    )
                device.hasObject(By.text(lastRow))
            }
            device.swipe(
                device.displayWidth / 2,
                device.displayHeight * 3 / 4,
                device.displayWidth / 2,
                device.displayHeight / 3,
                18,
            )
            Thread.sleep(200)
            val rowBottom = device.findObject(By.text(lastRow)).visibleBounds.bottom
            val navTop =
                device
                    .findObject(By.text(onTable { it.design.text("nav.settings") }))
                    .visibleBounds
                    .top
            check(rowBottom < navTop)
            println("last-row bottom=" + rowBottom + " nav-label top=" + navTop)
            two("review-bottom")
            if (device.displayWidth < device.displayHeight) {
                val back = By.text(onTable { it.design.text("review.backToList") })
                val row = By.text(lastRow)
                for (system in listOf(false, true)) {
                    tap(row)
                    until { device.hasObject(back) && !device.hasObject(row) }
                    if (system) device.pressBack() else tap(back)
                    until { device.hasObject(row) && !device.hasObject(back) }
                    device.waitForIdle()
                    assertEquals(rowBottom, device.findObject(row).visibleBounds.bottom)
                }
            }
            onTable { it.navigate("settings") }
            two("settings")
        } finally {
            device.unfreezeRotation()
            screen.close()
        }
    }

    @Test
    fun nativePair() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable {
                it.navigate("play")
                it.newGame()
                it.select(1, Seat.Wuhui(Level.CASUAL))
                it.select(0, Seat.Wuhui(Level.NOVICE))
            }
            until(180000) { onTable { it.view.result != null } }
            record("wuhui-wuhui")
            device.setOrientationLeft()
            Thread.sleep(650)
            shot("ending-landscape")
            device.setOrientationNatural()
        } finally {
            device.unfreezeRotation()
            screen.close()
        }
    }

    @Test
    fun switchSeatsDuringPlay() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val d = onTable { t ->
                t.select(0, Seat.Human)
                t.select(1, Seat.Human)
                t.newGame()
                t.design
            }
            for (side in listOf(Side.BLACK, Side.WHITE)) {
                tapLegal()
                until { onTable { it.view.positions.last().turn != side } }
                val before = onTable { it.view }
                val human = d.seat(Seat.Human, side == Side.WHITE)
                val master = Seat.Wuhui(Level.MASTER)
                tap(By.text(human))
                tap(By.text(d.seat(master)))
                until { onTable { it.seat(side) == master } }
                shot("switch-" + side.name.lowercase())
                tap(By.text(d.seat(master)))
                tap(By.text(human))
                until { onTable { it.seat(side) == Seat.Human } }
                onTable {
                    assertEquals(before.positions, it.view.positions)
                    assertEquals(before.plies, it.view.plies)
                    assertTrue(it.turn is Turn.Human)
                }
            }
        } finally {
            screen.close()
        }
    }

    @Test
    fun turnLifecycle() {
        assertEquals(listOf(-2, 2, 0, 0), listOf(-1.5, 1.5, -.01, 0.0).map(::discInteger))
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable { t ->
                t.newGame()
                t.select(0, Seat.Wuhui(Level.MASTER))
                t.newGame()
                t.select(0, Seat.Human)
            }
            Thread.sleep(350)
            assertEquals(0, onTable { it.view.plies.size })
            onTable { t ->
                t.select(1, Seat.Human)
                t.place((t.turn as Turn.Human).legal.first())
            }
            val position = onTable { it.view.positions.last().position }
            val record = onTable { it.bytes() }
            onTable { t ->
                t.place((t.turn as Turn.Human).legal.first())
                t.undo()
            }
            assertEquals(position, onTable { it.view.positions.last().position })
            onTable { it.load(record) }
            Thread.sleep(500)
            assertEquals(position, onTable { it.view.positions.last().position })
            assertEquals(1, onTable { it.view.plies.size })
            onTable {
                it.navigate("play")
                it.current(0)
            }
            until { onTable { it.tab == "review" && it.review?.at == 0u } }
            onTable { it.navigate("play") }
            assertEquals(1, onTable { it.view.plies.size })
            onTable { it.undo() }
            assertEquals(0, onTable { it.view.plies.size })
        } finally {
            screen.close()
        }
    }

    @Test
    fun replayTwoFutures() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable { t ->
                t.newGame()
                t.select(0, Seat.Human)
                t.select(1, Seat.Human)
                t.diagram("OOOOOXXOOOOOXXXOOOOXXXOXX-XOXXO--XOXOOX-XOXXXXXXOOOOOOXX-OO-XXXX X")
                t.practiceHere()
                for (mv in listOf(25, 32, 56, 39, 59, 31)) t.place(mv.toUByte())
                assertEquals(-6, t.view.result?.blackDiscs)
                t.current()
            }
            until { onTable { it.review?.original?.result?.blackDiscs == -6 && !it.auditing } }
            onTable {
                if (it.review?.draft != null) it.act(StudyAction.Return)
                it.act(StudyAction.Seek(4u))
                val v = it.review!!
                assertEquals(4u, v.lastChance)
                assertEquals(2u, v.previousLoss)
                assertEquals(0u, v.largest)
                assertEquals(1200, v.rows.single { row -> row.ply == 4u }.regret)
            }
            two("study")
            val d = onTable { it.design }
            val shown = onTable { it.studyFile to it.review!!.at }
            tap(By.text(d.text("review.library")))
            until { device.hasObject(By.text(d.text("review.current"))) }
            device.pressBack()
            until { !device.hasObject(By.text(d.text("review.current"))) }
            assertEquals(shown, onTable { it.studyFile to it.review!!.at })
            tap(By.desc("H4"))
            until { onTable { it.review?.draft?.plies?.size == 2 } }
            assertEquals(64.toUByte(), onTable { it.review!!.draft!!.plies.last().mv })
            shot("variation-pass", 700)
            val original = onTable { it.studyFile!! }
            val bytes = onTable { it.bytes() }
            onTable { it.load(bytes) }
            until { onTable { it.studyFile != original && it.review?.draft?.plies?.size == 2 } }
            val puzzle = onTable { it.studyFile!! }
            tap(By.desc("D8"))
            until { onTable { it.review?.draft?.result?.blackDiscs == 6 } }
            shot("variation-win", 720)
            val kept = onTable { t ->
                assertEquals(-6, t.review!!.original.result?.blackDiscs)
                assertEquals(-6, t.view.result?.blackDiscs)
                t.act(StudyAction.Keep)
                t.bytes()
            }
            onTable { it.load(kept) }
            until { onTable { it.studyFile != puzzle && it.review?.saved?.size == 1 } }
            // The same incoming question reopens our answer, even after opening another file.
            onTable { it.load(bytes) }
            until { onTable { it.studyFile == puzzle } }
            onTable { t ->
                assertNull(t.review!!.draft)
                assertEquals(4u, t.review!!.at)
                assertEquals(1, t.review!!.saved.size)
                t.act(StudyAction.Revisit(0u))
                assertEquals(6, t.review!!.draft!!.result?.blackDiscs)
                t.act(StudyAction.Return)
                t.navigate("play")
                assertEquals(-6, t.view.result?.blackDiscs)
                t.current()
            }
            until { onTable { it.studyFile == original && it.review?.draft?.plies?.size == 2 } }
        } finally {
            screen.close()
        }
    }

    @Test
    fun libraryAndSettings() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val d = onTable { it.design }
            val practice = onTable { it.view.positions.last().position }
            val legal = onTable { it.enabled("show_legal") }
            tap(By.text(d.text("nav.settings")))
            tap(By.text(d.text("settings.show_legal")))
            until { onTable { it.enabled("show_legal") != legal } }
            tap(By.text(d.text("settings.show_legal")))
            until { onTable { it.enabled("show_legal") == legal } }
            val destination = AtomicReference<String?>()
            val links =
                object : Instrumentation.ActivityMonitor() {
                    override fun onStartActivity(intent: Intent): Instrumentation.ActivityResult? {
                        if (intent.action != Intent.ACTION_VIEW) return null
                        destination.set(intent.dataString)
                        return Instrumentation.ActivityResult(0, null)
                    }
                }
            inst.addMonitor(links)
            try {
                val clients = By.text(d.text("settings.other_clients"))
                until {
                    if (!device.hasObject(clients))
                        device.swipe(
                            device.displayWidth / 2,
                            device.displayHeight * 3 / 4,
                            device.displayWidth / 2,
                            device.displayHeight / 3,
                            20,
                        )
                    device.hasObject(clients)
                }
                shot("settings-bottom")
                tap(clients)
                until { destination.get() != null }
                assertEquals(
                    d.product.getString("origin") + "/download/",
                    destination.getAndSet(null),
                )
                tap(By.text(d.text("settings.integration")))
                until { destination.get() != null }
                assertEquals(d.product.getString("origin") + "/protocol/", destination.get())
            } finally {
                inst.removeMonitor(links)
            }
            val diagram = "OOOOOXXOOOOOXXXOOOOXXXOXX-XOXXO--XOXOOX-XOXXXXXXOOOOOOXX-OO-XXXX X"
            val before = onTable {
                it.diagram(diagram)
                it.studyFile
            }
            tap(By.text(d.text("review.library")))
            tap(By.text(d.text("review.paste")))
            val input = By.clazz("android.widget.EditText")
            until { device.hasObject(input) }
            device.findObject(input).text = "X"
            tap(By.text(d.text("review.open")))
            until { device.hasObject(By.text(d.text("review.invalid"))) }
            assertEquals(before, onTable { it.studyFile })
            device.findObject(input).text = diagram
            until { device.findObject(input)?.text == diagram }
            shot("library")
            tap(By.text(d.text("review.open")))
            until {
                onTable { it.studyFile != before && it.review?.original?.plies?.isEmpty() == true }
            }
            tap(By.text(d.text("nav.play")))
            until { onTable { it.tab == "play" } }
            assertEquals(practice, onTable { it.view.positions.last().position })
        } finally {
            screen.close()
        }
    }

    @Test
    fun seriesSetup() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val d = onTable { it.design }
            tap(By.text(d.text("nav.series")))
            until { device.hasObject(By.text(d.text("series.standardHint"))) }
            onTable { t ->
                assertNull(t.standing)
                assertNull(t.deadline)
                assertEquals(seriesOptions(null), t.options)
                assertEquals(60u, t.options.preview.empties)
            }
            assertFalse(device.hasObject(By.desc(d.text("series.pairs"))))
            assertFalse(device.hasObject(By.text(d.text("series.shuffle"))))
            assertFalse(device.hasObject(By.text(d.text("series.editSeed"))))
            two("series-standard")
            tap(By.text(d.text("series.xot")))
            until { device.hasObject(By.text(d.text("series.preview"))) }
            assertFalse(device.hasObject(By.desc(d.text("series.seed"))))
            assertEquals(52u, onTable { it.options.preview.empties })
            shot("series-random")
            tap(By.text(d.text("series.editSeed")))
            val seed = By.clazz("android.widget.EditText")
            until { device.hasObject(By.desc(d.text("series.seed"))) }
            fun edit(value: String) {
                device.findObject(seed).text = value
                until { device.findObject(seed)?.text == value }
            }
            edit("0")
            until { onTable { it.plan.draw.seed == 0u && it.options.preview == seriesOptions(0u).preview } }
            edit("4294967295")
            until { onTable { it.plan.draw.seed == UInt.MAX_VALUE } }
            edit("4294967296")
            until { device.hasObject(By.text("0–4294967295")) }
            assertEquals(UInt.MAX_VALUE, onTable { it.plan.draw.seed })
            edit("42")
            until { onTable { it.options.preview == seriesOptions(42u).preview } }
            two("series-setup")
            tap(By.text(d.text("action.done")))
            until { !device.hasObject(By.desc(d.text("series.seed"))) }
            fun pairs(value: String) = By.clazz("android.widget.EditText").text(value)
            val twoGames = By.textContains(d.text("series.games", "n" to 2))
            until { device.hasObject(pairs("1")) && device.hasObject(twoGames) }
            val position = device.findObject(twoGames).visibleCenter
            device.findObject(pairs("1")).text = "0"
            until { device.hasObject(pairs("0")) }
            shot("invalid-pairs")
            // Exercise the button's touch target even when disabled and no longer focusable.
            assertTrue(device.click(position.x, position.y))
            device.waitForIdle()
            assertNull(onTable { it.standing })
            assertEquals(1u, onTable { it.plan.draw.pairs })
            device.findObject(pairs("0")).text = "2"
            until { onTable { it.plan.draw.pairs == 2u } }
            onTable { t ->
                t.select(2, Seat.Human)
                t.select(3, Seat.Human)
            }
            val chosen = onTable { it.options }
            tap(By.text(d.text("series.standard")))
            until { onTable { it.plan.opening == Opening.Standard } }
            assertEquals(chosen.plan.copy(opening = Opening.Standard), onTable { it.plan })
            tap(By.text(d.text("series.xot")))
            until { onTable { it.options == chosen } }
            tap(By.text(d.text("series.shuffle")))
            until { onTable { it.plan.draw.seed != chosen.plan.draw.seed } }
            onTable { t ->
                assertNotEquals(chosen.preview.position, t.options.preview.position)
                assertEquals(chosen.plan, t.plan.copy(opening = t.plan.draw.copy(seed = 42u)))
                assertEquals(seriesOptions(t.plan.draw.seed).preview, t.options.preview)
            }
            tap(By.text(d.text("series.editSeed")))
            until { device.hasObject(By.desc(d.text("series.seed"))) }
            edit("42")
            until { onTable { it.options == chosen } }
            tap(By.text(d.text("action.done")))
            val start = By.textContains(d.text("series.games", "n" to 4))
            until {
                if (!device.hasObject(start))
                    device.swipe(
                        device.displayWidth / 2,
                        device.displayHeight * 3 / 4,
                        device.displayWidth / 2,
                        device.displayHeight / 3,
                        20,
                    )
                device.hasObject(start)
            }
            tap(start)
            until { onTable { it.standing?.total == 4u } }
            onTable { t ->
                assertEquals(t.options.preview.position, t.view.positions.last().position)
                assertEquals(42u, t.standing!!.seed)
                assertTrue(t.standing!!.games.first().aBlack)
                assertFalse(t.standing!!.games.last().aBlack)
            }
        } finally {
            screen.close()
        }
    }

    @Test
    fun dispatchClock() {
        val plan =
            seriesOptions(42u)
                .plan.copy(a = Seat.Human, b = Seat.Human, seconds = 1u, opening = Opening.Xot(42u, 2u))
        Series(plan).use { series ->
            series.game().use { game ->
                Thread.sleep(1100)
                val before = checkNotNull(game.view().clocks)
                assertNull(before.running)
                assertNull(before.limitMs)
                val t = game.turn() as Turn.Human
                val live = checkNotNull(game.view().clocks)
                assertEquals(Side.BLACK, live.running)
                assertTrue(checkNotNull(live.limitMs) in 1uL..1000uL)
                game.play(t.ticket, Reply(t.legal.first(), null, null, false))
                assertNull(game.view().clocks!!.running)
                Thread.sleep(1100)
                game.fail((game.turn() as Turn.Human).ticket)
            }
            checkNotNull(series.nextGame()).use { game ->
                assertNull(game.view().clocks!!.limitMs)
                game.fail((game.turn() as Turn.Human).ticket)
            }
            checkNotNull(series.nextGame()).use { game ->
                assertNull(game.view().clocks!!.running)
                val openings = series.view().games.map { it.opening }
                assertEquals(
                    List(2) { "f5f6e6d6c5g4g5e3" } + List(2) { "f5f4g3g6f3f6g5d6" },
                    openings,
                )
            }
        }
    }

    @Test
    fun stalledDisplayDoesNotForfeitAReply() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable {
                it.navigate("series")
                it.plan =
                    seriesOptions(42u)
                        .plan.copy(a = Seat.Human, b = Seat.Wuhui(Level.NOVICE), seconds = 1u)
                it.startSeries()
            }
            until { onTable { it.turn is Turn.Human } }
            onTable {
                it.place((it.turn as Turn.Human).legal.first())
                assertTrue(it.turn is Turn.Engine)
                // Block only the Android main thread, longer than the entire allowance.
                Thread.sleep(1300)
            }
            until { onTable { it.turn is Turn.Human || it.standing!!.current != 0u } }
            onTable {
                assertEquals(0u, it.standing!!.current)
                assertNull(it.view.result)
                assertEquals(10, it.view.plies.size)
            }
        } finally {
            screen.close()
        }
    }

    @Test
    fun pairedGames() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val original = onTable {
                it.navigate("play")
                it.view.plies
            }
            onTable {
                it.navigate("series")
                assertEquals(seriesOptions(null).plan, it.plan)
                it.startSeries()
                assertNull(it.standing!!.seed)
                assertNull(it.standing!!.rate)
                assertEquals(Assessment.PLAYING, it.standing!!.assessment)
                assertNull(it.turn)
                assertNull(it.deadline)
                assertNull(it.view.clocks!!.running)
            }
            two("series")
            until(240000) { onTable { it.standing?.current == null } }
            onTable {
                val games = it.standing!!.games
                assertNull(it.standing!!.seed)
                assertTrue(games.all { g -> g.opening.isEmpty() })
                assertEquals(listOf(true, false), games.map { g -> g.aBlack })
                assertEquals(Assessment.ONE_PAIR, it.standing!!.assessment)
                assertNull(it.standing!!.score95)
                assertEquals(games.map { g -> g.score!!.points }.average(), it.standing!!.rate!!, 0.0)
                val margins = games.map { g -> checkNotNull(g.score?.discs) }
                val paired = checkNotNull(it.standing!!.paired)
                val net = margins.sum()
                assertEquals(2, margins.size)
                assertEquals(1u, paired.count)
                assertEquals(net / 2.0, paired.margin, 0.0)
                assertEquals(maxOf(0, -net).toULong(), paired.aMin)
                assertEquals(maxOf(0, net).toULong(), paired.bMin)
                println("paired disc margins $margins")
            }
            shot("series-finished")
            val d = onTable { it.design }
            until { device.hasObject(By.text(d.text("series.one_pair"))) }
            assertFalse(device.hasObject(By.textContains(d.text("series.seed"))))
            val paired = onTable { it.standing!!.paired!! }
            if (paired.aMin != 0uL || paired.bMin != 0uL) {
                val lower = d.text("series.lower", "a" to paired.aMin, "b" to paired.bMin)
                until { device.hasObject(By.text(lower)) }
            }
            onTable { it.reviewGame(1) }
            until { onTable { it.review?.count == 2u && it.review?.index == 1u } }
            assertEquals(2u, onTable { it.review!!.count })
            assertEquals(1u, onTable { it.review!!.index })
            onTable { table ->
                val v = table.review!!
                assertEquals(0u, v.openingLen)
                assertEquals(
                    v.original.positions.dropLast(1).count { it.legal.size > 1 }.toUInt(),
                    v.decisions,
                )
            }
            onTable { it.navigate("play") }
            assertEquals(original, onTable { it.view.plies })
            onTable {
                val s = it.standing!!
                assertEquals(2u, s.total)
                it.resetSeries()
                assertEquals(Opening.Standard, it.plan.opening)
                println(
                    "paired-games " +
                        s.wins +
                        "/" +
                        s.draws +
                        "/" +
                        s.losses +
                        " games=" +
                        s.games.size
                )
            }
        } finally {
            screen.close()
        }
    }

    @Test
    fun randomEvidence() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val d = onTable {
                it.navigate("series")
                it.plan = it.plan.copy(opening = Opening.Xot(42u, 2u))
                it.startSeries()
                it.design
            }
            until(240000) { onTable { it.standing?.current == null } }
            onTable {
                val s = it.standing!!
                assertEquals(42u, s.seed)
                assertEquals(4u, s.total)
                assertEquals(2u, s.paired!!.count)
                assertEquals(0u, s.forfeits)
                assertEquals(Assessment.UNCERTAIN, s.assessment)
                assertTrue(checkNotNull(s.score95).let { range -> range.low <= 0.5 && range.high >= 0.5 })
                assertEquals(s.games.map { g -> g.score!!.points }.average(), s.rate!!, 0.0)
            }
            until { device.hasObject(By.text(d.text("series.intervalHint"))) }
            shot("series-evidence")
            onTable {
                it.resetSeries()
                assertEquals(2u, it.plan.draw.pairs)
                assertNotEquals(42u, it.plan.draw.seed)
                it.startSeries()
                it.finishPair()
            }
            until(120000) { onTable { it.standing?.current == null } }
            onTable {
                val s = it.standing!!
                assertEquals(2u, s.total)
                assertEquals(Assessment.STOPPED, s.assessment)
                assertNull(s.score95)
            }
            until { device.hasObject(By.text(d.text("series.stopped"))) }
            shot("series-stopped")
        } finally {
            screen.close()
        }
    }

    @Test
    fun lastPair() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val before = onTable {
                it.navigate("series")
                it.plan =
                    it.plan.copy(a = Seat.Human, b = Seat.Human, opening = Opening.Xot(42u, 3u), seconds = 60u)
                it.startSeries()
                Triple(it.turn, it.deadline, it.design.text("series.finish"))
            }
            val finish = By.text(before.third)
            shot("live-first")
            until {
                if (device.hasObject(finish)) true
                else {
                    val x = device.displayWidth / 2
                    device.swipe(x, device.displayHeight * 3 / 4, x, device.displayHeight / 3, 16)
                    false
                }
            }
            tap(finish)
            until { onTable { it.standing?.total == 2u } }
            assertEquals(before.first, onTable { it.turn })
            assertEquals(before.second, onTable { it.deadline })
        } finally {
            screen.close()
        }
    }

    @Test
    fun prescribedOpening() {
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable {
                it.navigate("series")
                it.plan =
                    it.plan.copy(a = Seat.Human, b = Seat.Human, opening = Opening.Xot(42u, 3u), seconds = 1u)
                it.startSeries()
                assertEquals(6u, it.standing!!.total)
                val ticket = (it.turn as Turn.Human).ticket
                it.finishPair()
                assertEquals(2u, it.standing!!.total)
                assertEquals(ticket, (it.turn as Turn.Human).ticket)
            }
            until { onTable { it.standing?.current == null } }
            onTable {
                val s = it.standing!!
                assertEquals(listOf(1u, 1u), listOf(s.wins, s.losses))
                assertEquals(2u, s.forfeits)
                assertEquals(0.5, s.rate!!, 0.0)
                assertEquals(Assessment.FORFEITS, s.assessment)
                assertNull(s.score95)
                assertNull(s.paired)
                it.reviewGame(1)
            }
            until { onTable { it.review?.index == 1u } }
            onTable {
                val v = it.review!!
                assertEquals(8u, v.openingLen)
                assertEquals(0u, v.decisions)
                assertTrue(v.rows.isEmpty())
                assertNotNull(v.original.result!!.forfeit)
            }
            shot("timeout")
            onTable {
                it.navigate("series")
                val old = it.options
                it.resetSeries()
                assertNotEquals(old.preview.position, it.options.preview.position)
                assertEquals(old.plan, it.plan.copy(opening = it.plan.draw.copy(seed = 42u)))
                assertNull(it.deadline)
            }
        } finally {
            screen.close()
        }
    }

    @Test
    fun remoteContest() {
        val url = args.getString("remote") ?: return
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable {
                it.navigate("series")
                it.plan = seriesOptions(42u).plan.copy(a = Seat.Remote(url), b = Seat.Human, seconds = 37u)
                it.startSeries()
                assertTrue(it.turn is Turn.Remote)
            }
            // A remote search may legitimately cross the 30 s untimed practice timeout.
            until(42000) { onTable { it.turn is Turn.Human || it.standing!!.current != 0u } }
            onTable {
                assertEquals(0u, it.standing!!.current)
                assertNull(it.view.result)
                assertEquals(9, it.view.plies.size)
                assertEquals(Side.WHITE, it.view.clocks!!.running)
            }
            shot("remote-competition")
        } finally {
            screen.close()
        }
    }

    @Test
    fun remoteTurn() {
        val url = args.getString("remote") ?: return
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            val d = onTable {
                it.select(0, Seat.Human)
                it.select(1, Seat.Wuhui(Level.NOVICE))
                it.newGame()
                it.design
            }
            tap(By.text(d.seat(Seat.Human)))
            tap(By.text(d.text("seat.remote.add")))
            val input = By.clazz("android.widget.EditText")
            until { device.hasObject(input) }
            fun connect(value: String) {
                device.findObject(input).text = value
                // The same URL can already appear in the list of known engines.
                until { device.findObject(input)?.text == value }
                tap(By.text(d.text("action.done")))
            }
            val saved = onTable { it.urls }
            connect("ws://127.0.0.1:1")
            until { device.hasObject(By.text(d.text("seat.remote.failed"))) }
            assertTrue(onTable { it.view.black == Seat.Human && it.urls == saved })
            shot("remote-refused")
            connect(url)
            until { onTable { it.view.black == Seat.Remote(url) } }
            assertEquals(1, onTable { it.urls.count { address -> address == url } })
            until(180000) { onTable { it.view.result != null || it.errorKey != null } }
            assertNull(onTable { it.errorKey })
            record("remote-wuhui")
            shot("remote-ending")
            onTable {
                it.newGame()
                it.select(0, Seat.Remote("ws://127.0.0.1:1"))
            }
            until { onTable { it.errorKey == "seat.remote.failed" } }
            assertNull(onTable { it.view.result })
            shot("remote-disconnect")
        } finally {
            screen.close()
        }
    }

    @Test
    fun importedPass() {
        if (args.getString("fixture") == null) return
        screen = ActivityScenario.launch(MainActivity::class.java)
        try {
            for (k in listOf("light", "dark")) {
                onTable {
                    it.themeTo(k)
                    it.navigate("review")
                }
                val open = onTable { it.design.text("action.import") }
                tap(By.text(open))
                val name = args.getString("fixture")!!
                var file = device.wait(Until.findObject(By.text(name)), 1500)
                if (file == null) {
                    val drawer =
                        device.findObject(By.descContains("roots"))
                            ?: device.findObject(By.descContains("导航"))
                            ?: device.findObject(By.clazz("android.widget.ImageButton"))
                    drawer?.click()
                    val dl =
                        device.wait(Until.findObject(By.text("Downloads")), 1500)
                            ?: device.findObject(By.text("下载"))
                    dl?.click()
                    file = device.wait(Until.findObject(By.text(name)), 3000)
                }
                check(file != null) { "Fixture not offered by the system file picker" }
                tap(By.text(name))
                until { onTable { it.review?.original?.plies?.size == 54 && it.tab == "review" } }
                onTable {
                    it.act(StudyAction.Seek(54u))
                    it.practiceHere()
                }
                val h8 = device.wait(Until.findObject(By.desc("H8")), 3500)
                assertNotNull(h8)
                tap(By.desc("H8"))
                until { onTable { it.passSide != null } }
                assertTrue(onTable { it.view.plies.drop(54).any { x -> x.mv.toInt() == 64 } })
                shot("pass-" + k, 50)
            }
        } finally {
            screen.close()
        }
    }
}
