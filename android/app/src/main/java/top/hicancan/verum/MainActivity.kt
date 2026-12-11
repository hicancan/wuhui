package top.hicancan.verum

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import kotlinx.coroutines.*

class MainActivity: ComponentActivity(){
    val table:Table by viewModels()
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState);enableEdgeToEdge()
        setContent { Verum(table) }
    }
}
@Composable fun Words(k:String,vararg args:Pair<String,Any>)=LocalSkin.current.d.text(k,*args)
@Composable fun Title(x:String,large:Boolean=false){val s=LocalSkin.current
    Text(x,color=s.c("ink"),fontWeight=FontWeight.SemiBold,fontSize=s.d.num(if(large)"type.title.size" else "type.heading.size").sp) }
@Composable fun Caption(x:String){val s=LocalSkin.current;Text(x,color=s.c("muted"),fontSize=s.d.num("type.label.size").sp)}
@Composable fun Glyph(k:String,color:Color,mod:Modifier=Modifier.size(22.dp)){
    val d=LocalSkin.current.d;val path=remember(k){PathParser().parsePathString(d.str("glyph."+k)).toPath()}
    Canvas(mod){withTransform({scale(size.width/24f,size.height/24f,androidx.compose.ui.geometry.Offset.Zero)}){
        drawPath(path,color,style=Stroke(1.6f,cap=StrokeCap.Round,join=StrokeJoin.Round))
    }}
}
@Composable fun Verum(t:Table) {
    val dark=when(t.theme){"dark"->true;"light"->false;else->isSystemInDarkTheme()}
    val window=(LocalContext.current as ComponentActivity).window
    SideEffect { val bars=androidx.core.view.WindowCompat.getInsetsController(window,window.decorView);bars.isAppearanceLightStatusBars=!dark;bars.isAppearanceLightNavigationBars=!dark }
    val s=remember(t,dark){Skin(t.design,dark)}
    val pal=if(dark) darkColorScheme() else lightColorScheme()
    CompositionLocalProvider(LocalSkin provides s) {
        MaterialTheme(colorScheme=pal.copy(primary=s.c("action"),onPrimary=s.c("onAction"),background=s.c("paper"),onBackground=s.c("ink"),surface=s.c("paper"),onSurface=s.c("ink"),surfaceContainer=s.c("surface"),surfaceContainerLow=s.c("surface"),surfaceContainerHigh=s.c("surfaceRaised"),primaryContainer=s.c("actionContainer"),secondaryContainer=s.c("surfaceSunken"),onSecondaryContainer=s.c("ink"),outline=s.c("muted"),outlineVariant=s.c("line"))){
            ProvideTextStyle(TextStyle(fontSize=s.d.num("type.body.size").sp,color=s.c("ink"),fontFeatureSettings="tnum")){
                Surface(Modifier.fillMaxSize(),color=s.c("paper")){
                    BoxWithConstraints(Modifier.safeDrawingPadding().fillMaxSize()){
                        // Two columns only side by side; a portrait tablet stacks them like a phone, centered.
                        val wide=maxWidth>maxHeight
                        Column(Modifier.fillMaxSize()){
                            Row(Modifier.fillMaxWidth().height(s.d.num("size.header").dp).padding(horizontal=s.gap("l")),verticalAlignment=Alignment.CenterVertically){
                                Icon(androidx.compose.ui.res.painterResource(R.drawable.wordmark),Words("app.name"),modifier=Modifier.size(34.dp,24.dp),tint=s.c("ink"));Spacer(Modifier.width(s.gap("s"))); Caption(Words("app.latin"))
                                Spacer(Modifier.weight(1f));if(wide) Tabs(t,true)
                            }
                            HorizontalDivider(color=s.c("line"))
                            Box(Modifier.weight(1f).fillMaxWidth(),contentAlignment=Alignment.TopCenter){Box(if(wide)Modifier else Modifier.widthIn(max=(s.d.num("size.boardMax")+2*s.d.num("space.l")).dp)){key(t.tab){ when(t.tab) {
                                "play"->Play(t,wide)
                                "series"->SeriesPage(t,wide)
                                "review"->Review(t,wide)
                                else->Settings(t)
                            }}}}
                            if(!wide) Surface(Modifier.align(Alignment.CenterHorizontally).widthIn(max=s.d.num("size.boardMax").dp).fillMaxWidth().padding(horizontal=s.gap("m"),vertical=s.gap("xs")),shape=RoundedCornerShape(50),color=s.c("surface"),shadowElevation=3.dp){
                                Row(Modifier.fillMaxWidth().height(s.d.num("size.tabBar").dp),verticalAlignment=Alignment.CenterVertically){Tabs(t,false)}
                            }
                        }
                        t.picker?.let{Chooser(t,it)}
                        t.errorKey?.let{Surface(Modifier.align(Alignment.TopCenter).padding(s.gap("l")).clickable{t.errorKey=null},shape=RoundedCornerShape(50),shadowElevation=4.dp){Text(Words(it),Modifier.padding(s.gap("m")))}}
                        t.update?.let{UpdateDialog(t,it)}
                    }
                }
            }
        }
    }
}
@Composable private fun RowScope.Tabs(t:Table,wide:Boolean) {
    val s=LocalSkin.current
    for(k in listOf("play","series","review","settings")){
        val active=t.tab==k
        Column((if(wide)Modifier.width(84.dp) else Modifier.weight(1f)).padding(2.dp).heightIn(min=s.d.num("size.target").dp)
            .background(if(active)s.c("surfaceSunken") else Color.Transparent,RoundedCornerShape(50)).clickable{t.navigate(k)},verticalArrangement=Arrangement.Center,horizontalAlignment=Alignment.CenterHorizontally){
            if(!wide)Glyph(k,if(active)s.c("ink") else s.c("muted"),Modifier.size(21.dp))
            Text(Words("nav."+k),fontSize=s.d.num("type.label.size").sp,color=if(active)s.c("ink") else s.c("muted"),fontWeight=if(active)FontWeight.SemiBold else FontWeight.Normal)
        }
    }
}
@OptIn(ExperimentalMaterial3Api::class)
@Composable fun Chooser(t:Table,slot:Int){
    val s=LocalSkin.current;val d=s.d;var address by remember(slot){mutableStateOf("")}
    val selected=when(slot){0->t.view.black;1->t.view.white;2->t.a;else->t.b}
    ModalBottomSheet(onDismissRequest={t.picker=null},sheetState=rememberModalBottomSheetState(skipPartiallyExpanded=true),containerColor=s.c("surfaceRaised")){
        Column(Modifier.navigationBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(horizontal=s.gap("xl"),vertical=s.gap("s")),verticalArrangement=Arrangement.spacedBy(s.gap("s"))){
            Title(Words("seat.title"),true)
            fun pick(x:Seat){t.select(slot,x)}
            @Composable fun Option(x:Seat,k:String,note:String=""){
                Row(Modifier.fillMaxWidth().clickable{pick(x)}.heightIn(min=s.d.num("size.target").dp),verticalAlignment=Alignment.CenterVertically){
                    Glyph(k,s.c("muted"));Spacer(Modifier.width(s.gap("l")));Column(Modifier.weight(1f)){Text(d.seat(x,slot==1 && t.view.black==Seat.Human));if(note!="")Caption(note)}
                    RadioButton(selected==x,onClick=null)
                }
            }
            Option(Seat.Human,"human")
            Level.entries.forEach{Option(Seat.Verum(it),"engine",d.text("level."+it.name.lowercase()+".note"))}
            t.urls.forEach{Option(Seat.Remote(it),"remote",it)}
            OutlinedTextField(address,{address=it},label={Text(Words("seat.remote.add"))},placeholder={Text(Words("seat.remote.placeholder"))},singleLine=true,modifier=Modifier.fillMaxWidth())
            Button(onClick={pick(Seat.Remote(address.trim()))},enabled=runCatching { val u=java.net.URI(address);u.scheme in listOf("ws","wss") && !u.host.isNullOrBlank() && u.userInfo==null }.getOrDefault(false)){Text(Words("action.done"))}
        }
    }
}
@Composable fun Settings(t:Table){
    val s=LocalSkin.current;val ctx=LocalContext.current;var license by remember{mutableStateOf(false)}
    if(license)AlertDialog(onDismissRequest={license=false},title={Text(Words("settings.license"))},text={
        val document=remember{ctx.assets.open("LICENSE").bufferedReader().use{it.readText()}}
        Text(document,Modifier.heightIn(max=420.dp).verticalScroll(rememberScrollState()))
    },confirmButton={TextButton(onClick={license=false}){Text(Words("action.done"))}})
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(s.gap("xl")),verticalArrangement=Arrangement.spacedBy(s.gap("l"))){
        Title(Words("nav.settings"),true);Title(Words("settings.appearance"))
        Row(horizontalArrangement=Arrangement.spacedBy(s.gap("s"))){for(k in listOf("system","light","dark"))FilterChip(t.theme==k,{t.themeTo(k)},label={Text(Words("settings.theme."+k))})}
        HorizontalDivider();Title(Words("settings.board"))
        for(k in listOf("show_legal","show_suggestion","show_coords","show_details","haptics","sound")){
            Row(Modifier.fillMaxWidth().clickable{t.toggle(k)},verticalAlignment=Alignment.CenterVertically){Text(Words("settings."+k),Modifier.weight(1f));Switch(t.enabled(k),onCheckedChange={t.toggle(k)})}
        }
        HorizontalDivider();Title(Words("settings.engines"));if(t.urls.isEmpty())Caption(Words("settings.engines.none"))
        else t.urls.forEach{Caption(it)}
        HorizontalDivider();Title(Words("settings.about"));Caption(Words("settings.version","version" to s.d.product.getString("version")))
        TextButton(onClick={t.checkUpdate(asked=true)}){Text(Words("update.check"))}
        for((k,path) in listOf("license" to "","integration" to "/protocol/","other_clients" to "")){
            TextButton(onClick={if(k=="license")license=true else ctx.startActivity(Intent(Intent.ACTION_VIEW,Uri.parse(s.d.product.getString("origin")+path)))}){Text(Words("settings."+k))}
        }
    }
}
@Composable fun UpdateDialog(t:Table,u:Table.Update){
    val ctx=LocalContext.current;val current=LocalSkin.current.d.product.getString("version");val close={t.update=null}
    AlertDialog(onDismissRequest=close,
        title={Text(when(u){is Table.Update.Found->Words("update.found","version" to u.version);Table.Update.Checking->Words("update.checking");Table.Update.Latest->Words("update.latest");Table.Update.Offline->Words("update.check")})},
        text=when(u){is Table.Update.Found->{{Text(Words("update.found.detail","current" to current))}};Table.Update.Checking->{{LinearProgressIndicator(Modifier.fillMaxWidth())}};Table.Update.Latest->{{Text(Words("settings.version","version" to current))}};Table.Update.Offline->{{Text(Words("update.offline"))}}},
        confirmButton={if(u is Table.Update.Found)TextButton(onClick={close();ctx.startActivity(Intent(Intent.ACTION_VIEW,Uri.parse(u.url)))}){Text(Words("update.download"))} else if(u!=Table.Update.Checking)TextButton(onClick=close){Text(Words("action.done"))}},
        dismissButton=if(u is Table.Update.Found){{TextButton(onClick=close){Text(Words("update.later"))}}} else null)
}
@Composable fun Files(t:Table) {
    val ctx=LocalContext.current;val scope=rememberCoroutineScope()
    val open=rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()){uri->if(uri!=null)scope.launch{
        runCatching {val bytes=withContext(Dispatchers.IO){ctx.contentResolver.openInputStream(uri)!!.use{it.readBytes()} };t.load(bytes)}.onFailure{t.errorKey="file.failed"}
    }}
    val save=rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")){uri->if(uri!=null)scope.launch{
        runCatching{val bytes=t.bytes();withContext(Dispatchers.IO){ctx.contentResolver.openOutputStream(uri,"wt")!!.use{it.write(bytes)}}}.onFailure{t.errorKey="file.failed"}
    }}
    Row{TextButton(onClick={open.launch(arrayOf("*/*"))}){Text(Words("action.import"))};TextButton(onClick={save.launch("verum.games")}){Text(Words("action.export"))}}
}
