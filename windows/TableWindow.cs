using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Verum.Kernel;
using Windows.Foundation;
using Windows.System;
using static Verum.Design;
using GridLength=Microsoft.UI.Xaml.GridLength;

namespace Verum;

internal sealed partial class TableWindow : Window
{
    int sounded;
    readonly Grid root=new(),header=new(),body=new();readonly Table table=new();Board board;
    Preferences pref=Preferences.Load();string page="play";bool loaded;
    Seat a=new Seat.Verum(Level.Novice),b=new Seat.Verum(Level.Casual);uint pairs=1;double seconds=2;
    int cursor=-1;Flyout? chooser;
    static Geometry Wordmark => (Geometry)Microsoft.UI.Xaml.Markup.XamlBindingHelper.ConvertValue(typeof(Geometry),System.Xml.Linq.XDocument.Load(System.IO.Path.Combine(AppContext.BaseDirectory,"Assets/Wordmark.svg")).Root!.Elements().First().Attribute("d")!.Value);
    bool Dark=>root.ActualTheme==ElementTheme.Dark;
    bool Narrow=>root.ActualWidth<N("breakpoint.medium");
    SolidColorBrush Ink(string role)=>new(ColorOf("color."+(Dark?"dark":"light")+"."+role));
    static void Identify(DependencyObject e,string name)=>AutomationProperties.SetAutomationId(e,name);
    static StackPanel Stack(double gap=0,bool row=false)=>new(){Spacing=gap,Orientation=row?Orientation.Horizontal:Orientation.Vertical};
    TextBlock Text(string label,string style="body",string color="ink"){
        var t=new TextBlock{Text=label,FontSize=N("type."+style+".size"),Foreground=Ink(color),FontFamily=new FontFamily("Segoe UI Variable, Microsoft YaHei UI"),TextWrapping=TextWrapping.Wrap,VerticalAlignment=VerticalAlignment.Center};
        if(style is "heading" or "title")t.FontWeight=Microsoft.UI.Text.FontWeights.SemiBold;Microsoft.UI.Xaml.Documents.Typography.SetNumeralAlignment(t,FontNumeralAlignment.Tabular);return t;
    }
    Button Button(string label,Action? click=null,string id="",bool primary=false){
        var b=new Button{Content=label,MinHeight=N("size.control"),CornerRadius=new(N("radius.control")),Padding=new(N("space.m"),N("space.xs"),N("space.m"),N("space.xs")),Foreground=Ink(primary?"onAction":"ink"),Background=Ink(primary?"action":"surface"),BorderThickness=new(0)};
        if(id!="")Identify(b,id);if(click!=null)b.Click+=(_,_)=>click();return b;
    }
    public TableWindow(){
        board=new(table);Title=T("app.name");SystemBackdrop=new MicaBackdrop();ExtendsContentIntoTitleBar=true;
        AppWindow.SetIcon(System.IO.Path.Combine(AppContext.BaseDirectory,"Assets/Verum.ico"));
        root.RowDefinitions.Add(new(){Height=new GridLength(N("size.header"))});root.RowDefinitions.Add(new(){Height=new GridLength(1,GridUnitType.Star)});
        root.Children.Add(header);root.Children.Add(body);Grid.SetRow(body,1);Content=root;SetTheme();table.Suggest=pref.Suggest;
        root.Loaded+=(_,_)=>{loaded=true;table.Run();};root.SizeChanged+=(_,_)=>{if(loaded)Draw();};root.ActualThemeChanged+=(_,_)=>{if(loaded)Draw();};
        table.Changed+=()=>{if(loaded)Draw();};Closed+=(_,_)=>{loaded=false;table.Stop();};
        Key(VirtualKey.Z,VirtualKeyModifiers.Control,table.Undo);Key(VirtualKey.N,VirtualKeyModifiers.Control,NewGame);
        foreach(var k in new[]{VirtualKey.Left,VirtualKey.Right,VirtualKey.Up,VirtualKey.Down})Key(k,VirtualKeyModifiers.None,()=>Arrow(k));
        Key(VirtualKey.Enter,VirtualKeyModifiers.None,()=>{if(cursor>=0 && table.Turn is Turn.Human)table.Play((byte)cursor);});
    }
    void Key(VirtualKey k,VirtualKeyModifiers mods,Action call){var acc=new KeyboardAccelerator{Key=k,Modifiers=mods};acc.Invoked+=(_,e)=>{if(mods==VirtualKeyModifiers.None && (page!="play" || root.XamlRoot!=null && FocusManager.GetFocusedElement(root.XamlRoot) is TextBox))return;if(k==VirtualKey.Enter && (cursor<0 || FocusManager.GetFocusedElement(root.XamlRoot) is not Button focus || !AutomationProperties.GetAutomationId(focus).StartsWith("square-")))return;call();e.Handled=true;};root.KeyboardAccelerators.Add(acc);}
    void Arrow(VirtualKey k){if(table.Turn is not Turn.Human h || h.Legal.Length==0)return;var order=k is VirtualKey.Up or VirtualKey.Down?h.Legal.OrderBy(n=>n%8).ThenBy(n=>n/8).ToArray():h.Legal;var step=k is VirtualKey.Left or VirtualKey.Up?-1:1;cursor=order[(Array.IndexOf(order,(byte)cursor)+step+order.Length)%order.Length];var cell=FindBoardButton(board,"square-"+cursor);cell?.Focus(FocusState.Keyboard);}
    static Button? FindBoardButton(DependencyObject o,string id){if(o is Button b && AutomationProperties.GetAutomationId(b)==id)return b;for(int i=0;i<VisualTreeHelper.GetChildrenCount(o);i++){var found=FindBoardButton(VisualTreeHelper.GetChild(o,i),id);if(found!=null)return found;}return null;}
    void SetTheme()=>root.RequestedTheme=pref.Theme switch{"light"=>ElementTheme.Light,"dark"=>ElementTheme.Dark,_=>ElementTheme.Default};
    void Save(Preferences p){pref=p;pref.Save();SetTheme();if(table.Suggest!=pref.Suggest){table.Suggest=pref.Suggest;table.Live();}Draw();}
    void NewGame(){page="play";cursor=-1;table.New();}
    void Go(string next){
        if(page==next)return;var old=page;page=next;
        if(next=="review"){_=table.Review();return;}if(old=="review"){table.Live();return;}Draw();
    }
    bool paintingQueued; (bool dark,bool narrow,string page)? headerStyle;
    void Draw(){if(paintingQueued || !loaded)return; paintingQueued=true;DispatcherQueue.TryEnqueue(()=>{paintingQueued=false;if(loaded)Paint();});}
    void Paint(){
        if(table.View==null || root.ActualWidth<1)return;
        root.Background=Ink("paper");var style=(Dark,Narrow,page);if(headerStyle!=style){headerStyle=style;
        if(header.Children.Count==3){header.Children.RemoveAt(1);header.Children.RemoveAt(0);}
        if(header.ColumnDefinitions.Count==0)
        foreach(var col in new[]{GridLength.Auto,GridLength.Auto,new GridLength(1,GridUnitType.Star)})header.ColumnDefinitions.Add(new(){Width=col});
        header.Padding=new(N("space.m"),0,0,0);header.BorderBrush=Ink("line");header.BorderThickness=new(0,0,0,1);
        var brand=Stack(N("space.s"),true);brand.VerticalAlignment=VerticalAlignment.Center;
        var mark=new Microsoft.UI.Xaml.Shapes.Path{Data=Wordmark,Fill=Ink("ink"),Stretch=Stretch.Uniform,Width=36,Height=26};AutomationProperties.SetName(mark,T("app.name"));brand.Children.Add(mark);if(!Narrow)brand.Children.Add(Text(T("app.latin"),"label","muted"));brand.Margin=new(N("space.s"),0,N("space.l"),0);header.Children.Insert(0,brand);
        var nav=Stack(Narrow?0:N("space.s"),true);Grid.SetColumn(nav,1);header.Children.Insert(1,nav);
        foreach(var key in new[]{"play","series","review","settings"}){var btn=Button(T("nav."+key),()=>Go(key),"nav-"+key);btn.Background=Ink(key==page?"surface":"paper");btn.Foreground=Ink(key==page?"ink":"muted");if(key==page)btn.FontWeight=Microsoft.UI.Text.FontWeights.SemiBold;nav.Children.Add(btn);}
        if(header.Children.Count==2){var drag=new Grid{Background=new SolidColorBrush(Microsoft.UI.Colors.Transparent)};Grid.SetColumn(drag,2);header.Children.Add(drag);SetTitleBar(drag);}}
        body.Children.Clear();
        if(page=="settings"){body.Children.Add(Scroll(Settings()));return;}
        if(page=="series" && table.Contest==null){var setup=Stack(N("space.l"));setup.Width=Math.Max(220,Math.Min(540,root.ActualWidth-2*N("space.xl")));setup.Margin=new(N("space.xl"));setup.HorizontalAlignment=HorizontalAlignment.Center;SeriesPanel(setup);body.Children.Add(Scroll(setup));return;}
        var wide=!Narrow;double space=N(wide?"space.xl":"space.m");
        double w=wide?Math.Min(N("size.boardMax"),Math.Min(Math.Max(252,root.ActualHeight-240),(root.ActualWidth-space*4)*.59)):Math.Max(220,root.ActualWidth-space*2-16);
        double iw=wide?Math.Max(240,Math.Min(N("size.inspector"),root.ActualWidth-w-space*4)):w;
        var pane=Stack(wide?N("space.xxl"):space,wide);pane.HorizontalAlignment=HorizontalAlignment.Center;pane.VerticalAlignment=VerticalAlignment.Top;pane.Margin=new(space);
        var stage=Stack(N("space.s"));stage.Width=w;pane.Children.Add(stage);
        var inspect=Stack(N("space.l"));inspect.Width=iw;pane.Children.Add(inspect);
        var v=table.View;if(pref.Sound && v.Plies.Length>sounded){ElementSoundPlayer.State=ElementSoundPlayerState.On;ElementSoundPlayer.Play(ElementSoundKind.Invoke);}sounded=v.Plies.Length;int i=table.Index;var p=v.Positions[i];
        stage.Children.Add(Seats(v,p));
        // A board instance belongs to a single host between renders.
        board=new Board(table){Previous=board.Previous};
        var area=new Grid{Width=w,Height=w};area.Children.Add(board);stage.Children.Add(area);
        var hint=table.Preview==null && i==v.Plies.Length?table.Hint:null;
        board.Draw(v,i,pref,Dark,hint,table.Heat);
        var value=ReadScore(v,i,hint);var bar=new Grid{Height=N("board.valueBar.height"),Background=Ink("surfaceSunken"),Margin=new(N("space.l"),0,0,0)};
        var fill=new Border{Width=Math.Max(1,(w-N("space.l"))*(.5+.5*Math.Tanh((value?.score??0)/2000.0))),HorizontalAlignment=HorizontalAlignment.Left,Background=Ink("ink")};bar.Children.Add(fill);stage.Children.Add(bar);
        var tools=Stack(N("space.xs"),true);tools.HorizontalAlignment=HorizontalAlignment.Center;
        if(table.Preview!=null){tools.Children.Add(Button(T("action.back_to_game"),()=>{page="play";table.Live();},"back-live"));tools.Children.Add(Button(T("action.redo_here"),()=>{page="play";table.Branch();},"branch",true));}
        else{tools.Children.Add(Button(T("action.undo"),table.Undo,"undo"));tools.Children.Add(Button(T("action.hint"),table.HintMode,"hint",table.Heat));tools.Children.Add(Button(T("action.new"),NewGame,"new",true));
            if(v.Black is not Seat.Human && v.White is not Seat.Human || table.Paused)tools.Children.Add(Button(T(table.Paused?"action.resume":"action.pause"),table.Pause,"pause"));}
        stage.Children.Add(tools);
        if(table.Notice!=null && table.Preview==null && v.Result==null){var notice=Card(table.Notice);notice.VerticalAlignment=VerticalAlignment.Top;area.Children.Add(notice);}
        if(v.Result!=null && table.Preview==null && !table.Reviewing){var over=Stack(N("space.m"));over.Children.Add(Text(Table.Result(v),"title"));over.Children.Add(Button(T("play.over.review"),()=>Go("review"),"over-review"));over.Children.Add(Button(T("play.over.again"),NewGame,"again"));area.Children.Add(Card(over));}
        if(page=="series")SeriesPanel(inspect);
        if(page=="review")ReviewPanel(inspect);
        if(page=="play"){
            var suggestion=hint?.Reply.Best is {} best && pref.Suggest?T("play.suggest",("move",Table.Square(best))):T("play.move_number",("n",i+(v.Result==null?1:0)));inspect.Children.Add(Text(suggestion,"title"));
            if(value!=null)inspect.Children.Add(Text(Lead(value.Value),"body","muted"));
            if(pref.Details && hint!=null)inspect.Children.Add(Text(T("play.details",("seconds",(hint.ElapsedMs/1000).ToString("0.0"))),"caption","muted"));
        }
        Chart(inspect,v,i,iw);Moves(inspect,v,i);
        body.Children.Add(Scroll(pane));
    }
    static ScrollViewer Scroll(UIElement e)=>new(){Content=e,HorizontalScrollMode=ScrollMode.Disabled,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled,VerticalScrollBarVisibility=ScrollBarVisibility.Auto};
    Border Card(object content)=>new(){Child=content is UIElement u?u:Text(content.ToString()!,"heading"),CornerRadius=new(N("radius.card")),Padding=new(N("space.l")),Margin=new(N("space.l")),Background=Ink("surfaceRaised"),HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center,BorderBrush=Ink("line"),BorderThickness=new(1)};
    Microsoft.UI.Xaml.Shapes.Ellipse Stone(Side side)=>new(){Width=15,Height=15,VerticalAlignment=VerticalAlignment.Center,Fill=new SolidColorBrush(ColorOf(side==Side.Black?"board.disc.black.mid":"board.disc.white.mid")),Stroke=Ink("faint"),StrokeThickness=.8};
    Grid Seats(GameView v,PositionView p){
        var row=new Grid();foreach(var width in new[]{new GridLength(1,GridUnitType.Star),GridLength.Auto,new GridLength(1,GridUnitType.Star)})row.ColumnDefinitions.Add(new(){Width=width});
        foreach(var side in new[]{Side.Black,Side.White}){bool black=side==Side.Black;var seat=black?v.Black:v.White;
            var grp=Stack(0);var btn=Button(Table.Name(seat,!black && v.Black is Seat.Human),null,black?"black-seat":"white-seat");btn.Background=Ink("paper");btn.Click+=(_,_)=>Choose(btn,seat,x=>table.SeatAt(side,x));grp.Children.Add(btn);
            var count=Text((black?p.BlackCount:p.WhiteCount).ToString(),"display",p.Turn==side?"ink":"muted");count.HorizontalAlignment=black?HorizontalAlignment.Left:HorizontalAlignment.Right;
            var stripe=Stack(N("space.s"),true);stripe.HorizontalAlignment=black?HorizontalAlignment.Left:HorizontalAlignment.Right;
            if(!black)stripe.Children.Add(count);if(black)stripe.Children.Add(Stone(side));stripe.Children.Add(grp);if(black)stripe.Children.Add(count);else stripe.Children.Add(Stone(side));
            Grid.SetColumn(stripe,black?0:2);row.Children.Add(stripe);}
        var ply=Text(T("play.move_number",("n",table.Index+(v.Result==null?1:0))),"label","muted");Grid.SetColumn(ply,1);row.Children.Add(ply);return row;
    }
    static (int score,bool exact)? ReadScore(GameView v,int i,Analysis? advice){if(advice?.Reply.Value is int h)return(h*(v.Positions[i].Turn==Side.Black?1:-1),advice.Reply.Exact);
        if(i==v.Plies.Length && v.Result?.BlackDiscs is int final)return(final*100,true);if(i<v.Plies.Length && v.Plies[i].Value is int value)return(value*(v.Positions[i].Turn==Side.Black?1:-1),v.Plies[i].Exact);return null;}
    static string Lead((int score,bool exact) v){var s=v.score;return T(v.exact?(s==0?"play.sure.draw":s>0?"play.sure.black_wins":"play.sure.white_wins"):(s==0?"play.lead.even":s>0?"play.lead.black":"play.lead.white"),("discs",Math.Abs(Discs(s))));}
    void Chart(StackPanel host,GameView v,int index,double width){
        var title=Text(T("play.chart"),"heading");host.Children.Add(title);var c=new Canvas{Width=width,Height=180,Background=Ink("surface")};Identify(c,"chart");
        double max=Math.Max(400,v.Plies.Select(p=>Math.Abs(p.Value??0)).DefaultIfEmpty().Max()),span=Math.Max(1,v.Plies.Length);
        double X(int n)=>8+(width-16)*n/span;void Line(double x,double y,double xx,double yy,string col,double weight)=>c.Children.Add(new Line{X1=x,Y1=y,X2=xx,Y2=yy,Stroke=Ink(col),StrokeThickness=weight});
        Line(0,90,width,90,"line",1);double? lx=null,ly=null;
        for(int n=0;n<=v.Plies.Length;n++){if(ReadScore(v,n,null) is not {} sample)continue;double y=90-Math.Clamp(sample.score/max,-1,1)*62;
            if(lx!=null)Line(lx.Value,ly!.Value,X(n),y,"ink",2);lx=X(n);ly=y;}Line(X(index),6,X(index),174,"action",1);
        foreach(var (key,y) in new[]{("black",4d),("white",152d)}){var l=Text(T("play.chart."+key),"caption","muted");Canvas.SetLeft(l,8);Canvas.SetTop(l,y);c.Children.Add(l);}
        c.PointerPressed+=(_,e)=>table.Inspect((int)Math.Round(Math.Clamp((e.GetCurrentPoint(c).Position.X-8)/(width-16),0,1)*span));host.Children.Add(c);
    }
    void Moves(StackPanel host,GameView v,int index){
        host.Children.Add(Text(T("play.moves"),"heading"));var grid=new Grid{ColumnSpacing=3,RowSpacing=3};const int cols=4;
        for(int i=0;i<cols;i++)grid.ColumnDefinitions.Add(new(){Width=new(1,GridUnitType.Star)});
        Button? active=null;for(int j=0;j<v.Plies.Length;j++){if(j%cols==0)grid.RowDefinitions.Add(new(){Height=GridLength.Auto});int n=j+1;
            var button=Button(n+"  "+Table.Square(v.Plies[j].Mv),()=>table.Inspect(n),"move-"+n,n==index);
            button.FontSize=N("type.caption.size");button.Padding=new(3);button.HorizontalAlignment=HorizontalAlignment.Stretch;Grid.SetRow(button,j/cols);Grid.SetColumn(button,j%cols);grid.Children.Add(button);if(n==index)active=button;}
        var scroll=Scroll(grid);scroll.MaxHeight=172;if(active!=null){int row=(index-1)/cols;scroll.Loaded+=(_,_)=>scroll.ChangeView(null,Math.Clamp((row+1)*(N("size.control")+3)-scroll.ViewportHeight,0,scroll.ScrollableHeight),null,true);}host.Children.Add(scroll);
    }
}