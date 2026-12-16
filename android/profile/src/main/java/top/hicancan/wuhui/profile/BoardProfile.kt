package top.hicancan.wuhui.profile

import androidx.benchmark.macro.MacrobenchmarkScope
import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.*
import org.json.JSONObject
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class BoardProfile {
    @get:Rule val profile = BaselineProfileRule()
    private val pkg = "top.hicancan.wuhui"
    private val copy by lazy {
        val host = InstrumentationRegistry.getInstrumentation().context.createPackageContext(pkg, 0)
        host.assets.open("strings.json").bufferedReader().use { JSONObject(it.readText()) }
    }

    private fun MacrobenchmarkScope.tap(selector: BySelector) {
        val node = checkNotNull(device.wait(Until.findObject(selector), 7000))
        val at = node.visibleCenter
        check(device.click(at.x, at.y))
        device.waitForIdle()
    }

    @Test
    fun start() =
        profile.collect(packageName = pkg, includeInStartupProfile = true) {
            pressHome()
            startActivityAndWait()
            check(device.wait(Until.hasObject(By.text(copy.getString("nav.play"))), 7000))
        }

    @Test
    fun play() =
        profile.collect(packageName = pkg) {
            pressHome()
            startActivityAndWait()
            tap(By.text(copy.getString("action.new")))
            fun name(level: String) =
                copy.getString("seat.wuhui").replace("{level}", copy.getString("level." + level))
            if (device.hasObject(By.text(name("expert")))) {
                tap(By.text(name("expert")))
                tap(By.text(name("novice")))
            }
            tap(By.desc("D3"))
            val number = copy.getString("play.move_number").replace("{n}", "3")
            check(device.wait(Until.hasObject(By.text(number)), 10000))
            tap(By.text(copy.getString("action.hint")))
            tap(By.text(copy.getString("nav.review")))
            check(device.wait(Until.hasObject(By.text(copy.getString("review.library"))), 7000))
        }
}
