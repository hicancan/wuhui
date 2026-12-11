package top.hicancan.verum

import android.app.Application
import android.content.Context
import android.os.Process
import java.util.concurrent.Executors
import androidx.compose.runtime.*
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.*
import okhttp3.*
import java.time.Duration
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

class Table(app: Application) : AndroidViewModel(app) {
    val prefs = app.getSharedPreferences("table", Context.MODE_PRIVATE)
    val design = Design(app)
    val flags = mutableStateMapOf<String, Boolean>()
    var theme by mutableStateOf(prefs.getString("theme", "system")!!)
        private set
    fun themeTo(x: String) { theme = x; prefs.edit().putString("theme",x).apply() }
    fun enabled(key: String) = flags[key] ?: prefs.getBoolean(key, key in setOf("show_legal","show_suggestion","show_coords","haptics"))
    fun toggle(key: String) { val x = !enabled(key); flags[key]=x; prefs.edit().putBoolean(key,x).apply(); if(key=="show_suggestion") drive() }
    var urls by mutableStateOf(prefs.getStringSet("urls", emptySet())!!.sorted())
    private val sockets = OkHttpClient.Builder().callTimeout(Duration.ofSeconds(30)).build()
    private val searchExecutor = Executors.newSingleThreadExecutor { task ->
        Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_BACKGROUND)
            task.run()
        }, "verum-search")
    }
    private val searchDispatcher = searchExecutor.asCoroutineDispatcher()
    private val engine = Engine(16u,1u)
    private val reviewer = Engine(8u,1u)
    private var game = Match(Start.Initial, Seat.Human, Seat.Verum(Level.EXPERT), null)
    var view by mutableStateOf(game.view()); private set
    var turn by mutableStateOf(game.next()); private set
    var analysis by mutableStateOf<Analysis?>(null); private set
    var tab by mutableStateOf("play")
    var hint by mutableStateOf(false)
    var paused by mutableStateOf(false); private set
    var errorKey by mutableStateOf<String?>(null)
    var picker by mutableStateOf<Int?>(null)
    var preview by mutableIntStateOf(-1)
    var audit by mutableStateOf(emptyList<AuditView>())
    var audited by mutableIntStateOf(0)
    var auditing by mutableStateOf(false)
    var passSide by mutableStateOf<Side?>(null); private set
    var pairs by mutableIntStateOf(1)
    var secs by mutableIntStateOf(2)
    var a by mutableStateOf<Seat>(Seat.Verum(Level.NOVICE))
    var b by mutableStateOf<Seat>(Seat.Verum(Level.CASUAL))
    private var series: Series? = null
    var standing by mutableStateOf<SeriesView?>(null); private set
    private var work: Job? = null
    private var auditJob: Job? = null
    private var passJob: Job? = null
    private var generation = 0
    private var auditGeneration = 0
    private val hintBudget = SearchBudget(null,null,4u,true,null,true)
    val index: Int get() = if(preview<0) view.plies.size else preview.coerceIn(0,view.plies.size)
    fun seat(side: Side) = if(side==Side.BLACK) view.black else view.white
    init { drive(); checkUpdate(asked=false) }

    /** What a check for a newer release found: the site's product.json is the released product. */
    sealed interface Update { data object Checking: Update; data object Latest: Update; data object Offline: Update; data class Found(val version: String, val url: String): Update }
    var update by mutableStateOf<Update?>(null)
    private fun order(version: String) = version.split('.').fold(0) { code, part -> code * 100 + part.toInt() }
    /** On start a newer release is offered once; asked from settings, every answer is shown. */
    fun checkUpdate(asked: Boolean) {
        if (asked) update = Update.Checking
        viewModelScope.launch {
            val released = withContext(Dispatchers.IO) { runCatching {
                sockets.newCall(Request.Builder().url(design.product.getString("origin") + "/product.json").header("Cache-Control", "no-cache").build()).execute()
                    .use { check(it.isSuccessful); org.json.JSONObject(it.body!!.string()) }
            }.getOrNull() }
            val version = released?.optString("version")?.takeIf { Regex("\\d+(\\.\\d+)*").matches(it) }
            val newer = version != null && order(version) > order(design.product.getString("version"))
            val found = if (newer) Update.Found(version!!, released!!.getJSONObject("downloads").getString("android")) else null
            if (asked) { if (update == Update.Checking) update = found ?: if (version == null) Update.Offline else Update.Latest }
            else if (found != null && prefs.getString("offered", "") != found.version && update == null) {
                prefs.edit().putString("offered", found.version).apply(); update = found
            }
        }
    }

    private fun halt() { ++generation; engine.stop(); work?.cancel(); work=null }
    private fun stopReview() { ++auditGeneration; reviewer.stop(); auditJob?.cancel(); auditing=false }
    private fun resetReview() { stopReview(); audit=emptyList(); audited=0 }
    private fun replace(next: Match, keepSeries: Boolean=false, reviewing:Boolean=false) {
        halt(); resetReview(); passJob?.cancel(); passSide=null
        game.close(); game=next
        if(!keepSeries) { series?.close(); series=null; standing=null }
        preview=-1; hint=false; paused=false; errorKey=null
        view=game.view()
        if(reviewing) { paused=true; tab="review"; inspect() } else drive(clear=true)
    }
    fun newGame() = replace(Match(Start.Initial, Seat.Human, Seat.Verum(Level.EXPERT), null))
    fun load(bytes: ByteArray) {
        val loaded=Match.`import`(bytes,0u,Seat.Human,Seat.Verum(Level.EXPERT),null)
        replace(loaded,reviewing=true)
    }
    fun bytes() = game.export()
    fun select(slot: Int, chosen: Seat) {
        if(chosen is Seat.Remote) {
            urls=(urls+chosen.url).distinct(); prefs.edit().putStringSet("urls",urls.toSet()).apply()
        }
        picker=null
        if(slot==2) { a=chosen;return }; if(slot==3) { b=chosen;return }
        halt(); game.setSeat(if(slot==0) Side.BLACK else Side.WHITE,chosen); paused=false; drive()
    }
    fun startSeries() {
        val s=Series(a,b,pairs.toUInt(),0u, TimeControl(null,Duration.ZERO,Duration.ofSeconds(secs.toLong())))
        series?.close(); series=s; standing=s.view(); replace(s.game(),true)
    }
    fun place(m: UByte) {
        val t=turn as? Turn.Human ?: return
        if(preview>=0 || m !in t.legal) return
        halt(); game.play(t.position,Reply(m,null,null,false)); drive()
    }
    fun branch(at:Int) {
        halt(); resetReview(); series?.close(); series=null; standing=null; passJob?.cancel(); passSide=null
        game.branch(at.toUInt()); paused=false; preview=-1; view=game.view(); tab="play"; drive(clear=true)
    }
    fun undo() { (view.plies.indices.reversed()).firstOrNull { val p=view.positions[it]; seat(p.turn)==Seat.Human && p.legal.isNotEmpty() }?.let(::branch) }
    fun pause() { paused=!paused; drive() }
    fun hints() { hint=!hint; drive() }
    fun navigate(next: String) { tab=next; preview=-1; if(next=="review") { if(turn !is Turn.Over){halt();paused=true};inspect() } else stopReview() }
    fun inspect() {
        stopReview()
        val n=view.plies.size
        if(n==0) return
        val id=auditGeneration
        val snap=Match.`import`(game.export(),0u,view.black,view.white,null)
        audit=emptyList(); audited=0; auditing=true
        auditJob=viewModelScope.launch {
            try {
                for(i in 0 until n) {
                    ensureActive()
                    val row=withContext(searchDispatcher) { reviewer.audit(snap,i.toUInt(),hintBudget) }
                    if(id!=auditGeneration) return@launch
                    if(row!=null && row.regret>0) audit=(audit+row).sortedByDescending { it.regret }
                    audited=i+1
                }
            } finally { snap.close(); if(id==auditGeneration) auditing=false }
        }
    }
    private suspend fun remote(t:Turn.Remote) : Analysis = withTimeout(30_000) {
        suspendCancellableCoroutine { cont ->
            val ws=sockets.newWebSocket(Request.Builder().url(t.url).build(), object:WebSocketListener() {
                override fun onOpen(webSocket: WebSocket,response:Response) { webSocket.send(t.request) }
                override fun onMessage(webSocket: WebSocket,text:String) {
                    if(cont.isActive) runCatching { readReply(text) }.fold({cont.resume(it)}, {cont.resumeWithException(it)})
                    webSocket.close(1000,null)
                }
                override fun onFailure(webSocket:WebSocket,t:Throwable,response:Response?) { if(cont.isActive) cont.resumeWithException(t) }
                override fun onClosed(webSocket: WebSocket,code:Int,reason:String) { if(cont.isActive) cont.resumeWithException(java.io.IOException()) }
            })
            cont.invokeOnCancellation { ws.cancel() }
        }
    }
    private fun drive(clear:Boolean=false) {
        halt()
        val id=generation
        val n=view.plies.size
        val t=game.next(); turn=t; view=game.view(); analysis=null; errorKey=null
        (n until view.plies.size).lastOrNull { view.plies[it].mv.toInt()==64 }?.let {
            passJob?.cancel(); passSide=view.positions[it].turn
            passJob=viewModelScope.launch { delay(design.num("motion.pass").toLong());passSide=null }
        }
        if(paused) return
        val live=game
        work=viewModelScope.launch {
            try {
                if(clear) withContext(searchDispatcher){ engine.clear() }
                when(t) {
                    is Turn.Human -> if(hint || enabled("show_suggestion")) {
                        val r=withContext(searchDispatcher){engine.think(t.position,hintBudget)}
                        if(id==generation) analysis=r
                    }
                    is Turn.Engine, is Turn.Remote -> {
                        val pos=if(t is Turn.Engine) t.position else (t as Turn.Remote).position
                        val began=android.os.SystemClock.elapsedRealtime()
                        val r=if(t is Turn.Engine) withContext(searchDispatcher){engine.think(pos,t.budget)} else remote(t as Turn.Remote)
                        if(id!=generation) return@launch
                        if(series==null && view.black!=Seat.Human && view.white!=Seat.Human)
                            delay((design.num("motion.flip").toLong()-(android.os.SystemClock.elapsedRealtime()-began)).coerceAtLeast(0))
                        if(id==generation) { live.play(pos,r.reply); drive() }
                    }
                    is Turn.Over -> {
                        val s=series
                        if(s!=null && standing?.current!=null) {
                            delay(design.num("motion.pass").toLong());if(id!=generation)return@launch
                            val next=s.nextGame();standing=s.view(); if(next!=null)replace(next,true)
                        }
                    }
                }
            } catch(ex:CancellationException) { throw ex }
              catch(ex:Exception) { if(id==generation) { paused=true; errorKey=if(t is Turn.Remote) "seat.remote.failed" else "file.failed" } }
        }
    }
    override fun onCleared() {
        halt(); stopReview(); passJob?.cancel()
        sockets.dispatcher.executorService.shutdown()
        game.close(); series?.close()
        // Release native handles on their owner, after any synchronous call has returned.
        searchExecutor.execute { try { engine.close() } finally { reviewer.close() } }
        searchDispatcher.close()
    }
}
