package top.hicancan.verum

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

@Composable fun Play(t:Table,wide:Boolean){
    val s=LocalSkin.current
    if(wide) BoxWithConstraints(Modifier.fillMaxSize()){
        val compact=maxHeight<450.dp
        val boardLimit=(maxHeight-if(compact)104.dp else 240.dp).coerceIn(128.dp,s.d.num("size.boardMax").dp)
        val chartHeight=if(compact)(maxHeight-140.dp).coerceIn(96.dp,160.dp) else 184.dp
        Row(Modifier.fillMaxSize().padding(horizontal=s.gap("l")),horizontalArrangement=Arrangement.spacedBy(s.gap("xl"))){
            Column(Modifier.weight(1.25f).verticalScroll(rememberScrollState()).padding(vertical=s.gap("xs")),horizontalAlignment=Alignment.CenterHorizontally){Stage(t,compact,boardLimit)}
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(vertical=s.gap("xs")),verticalArrangement=Arrangement.spacedBy(if(compact)s.gap("xs") else s.gap("l"))){Inspector(t,chartHeight)}
        }
    } else Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal=s.gap("l"),vertical=s.gap("s")),verticalArrangement=Arrangement.spacedBy(s.gap("s"))){Stage(t); Inspector(t)}
}
@Composable private fun Stage(t:Table,compact:Boolean=false,boardLimit:Dp=LocalSkin.current.d.num("size.boardMax").dp){
    val s=LocalSkin.current;val d=s.d;val p=t.view.positions[t.index];val v=t.view
    Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.SpaceBetween){
        for(side in listOf(Side.BLACK,Side.WHITE)){
            val black=side==Side.BLACK;val active=t.preview<0 && v.result==null && p.turn==side
            Column(Modifier.clickable(enabled=t.standing?.current==null){t.picker=if(black)0 else 1}.padding(vertical=s.gap("xs")),horizontalAlignment=if(black) Alignment.Start else Alignment.End){
                Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(s.gap("s"))){
                    @Composable fun disc(){
                        val mat="board.disc."+if(black)"black." else "white."
                        Spacer(Modifier.size(22.dp).clip(CircleShape).background(Brush.radialGradient(listOf(d.color(mat+"lit"),d.color(mat+"mid"),d.color(mat+"core")))).border(1.dp,s.c(if(active)"action" else "line"),CircleShape))
                    }
                    if(black)disc();Text((if(black)p.blackCount else p.whiteCount).toString(),fontSize=d.num(if(compact)"type.heading.size" else "type.title.size").sp);if(!black)disc()
                    if(compact) Text(d.seat(t.seat(side),!black && v.black==Seat.Human),fontWeight=FontWeight.SemiBold)
                }
                if(!compact) Text(d.seat(t.seat(side),!black && v.black==Seat.Human),fontWeight=FontWeight.SemiBold)
                if(!compact) Caption(if(active && t.seat(side)==Seat.Human)Words("play.turn.yours") else Words(if(black)"seat.plays_black" else "seat.plays_white"))
            }
        }
    }
    Board(t,true,Modifier.widthIn(max=boardLimit).fillMaxWidth())
    val observed=positionScore(t);val black=observed?.first?:0
    val fraction=(.5+.5*tanh(black/2000.0)).toFloat()
    Row(Modifier.fillMaxWidth().height(d.num("board.valueBar.height").dp).clip(CircleShape).background(s.c("line"))){Spacer(Modifier.fillMaxWidth(fraction).fillMaxHeight().background(s.c("ink")))}
    Row(Modifier.fillMaxWidth().padding(vertical=s.gap("s")),horizontalArrangement=Arrangement.SpaceBetween){Caption(if(observed==null)d.side(p.turn) else d.lead(black,observed.second));Caption(Words("play.move_number","n" to (t.index+if(t.preview<0 && t.view.result==null)1 else 0)))}
    Row(Modifier.fillMaxWidth()){
        for((glyph,key) in listOf("undo" to "action.undo","branch" to "action.redo_here","hint" to "action.hint","new" to "action.new")){
            val enabled=when(glyph){"undo"->v.plies.isNotEmpty() && t.standing?.current==null;"branch"->t.preview>=0;"hint"->t.turn is Turn.Human && t.preview<0;else->true}
            Column(Modifier.weight(1f).clickable(enabled){when(glyph){"undo"->t.undo();"branch"->t.branch(t.index);"hint"->t.hints();else->t.newGame()}}.padding(vertical=s.gap("s")),horizontalAlignment=Alignment.CenterHorizontally){
                Glyph(glyph,s.c(if(!enabled)"faint" else if(glyph=="new" || (glyph=="hint"&&t.hint))"action" else "ink"))
                Text(Words(key),fontSize=d.num("type.caption.size").sp,color=s.c(if(enabled)"ink" else "faint"))
            }
        }
    }
    if(t.preview>=0)TextButton(onClick={t.preview=-1}){Text(Words("action.back_to_game"))}
    if((t.paused || v.black!=Seat.Human && v.white!=Seat.Human) && v.result==null)TextButton(onClick=t::pause){Text(Words(if(t.paused)"action.resume" else "action.pause"))}
}
private fun positionScore(t:Table):Pair<Int,Boolean>?{
    val i=t.index;val p=t.view.positions[i]
    if(i==t.view.plies.size && t.analysis?.reply?.value!=null){val r=t.analysis!!.reply;return (r.value!!*if(p.turn==Side.BLACK)1 else -1) to r.exact}
    if(i==t.view.plies.size) t.view.result?.blackDiscs?.let { return it*100 to true }
    val x=t.view.plies.getOrNull(i)?:return null
    return x.value?.let{(it*if(p.turn==Side.BLACK)1 else -1) to x.exact}
}
@Composable private fun Inspector(t:Table,chartHeight:Dp=184.dp){
    val d=t.design;val s=LocalSkin.current
    if(t.preview<0 && t.enabled("show_suggestion")) {
        val r=t.analysis;val best=r?.reply?.best
        if(best!=null){Title(Words("play.suggest","move" to d.square(best)),true);if(t.enabled("show_details"))Caption(Words("play.details","seconds" to "%.1f".format(r.elapsedMs/1000)))}
        else if(t.turn is Turn.Engine) Caption(Words("play.thinking","name" to d.seat(t.seat(t.view.positions.last().turn))))
    }
    Chart(t,chartHeight)
    Title(Words("play.moves"))
    if(t.view.plies.isNotEmpty()){
        val state=rememberLazyListState()
        LaunchedEffect(t.index){state.scrollToItem(((t.index-1).coerceAtLeast(0))/4)}
        LazyColumn(Modifier.fillMaxWidth().heightIn(min=48.dp,max=210.dp),state=state){
            items((t.view.plies.size+3)/4){row->Row{for(n in 0..3){val j=row*4+n
                if(j<t.view.plies.size)Text((j+1).toString()+" "+d.square(t.view.plies[j].mv),
                    Modifier.weight(1f).background(if(t.index==j+1)s.c("actionContainer") else Color.Transparent,RoundedCornerShape(6.dp)).clickable{t.preview=j+1}.padding(6.dp),fontSize=d.num("type.label.size").sp)
                else Spacer(Modifier.weight(1f))
            }}}
        }
    }
}
@Composable fun Chart(t:Table,chartHeight:Dp=184.dp){
    val s=LocalSkin.current;val d=s.d;val v=t.view
    val rows=t.audit
    val points=remember(v,rows){ buildList {
        v.plies.forEachIndexed{n,x->(rows.firstOrNull{it.ply.toInt()==n}?.bestValue ?: x.value)?.let{add(n to it*(if(v.positions[n].turn==Side.BLACK)1 else -1))}}
        v.result?.blackDiscs?.let{ add(v.plies.size to it*100) }
    } }
    val limit=max(100,points.maxOfOrNull{abs(it.second)}?:100).toFloat()
    Title(Words("play.chart"));Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.SpaceBetween){Caption(Words("play.chart.black"));Caption(Words("play.move_number","n" to t.index))}
    fun locate(x:Float,width:Int){if(width>0)t.preview=(x/width*v.plies.size).roundToInt().coerceIn(0,v.plies.size)}
    Canvas(Modifier.fillMaxWidth().height(chartHeight).pointerInput(v.plies.size){detectTapGestures{locate(it.x,size.width)}}.pointerInput(v.plies.size){detectHorizontalDragGestures{c,_->locate(c.position.x,size.width);c.consume()}}){
        val mid=size.height/2;drawLine(s.c("line"),Offset(0f,mid),Offset(size.width,mid),1.dp.toPx())
        val n=max(1,v.plies.size)
        fun at(pair:Pair<Int,Int>)=Offset(size.width*pair.first/n,mid-mid*.88f*pair.second/limit)
        points.zipWithNext().forEach{(a,b)->drawLine(s.c("ink"),at(a),at(b),2.dp.toPx())}
        val x=size.width*t.index/n;drawLine(s.c("faint"),Offset(x,0f),Offset(x,size.height),1.dp.toPx());points.find{it.first==t.index}?.let{drawCircle(s.c("ink"),4.dp.toPx(),at(it))}
    }
    Caption(Words("play.chart.white"))
}
@Composable fun SeriesPage(t:Table,wide:Boolean){
    val s=LocalSkin.current;val d=s.d;val sv=t.standing
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(s.gap("l")),verticalArrangement=Arrangement.spacedBy(s.gap("m"))){
        Title(Words("series.title"),true);Caption(Words("series.setup"))
        if(sv==null || sv.current==null) {
            Row(horizontalArrangement=Arrangement.spacedBy(s.gap("s"))){OutlinedButton(onClick={t.picker=2}){Text(d.seat(t.a))};OutlinedButton(onClick={t.picker=3}){Text(d.seat(t.b))}}
            Stepper(Words("series.pairs"),t.pairs.toString(),{t.pairs=max(1,t.pairs-1)},{t.pairs=min(xotCount().toInt(),t.pairs+1)})
            Stepper(Words("series.per_move"),Words("unit.seconds","n" to t.secs),{t.secs=max(1,t.secs-1)},{t.secs=min(60,t.secs+1)})
            Button(onClick=t::startSeries){Text(Words("action.start")+"   "+Words("series.games","n" to t.pairs*2))}
        }
        if(sv!=null){
            Title(Words("review.title","black" to d.seat(sv.a),"white" to d.seat(sv.b,sv.a==Seat.Human)))
            if(sv.current!=null) Caption(Words("series.progress","n" to (sv.current!!.toInt()+1),"total" to sv.games.size))
            Title(sv.wins.toString()+" "+Words("series.win")+"   "+sv.draws+" "+Words("series.draw")+"   "+sv.losses+" "+Words("series.loss"))
            sv.discMargin?.let{Caption(Words("series.margin_per_game","discs" to discInteger(it)))}
            Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.SpaceBetween){
                Caption(Words("seat.plays_black")+"  "+d.seat(t.view.black));Caption(Words("seat.plays_white")+"  "+d.seat(t.view.white,t.view.black==Seat.Human))
            }
            Board(t,true,Modifier.widthIn(max=if(wide)400.dp else d.num("size.boardMax").dp).fillMaxWidth())
            if(sv.games.any{it.score!=null}){Title(Words("series.results"));sv.games.forEachIndexed{n,game->game.score?.let{Caption(Words("series.progress","n" to n+1,"total" to sv.games.size)+"   "+Words(when(it.points){1.0->"series.win";0.0->"series.loss";else->"series.draw"}))}}}
        }
    }
}
@Composable private fun Stepper(k:String,value:String,less:()->Unit,more:()->Unit){
    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){Text(k,Modifier.weight(1f));TextButton(onClick=less){Text("−")};Text(value);TextButton(onClick=more){Text("+")}}
}
@Composable fun Review(t:Table,wide:Boolean){
    val s=LocalSkin.current;val d=s.d;val v=t.view
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(s.gap("l")),verticalArrangement=Arrangement.spacedBy(s.gap("m"))){
        Title(Words("nav.review"),true); Files(t)
        if(v.plies.isEmpty()){Caption(Words("review.empty"));return@Column}
        Title(Words("review.title","black" to d.seat(v.black),"white" to d.seat(v.white,v.black==Seat.Human)));if(v.result!=null)Caption(d.result(v))
        Chart(t)
        Board(t,false,Modifier.widthIn(max=if(wide)400.dp else d.num("size.boardMax").dp).fillMaxWidth())
        Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.SpaceEvenly){for(k in listOf("first","prev","next","last")){
            IconButton(onClick={t.preview=when(k){"first"->0;"prev"->max(0,t.index-1);"next"->min(v.plies.size,t.index+1);else->v.plies.size}}){Glyph(k,s.c("ink"))}
        }}
        TextButton(onClick={t.branch(t.index)}){Text(Words("action.redo_here"))}
        Title(Words("review.mistakes"))
        if(t.auditing){Caption(Words("review.analyzing")+" "+t.audited+"/"+v.plies.size);LinearProgressIndicator(progress={t.audited.toFloat()/v.plies.size},modifier=Modifier.fillMaxWidth())}
        Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(s.gap("s"))){
            for(side in listOf(Side.BLACK,Side.WHITE)){
                val losses=t.audit.filter{it.side==side}
                Surface(Modifier.weight(1f),color=s.c("surface"),shape=RoundedCornerShape(d.num("radius.card").dp)){
                    Column(Modifier.padding(s.gap("m")),verticalArrangement=Arrangement.spacedBy(s.gap("xs"))){
                        Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(s.gap("s"))){SideDisc(side);Text(d.side(side))}
                        Text(Words("review.total_lost","discs" to ((if(losses.any{!it.exact})"≈" else "")+discInteger(losses.sumOf{it.regret.toLong()}/100.0)),"count" to losses.size),fontSize=d.num("type.label.size").sp)
                    }
                }
            }
        }
        if(!t.auditing && t.audit.isEmpty())Caption(Words("review.none"))
        t.audit.forEach{item->
            Column(Modifier.fillMaxWidth().clickable{t.preview=item.ply.toInt()}.padding(vertical=s.gap("s"))){
                Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(s.gap("s"))){SideDisc(item.side);Text(Words("review.position","n" to item.ply.toInt()+1,"move" to d.square(item.played)),fontWeight=FontWeight.SemiBold)}
                Row(horizontalArrangement=Arrangement.spacedBy(s.gap("m"))){Text(Words("review.mistake","discs" to ((if(item.exact)"" else "≈")+discInteger(item.regret/100.0))),color=s.c("regret"));Text(Words("review.better","move" to d.square(item.best)),color=s.c("muted"))}
            }
        }
    }
}

@Composable private fun SideDisc(side:Side){
    val s=LocalSkin.current;val mat="board.disc."+if(side==Side.BLACK)"black." else "white."
    Spacer(Modifier.size(15.dp).clip(CircleShape).background(Brush.radialGradient(listOf(s.d.color(mat+"lit"),s.d.color(mat+"mid"),s.d.color(mat+"core")))).border(1.dp,s.c("faint"),CircleShape))
}
