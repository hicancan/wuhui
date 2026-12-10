package top.hicancan.verum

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
import androidx.compose.ui.semantics.*
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.*
import kotlin.math.*

private fun finish(d:Design, face:String):ImageBitmap {
    val n=192;val r=n*.48f;val cx=n*.5f;val cy=n*.48f
    val prefix="board.disc."+face+"."
    val bitmap=android.graphics.Bitmap.createBitmap(n,n,android.graphics.Bitmap.Config.ARGB_8888)
    val canvas=android.graphics.Canvas(bitmap);val brush=Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    val edge=d.num("board.disc.thickness")/d.num("board.disc.diameter")*r
    brush.color=d.color(prefix+"rim").toArgb();canvas.drawCircle(cx,cy+edge*.6f,r,brush)
    brush.shader=android.graphics.RadialGradient(cx-r*.4f,cy-r*.52f,r*1.75f,
        intArrayOf(d.color(prefix+"lit").toArgb(),d.color(prefix+"mid").toArgb(),d.color(prefix+"core").toArgb()),null,android.graphics.Shader.TileMode.CLAMP)
    canvas.drawCircle(cx,cy,r,brush)
    return bitmap.asImageBitmap()
}

@Composable fun Board(t:Table, editable:Boolean, mod:Modifier=Modifier) {
    val s=LocalSkin.current;val d=s.d;val v=t.view;val i=t.index;val p=v.positions[i]
    val prev=v.positions.getOrNull(i-1);val last=p.last?.toInt()?:-1
    val hints=t.analysis?.takeIf { i==v.plies.size && t.hint }
    val best=t.analysis?.reply?.best?.toInt()?.takeIf { i==v.plies.size && t.enabled("show_suggestion") }
    val mistake=t.audit.find { t.tab=="review" && t.preview>=0 && it.ply.toInt()==i }
    val materials=remember(d){finish(d,"black") to finish(d,"white")}
    val cells=p.cells;val reduced=android.provider.Settings.Global.getFloat(LocalView.current.context.contentResolver,"animator_duration_scale",1f)==0f
    val elapsed=remember { Animatable(10000f) }
    val place=d.num("motion.place");val flip=d.num("motion.flip");val wait=d.num("motion.flipDelay");val stagger=d.num("motion.flipStagger")
    val view=LocalView.current
    LaunchedEffect(p.position) {
        if(editable && t.preview<0 && last in 0..63) {
            if(t.enabled("haptics")) view.performHapticFeedback(if(android.os.Build.VERSION.SDK_INT>=30) android.view.HapticFeedbackConstants.CONFIRM else android.view.HapticFeedbackConstants.VIRTUAL_KEY)
            if(t.enabled("sound")) view.playSoundEffect(android.view.SoundEffectConstants.CLICK)
            val rings=cells.indices.filter { prev?.cells?.get(it)?.let{old->old.toInt()!=0 && old!=cells[it]}==true }.maxOfOrNull{ max(abs(it%8-last%8),abs(it/8-last/8)) }?:0
            val duration=if(reduced)160 else if(rings==0)place.toInt() else (wait+stagger*(rings-1)+flip).toInt()
            elapsed.snapTo(0f);elapsed.animateTo(duration.toFloat(),tween(duration,easing=LinearEasing))
        } else elapsed.snapTo(10000f)
    }
    val curve=d.array("motion.curve.flip")
    val ease=remember{CubicBezierEasing(curve.getDouble(0).toFloat(),curve.getDouble(1).toFloat(),curve.getDouble(2).toFloat(),curve.getDouble(3).toFloat())}
    val showCoords=t.enabled("show_coords");val showLegal=t.enabled("show_legal");val live=t.turn is Turn.Human && t.preview<0 && editable
    val paint=remember{Paint(Paint.ANTI_ALIAS_FLAG).apply{textAlign=Paint.Align.CENTER;typeface=android.graphics.Typeface.create("sans-serif-medium",0)}}
    fun DrawScope.word(label:String,x:Float,y:Float,sz:Float,color:Color) {paint.textSize=sz;paint.color=color.toArgb();drawContext.canvas.nativeCanvas.drawText(label,x,y-(paint.ascent()+paint.descent())/2f,paint)}
    Box(mod.aspectRatio(1f)) {
        Canvas(Modifier.fillMaxSize().graphicsLayer()){
            val outer=if(showCoords)size.width*.038f else size.width*.007f
            val c=(size.width-2*outer)/8.36f;val start=outer+.18f*c;val edge=size.width-2*outer
            val rad=CornerRadius(c*d.num("board.frameRadius"))
            drawRoundRect(s.b("edge"),Offset(outer,outer+2.5.dp.toPx()),Size(edge,edge),rad)
            drawRoundRect(Brush.linearGradient(listOf(s.b("feltLit"),s.b("felt"),s.b("feltShade")),Offset.Zero,Offset(size.width,size.height)),Offset(outer,outer),Size(edge,edge),rad)
            for(j in 0..8){val a=start+j*c
                drawLine(s.b("grid"),Offset(a,start),Offset(a,start+8*c),d.num("board.gridLine").dp.toPx())
                drawLine(s.b("grid"),Offset(start,a),Offset(start+8*c,a),d.num("board.gridLine").dp.toPx())
                if(showCoords && j<8){word(('A'+j).toString(),a+c/2,outer*.43f,outer*.78f,s.b("coord"));word((j+1).toString(),outer*.43f,a+c/2,outer*.78f,s.b("coord"))}
            }
            val stars=d.array("board.starPoints");for(j in 0 until stars.length()){val sq=stars.getString(j);drawCircle(s.b("star"),c*d.num("board.starDiameter")/2,Offset(start+(sq[0]-'a'+.5f)*c,start+(sq[1]-'1'+.5f)*c))}
        }
        Canvas(Modifier.fillMaxSize().graphicsLayer()){
            val outer=if(showCoords)size.width*.038f else size.width*.007f
            val c=(size.width-2*outer)/8.36f;val start=outer+.18f*c
            val discR=c*d.num("board.disc.diameter")/2;val thick=c*d.num("board.disc.thickness")
            val mover=if(p.turn==Side.BLACK) Color.Black else Color.White
            val values=hints?.moveEvals.orEmpty();val lo=values.minOfOrNull{it.score}?:0;val hi=values.maxOfOrNull{it.score}?:0
            cells.forEachIndexed { n,stone ->
                val cx=start+(n%8+.5f)*c;val cy=start+(n/8+.5f)*c;val at=Offset(cx,cy)
                val eval=values.find{it.action.toInt()==n}
                if(stone.toInt()==0) {
                    if(eval!=null){val min=d.num("board.marks.heat.lightMin");val max=d.num("board.marks.heat.lightMax")
                        val ratio=if(hi==lo)1f else (eval.score-lo).toFloat()/(hi-lo)
                        drawRect(Color.White.copy(alpha=min+ratio*(max-min)),Offset(cx-c/2,cy-c/2),Size(c,c))
                        word((if(eval.certainty==Certainty.EXACT)"" else "≈")+signedDiscs(eval.score),cx,cy,c*.28f,Color.White)
                    } else if(showLegal && n.toUByte() in p.legal) {
                        val r=c*d.num("board.marks.legal.diameter")/2
                        if(p.turn==Side.BLACK)drawCircle(Color.White.copy(alpha=.33f),r+1f,at)
                        drawCircle(mover.copy(alpha=d.num("board.marks.legal.opacity")),r,at)
                    }
                    if(mistake?.played?.toInt()==n){
                        drawCircle(mover.copy(alpha=.2f),discR,at);val q=c*.13f;drawLine(s.c("regret"),at-Offset(q,q),at+Offset(q,q),2.dp.toPx());drawLine(s.c("regret"),at+Offset(-q,q),at+Offset(q,-q),2.dp.toPx())
                    }
                    if(best==n || mistake?.best?.toInt()==n)drawCircle(mover.copy(alpha=d.num("board.marks.recommended.ringOpacity")),c*d.num("board.marks.recommended.diameter")/2,at,style=Stroke(c*d.num("board.marks.recommended.ring")))
                } else {
                    val old=prev?.cells?.get(n)?:stone;val changed=old.toInt()!=0 && old!=stone && last in 0..63
                    val ring=max(abs(n%8-last%8),abs(n/8-last/8))
                    val progress=if(!changed)1f else if(reduced)(elapsed.value/160f).coerceIn(0f,1f) else ease.transform(((elapsed.value-wait-(ring-1)*stagger)/flip).coerceIn(0f,1f))
                    val face=if(progress<.5f)old else stone
                    val sprite=if(face.toInt()>0)materials.first else materials.second
                    val lift=if(reduced)0f else if(n==last) (1-elapsed.value.div(place).coerceIn(0f,1f))*26.dp.toPx() else sin(PI*progress).toFloat()*d.num("motion.flipLift")*c
                    val center=Offset(cx,cy-lift)
                    drawCircle(Color.Black.copy(alpha=.16f),discR*1.08f,Offset(cx+thick/2,cy+thick*.9f+lift*.18f))
                    drawCircle(Color.Black.copy(alpha=.25f),discR,Offset(cx,cy+thick*.7f))
                    val ang=if(changed) Math.toDegrees(atan2((n/8-last/8).toDouble(),(n%8-last%8).toDouble())).toFloat() else 0f
                    withTransform({rotate(ang,center);scale(if(reduced)1f else max(.085f,abs(cos(PI*progress).toFloat())),1f,center);rotate(-ang,center)}){
                        val diameter=(discR*2).roundToInt()
                        drawImage(sprite,dstOffset=IntOffset((center.x-discR).roundToInt(),(center.y-discR).roundToInt()),dstSize=IntSize(diameter,diameter))
                        if(n==last)drawCircle((if(face.toInt()>0)Color.White else Color.Black).copy(alpha=d.num("board.marks.lastMove.opacity")),c*d.num("board.marks.lastMove.diameter")/2,center)
                    }
                }
            }
        }
        BoxWithConstraints(Modifier.fillMaxSize()){
            val outer=maxWidth*(if(showCoords).038f else .007f);val c=(maxWidth-outer*2)/8.36f;val origin=outer+c*.18f
            if(live) p.legal.forEach { square->val n=square.toInt()
                Box(Modifier.offset(origin+c*(n%8),origin+c*(n/8)).size(c).clickable{t.place(square)}.semantics{contentDescription=d.square(square)})
            }
        }
        if(editable && t.preview<0) {
            t.passSide?.takeIf{v.result==null}?.let{ val other=if(it==Side.BLACK)Side.WHITE else Side.BLACK
                Surface(Modifier.align(Alignment.TopCenter).padding(top=s.gap("xl")),shape=RoundedCornerShape(50),tonalElevation=4.dp){Text(d.text("play.pass","side" to d.side(it),"other" to d.side(other)),Modifier.padding(s.gap("m")))} }
            if(v.result!=null && t.tab!="review") Surface(Modifier.align(Alignment.Center),shape=RoundedCornerShape(d.num("radius.card").dp),shadowElevation=5.dp,color=s.c("surfaceRaised")){
                Column(Modifier.padding(s.gap("xl")),horizontalAlignment=Alignment.CenterHorizontally){Text(d.result(v),fontSize=d.num("type.title.size").sp);Row{
                    TextButton(onClick={t.navigate("review")}){Text(d.text("play.over.review"))};TextButton(onClick={t.newGame()}){Text(d.text("play.over.again"))}
                }}
            }
        }
    }
}
