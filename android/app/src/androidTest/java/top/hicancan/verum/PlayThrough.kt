package top.hicancan.verum

import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.*
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.Assert.*
import java.io.File

@RunWith(AndroidJUnit4::class)
class PlayThrough {
    private val inst=InstrumentationRegistry.getInstrumentation()
    private val args=InstrumentationRegistry.getArguments()
    private val device=UiDevice.getInstance(inst)
    private lateinit var screen:ActivityScenario<MainActivity>
    private fun <R> onTable(f:(Table)->R):R {
        var result:Result<R>?=null
        screen.onActivity{result=runCatching { f(it.table) }}
        return result!!.getOrThrow()
    }
    private fun until(ms:Long=15000,f:()->Boolean) {
        val end=android.os.SystemClock.elapsedRealtime()+ms
        while(!f()){check(android.os.SystemClock.elapsedRealtime()<end){"Timed out waiting for the table"};Thread.sleep(45)}
    }
    private fun shot(name:String,settle:Long=220) {
        if(args.getString("capture")!="true")return
        Thread.sleep(settle)
        val folder=File(inst.targetContext.filesDir,"acceptance").apply { mkdirs() }
        val fd=inst.uiAutomation.executeShellCommand("screencap -p")
        android.os.ParcelFileDescriptor.AutoCloseInputStream(fd).use { source->
            File(folder,name+".png").outputStream().use{sink->check(source.copyTo(sink)>1024)}
        }
    }
    private fun two(name:String) {
        for(k in listOf("light","dark")){onTable{it.themeTo(k)};shot(name+"-"+k)}
    }
    private fun tap(selector:BySelector, ms:Long=6000) {
        until(ms) { try { val point=device.findObject(selector)?.visibleCenter; point!=null && device.click(point.x,point.y) } catch(_:StaleObjectException){false} }
    }
    private fun tapLegal() {
        val legal=onTable{t -> (t.turn as? Turn.Human)?.legal?.firstOrNull()?.let { t.design.square(it) }}
        if(legal!=null){
            val node=device.wait(Until.findObject(By.desc(legal)),3000)
            if(node!=null) try { node.click() } catch(_:StaleObjectException) { /* The semantics tree changed between lookup and tap. */ }
        }
    }
    private fun record(label:String){
        onTable{ t->
            val v=t.view
            assertTrue(v.positions.last().terminal)
            assertTrue(v.result!!.end is End.Finished)
            val p=v.positions.last()
            File(inst.targetContext.filesDir,label+".games").writeBytes(t.bytes())
            println(label+" "+v.plies.size+" plies "+p.blackCount+":"+p.whiteCount+" pass="+v.plies.count{it.mv.toInt()==64})
        }
    }
    @Test fun physicalGames() {
        screen=ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable{it.newGame();it.themeTo("light")}
            until{onTable{it.analysis!=null}}
            val seat=onTable{it.design.seat(it.view.white)}
            tap(By.text(seat))
            two("seat"); val novice=onTable{it.design.seat(Seat.Verum(Level.NOVICE))}
            tap(By.text(novice))
            repeat(8){
                until{onTable{it.turn is Turn.Human && it.analysis!=null}}
                val before=onTable{it.view.plies.size};until{if(onTable{it.view.plies.size<=before})tapLegal();onTable{it.view.plies.size>before}}
            }
            until{onTable{it.turn is Turn.Human && it.analysis!=null}}
            two("play");device.setOrientationLeft();Thread.sleep(550);shot("landscape");device.setOrientationNatural();Thread.sleep(550);onTable{it.hints()};until{onTable{it.analysis?.moveEvals?.isNotEmpty()==true}}
            two("hint");onTable{it.hints()}
            val end=android.os.SystemClock.elapsedRealtime()+180000
            while(!onTable{it.view.result!=null}){check(android.os.SystemClock.elapsedRealtime()<end);tapLegal();Thread.sleep(75)}
            record("person-verum");two("ending")
            onTable{it.navigate("review")};until{onTable{!it.auditing}};two("review"); val section=onTable{it.design.text("review.mistakes")};
            repeat(8){ if(!device.hasObject(By.text(section)))device.swipe(device.displayWidth/2,device.displayHeight*3/4,device.displayWidth/2,device.displayHeight/3,20) }; two("review-losses")
            val lastRow=onTable { t-> t.audit.last().let { row->t.design.text("review.position","n" to row.ply.toInt()+1,"move" to t.design.square(row.played)) } }
            until { if(!device.hasObject(By.text(lastRow)))device.swipe(device.displayWidth/2,device.displayHeight*3/4,device.displayWidth/2,device.displayHeight/3,18);device.hasObject(By.text(lastRow)) }
            device.swipe(device.displayWidth/2,device.displayHeight*3/4,device.displayWidth/2,device.displayHeight/3,18);Thread.sleep(200)
            val rowBottom=device.findObject(By.text(lastRow)).visibleBounds.bottom
            val navTop=device.findObject(By.text(onTable{it.design.text("nav.settings")})).visibleBounds.top
            check(rowBottom<navTop);println("last-row bottom="+rowBottom+" nav-label top="+navTop)
            two("review-bottom")
            onTable{it.navigate("settings")};two("settings")
        } finally {device.unfreezeRotation();screen.close()}
    }
    @Test fun nativePair(){
        screen=ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable{it.navigate("play");it.newGame();it.select(1,Seat.Verum(Level.CASUAL));it.select(0,Seat.Verum(Level.NOVICE))}
            until(180000){onTable{it.view.result!=null}};record("verum-verum")
            device.setOrientationLeft();Thread.sleep(650);shot("ending-landscape");device.setOrientationNatural()
        }finally{device.unfreezeRotation();screen.close()}
    }
    @Test fun turnLifecycle() {
        assertEquals(listOf(-2,2,0,0),listOf(-1.5,1.5,-.01,0.0).map(::discInteger))
        screen=ActivityScenario.launch(MainActivity::class.java)
        try{
            onTable{t-> t.newGame(); t.select(0,Seat.Verum(Level.MASTER)); t.newGame()}
            Thread.sleep(350)
            assertEquals(0,onTable{it.view.plies.size})
            onTable{t->t.select(1,Seat.Human);t.place((t.turn as Turn.Human).legal.first())}
            val position=onTable{it.view.positions.last().position}
            val record=onTable{it.bytes()}
            onTable{t->t.place((t.turn as Turn.Human).legal.first());t.undo()}
            assertEquals(position,onTable{it.view.positions.last().position})
            onTable{it.load(record)}
            Thread.sleep(500)
            assertEquals(position,onTable{it.view.positions.last().position})
            assertEquals(1,onTable{it.view.plies.size})
            onTable{it.branch(0)};assertEquals(0,onTable{it.view.plies.size})
        }finally{screen.close()}
    }
    @Test fun pairedGames(){
        screen=ActivityScenario.launch(MainActivity::class.java)
        try {
            onTable{it.navigate("series");it.secs=1;it.startSeries()};two("series")
            until(240000){onTable{it.standing?.current==null}}
            assertEquals(2,onTable{it.standing!!.games.count { x->x.score!=null }})
            onTable{ val s=it.standing!!; println("paired-games "+s.wins+"/"+s.draws+"/"+s.losses+" games="+s.games.size) }
        }finally{screen.close()}
    }
    @Test fun remoteTurn(){
        val url=args.getString("remote")?:return
        screen=ActivityScenario.launch(MainActivity::class.java)
        try{
            onTable{it.newGame();it.select(0,Seat.Remote(url));it.select(1,Seat.Verum(Level.NOVICE))}
            until(180000){onTable{it.view.result!=null || it.errorKey!=null}}
            assertNull(onTable{it.errorKey});record("remote-verum");shot("remote-ending")
            onTable{it.newGame();it.select(0,Seat.Remote("ws://127.0.0.1:1"))}
            until{onTable{it.errorKey=="seat.remote.failed"}};assertNull(onTable{it.view.result});shot("remote-disconnect")
        }finally{screen.close()}
    }
    @Test fun importedPass(){
        if(args.getString("fixture")==null)return
        screen=ActivityScenario.launch(MainActivity::class.java)
        try{
            for(k in listOf("light","dark")){
                onTable{it.themeTo(k);it.navigate("review")}
                val open=onTable{it.design.text("action.import")}
                tap(By.text(open))
                val name=args.getString("fixture")!!
                var file=device.wait(Until.findObject(By.text(name)),1500)
                if(file==null){
                    val drawer=device.findObject(By.descContains("roots"))?:device.findObject(By.descContains("导航"))?:device.findObject(By.clazz("android.widget.ImageButton"))
                    drawer?.click()
                    val dl=device.wait(Until.findObject(By.text("Downloads")),1500)?:device.findObject(By.text("下载"));dl?.click()
                    file=device.wait(Until.findObject(By.text(name)),3000)
                }
                check(file!=null){"Fixture not offered by the system file picker"};tap(By.text(name))
                until{onTable{it.view.plies.size==54 && it.tab=="review"}}
                onTable{it.branch(54)}
                val h8=device.wait(Until.findObject(By.desc("H8")),3500)
                assertNotNull(h8);tap(By.desc("H8"))
                until{onTable{it.passSide!=null}}
                assertTrue(onTable{it.view.plies.drop(54).any{x->x.mv.toInt()==64}})
                shot("pass-"+k,50)
            }
        }finally{screen.close()}
    }
}
