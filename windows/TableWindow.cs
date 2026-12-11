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
    readonly InfoBar notice=new(){IsOpen=false,Severity=InfoBarSeverity.Informational,VerticalAlignment=VerticalAlignment.Top,HorizontalAlignment=HorizontalAlignment.Center,MaxWidth=560};string? checkNote;
    static Geometry Wordmark => (Geometry)Microsoft.UI.Xaml.Markup.XamlBindingHelper.ConvertValue(typeof(Geometry),System.Xml.Linq.XDocument.Load(System.IO.Path.Combine(AppContext.BaseDirectory,"Assets/Wordmark.svg")).Root!.Elements().First().Attribute("d")!.Value);
    readonly Palette colors=new();
    bool Dark=>root.ActualTheme==ElementTheme.Dark;
    bool Narrow=>root.ActualWidth<N("breakpoint.medium");
    SolidColorBrush Ink(string role)=>colors.Brush("color.$."+role);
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
        board=new(table,colors);Title=T("app.name");SystemBackdrop=new MicaBackdrop();ExtendsContentIntoTitleBar=true;
        AppWindow.SetIcon(System.IO.Path.Combine(AppContext.BaseDirectory,"Assets/Verum.ico"));
        root.RowDefinitions.Add(new(){Height=new GridLength(N("size.header"))});root.RowDefinitions.Add(new(){Height=new GridLength(1,GridUnitType.Star)});
        root.Children.Add(header);root.Children.Add(body);Grid.SetRow(body,1);Content=root;SetTheme();table.Suggest=pref.Suggest;
        root.Loaded+=(_,_)=>{loaded=true;ApplyTheme();table.Run();};root.SizeChanged+=(_,_)=>{if(loaded)Draw();};root.ActualThemeChanged+=(_,_)=>{if(loaded)ApplyTheme();};
        notice.Margin=new(N("space.l"));notice.Background=Ink("surfaceRaised");notice.BorderBrush=Ink("line");notice.CornerRadius=new(N("radius.card"));notice.Shadow=new ThemeShadow();notice.Translation=new System.Numerics.Vector3(0,0,32);root.Children.Add(notice);Grid.SetRow(notice,1);Updates.Changed+=()=>DispatcherQueue.TryEnqueue(Offer);
        table.Changed+=()=>{if(loaded)Draw();};Closed+=(_,_)=>{loaded=false;table.Stop();};
        Key(VirtualKey.Z,VirtualKeyModifiers.Control,table.Undo);Key(VirtualKey.N,VirtualKeyModifiers.Control,NewGame);
        foreach(var k in new[]{VirtualKey.Left,VirtualKey.Right,VirtualKey.Up,VirtualKey.Down})Key(k,VirtualKeyModifiers.None,()=>Arrow(k));
        Key(VirtualKey.Enter,VirtualKeyModifiers.None,()=>{if(cursor>=0 && table.Turn is Turn.Human)table.Play((byte)cursor);});
    }
    /** A fetched release is offered once, over whatever page is open. */
    void Offer(){notice.Title=T("update.ready",("version",Updates.Ready!));notice.Message=T("update.ready.detail");notice.ActionButton=Button(T("update.restart"),Updates.RestartNow,"update-restart",true);notice.IsOpen=true;}
    async Task CheckNow(){checkNote=T("update.checking");Draw();var found=await Updates.Check();checkNote=found switch{Updates.Outcome.Ready=>T("update.ready",("version",Updates.Ready!)),Updates.Outcome.Latest=>T("update.latest"),Updates.Outcome.Offline=>T("update.offline"),_=>T("update.portable")};Draw();}
    void Key(VirtualKey k,VirtualKeyModifiers mods,Action call){var acc=new KeyboardAccelerator{Key=k,Modifiers=mods};acc.Invoked+=(_,e)=>{if(mods==VirtualKeyModifiers.None && (page!="play" || root.XamlRoot!=null && FocusManager.GetFocusedElement(root.XamlRoot) is TextBox))return;if(k==VirtualKey.Enter && (cursor<0 || FocusManager.GetFocusedElement(root.XamlRoot) is not Button focus || !AutomationProperties.GetAutomationId(focus).StartsWith("square-")))return;call();e.Handled=true;};root.KeyboardAccelerators.Add(acc);}
    void Arrow(VirtualKey k){if(table.Turn is not Turn.Human h || h.Legal.Length==0)return;var order=k is VirtualKey.Up or VirtualKey.Down?h.Legal.OrderBy(n=>n%8).ThenBy(n=>n/8).ToArray():h.Legal;var step=k is VirtualKey.Left or VirtualKey.Up?-1:1;cursor=order[(Array.IndexOf(order,(byte)cursor)+step+order.Length)%order.Length];var cell=FindBoardButton(board,"square-"+cursor);cell?.Focus(FocusState.Keyboard);}
    static Button? FindBoardButton(DependencyObject o,string id){if(o is Button b && AutomationProperties.GetAutomationId(b)==id)return b;for(int i=0;i<VisualTreeHelper.GetChildrenCount(o);i++){var found=FindBoardButton(VisualTreeHelper.GetChild(o,i),id);if(found!=null)return found;}return null;}
    void ApplyTheme(){
        colors.Use(Dark);body.Background=Ink("paper");header.Background=colors.Brush("title-wash");
        root.Background=Microsoft.UI.Composition.SystemBackdrops.MicaController.IsSupported()?null:Ink("paper");
        var chrome=AppWindow.TitleBar;
        chrome.ButtonBackgroundColor=Microsoft.UI.Colors.Transparent;chrome.ButtonInactiveBackgroundColor=Microsoft.UI.Colors.Transparent;
        chrome.ButtonForegroundColor=Ink("ink").Color;chrome.ButtonInactiveForegroundColor=Ink("muted").Color;
        chrome.ButtonHoverBackgroundColor=Ink("surfaceRaised").Color;chrome.ButtonHoverForegroundColor=Ink("ink").Color;
        chrome.ButtonPressedBackgroundColor=Ink("surfaceSunken").Color;chrome.ButtonPressedForegroundColor=Ink("ink").Color;
        int darkCaption=Dark?1:0;
        DwmSetWindowAttribute(WinRT.Interop.WindowNative.GetWindowHandle(this),20,ref darkCaption,sizeof(int));
    }
    [System.Runtime.InteropServices.LibraryImport("dwmapi.dll")]
    private static partial int DwmSetWindowAttribute(nint handle,int attribute,ref int value,int size);
    void SetTheme()=>root.RequestedTheme=pref.Theme switch{"light"=>ElementTheme.Light,"dark"=>ElementTheme.Dark,_=>ElementTheme.Default};
    void Save(Preferences p){pref=p;pref.Save();SetTheme();if(table.Suggest!=pref.Suggest){table.Suggest=pref.Suggest;table.Live();}Draw();}
    void NewGame(){page="play";cursor=-1;table.New();}
    void Go(string next){
        if(page==next)return;var old=page;page=next;
        if(next=="review"){_=table.Review();return;}if(old=="review"){table.Live();return;}Draw();
    }
    readonly Grid dragRegion=new();
    readonly StackPanel brandSlot=Stack(8,true),navSlot=Stack(4,true),settingsSlot=Stack(0,true);
    static SolidColorBrush ClearBrush()=>new(Microsoft.UI.Colors.Transparent);
    void Header(){
        var style=(Narrow,page);
        if(headerStyle==style)return;headerStyle=style;
        if(header.ColumnDefinitions.Count==0){
            foreach(var col in new[]{GridLength.Auto,GridLength.Auto,new GridLength(1,GridUnitType.Star),GridLength.Auto})header.ColumnDefinitions.Add(new(){Width=col});
            var parts=new FrameworkElement[]{brandSlot,navSlot,dragRegion,settingsSlot};
            for(int n=0;n<parts.Length;n++){Grid.SetColumn(parts[n],n);header.Children.Add(parts[n]);}
            dragRegion.Background=ClearBrush();SetTitleBar(dragRegion);
        }
        header.Padding=new(N("space.l"),0,Math.Max(N("space.m"),AppWindow.TitleBar.RightInset/(root.XamlRoot?.RasterizationScale??1)),0);
        header.BorderBrush=Ink("line");header.BorderThickness=new(0,0,0,1);
        brandSlot.Children.Clear();navSlot.Children.Clear();settingsSlot.Children.Clear();
        brandSlot.VerticalAlignment=VerticalAlignment.Center;brandSlot.Margin=new(0,0,N(Narrow?"space.xs":"space.xl"),0);
        var mark=new Microsoft.UI.Xaml.Shapes.Path{Data=Wordmark,Fill=Ink("ink"),Stretch=Stretch.Uniform,Width=36,Height=26};
        AutomationProperties.SetName(mark,T("app.name"));brandSlot.Children.Add(mark);if(!Narrow)brandSlot.Children.Add(Text(T("app.latin"),"label","muted"));
        foreach(var key in new[]{"play","series","review","settings"}){
            var btn=Button(T("nav."+key),()=>Go(key),"nav-"+key);Flat(btn);btn.Foreground=Ink(key==page?"ink":"muted");
            var caption=Text(T("nav."+key),"body",key==page?"ink":"muted");if(key==page)caption.FontWeight=Microsoft.UI.Text.FontWeights.SemiBold;
            btn.UseSystemFocusVisuals=false;btn.CornerRadius=new(0);btn.Content=caption;AutomationProperties.SetName(btn,T("nav."+key));
            btn.GotFocus+=(_,_)=>caption.TextDecorations=btn.FocusState==FocusState.Keyboard?Windows.UI.Text.TextDecorations.Underline:Windows.UI.Text.TextDecorations.None;btn.LostFocus+=(_,_)=>caption.TextDecorations=Windows.UI.Text.TextDecorations.None;
            (key=="settings"?settingsSlot:navSlot).Children.Add(btn);
        }
    }
    void Flat(Button button){
        button.Background=ClearBrush();button.BorderThickness=new(0);button.FocusVisualPrimaryThickness=new(0,0,0,1);
        button.FocusVisualSecondaryThickness=new(0);button.FocusVisualPrimaryBrush=Ink("muted");
    }
    Microsoft.UI.Xaml.Shapes.Path Glyph(string glyph,Brush ink)=>new(){Data=(Geometry)Microsoft.UI.Xaml.Markup.XamlBindingHelper.ConvertValue(typeof(Geometry),At("glyph."+glyph).GetString()!),Stroke=ink,StrokeThickness=1.4,Stretch=Stretch.Uniform,Width=15,Height=15,VerticalAlignment=VerticalAlignment.Center};
    Button Tool(string key,string glyph,Action action,string id,bool primary=false,bool selected=false){
        var button=Button(T(key),action,id,primary);Flat(button);
        if(primary)button.Background=Ink("action");else if(selected)button.Background=Ink("ink");
        var ink=Ink(primary?"onAction":selected?"paper":"ink");var row=Stack(N("space.xs"),true);
        var icon=Glyph(glyph,ink);
        row.Children.Add(icon);row.Children.Add(Text(T(key),"label",primary?"onAction":selected?"paper":"ink"));button.Content=row;AutomationProperties.SetName(button,T(key));return button;
    }
    bool restorePlotFocus;
    bool paintingQueued; (bool narrow,string page)? headerStyle;
    void Draw(){if(paintingQueued || !loaded)return; paintingQueued=true;DispatcherQueue.TryEnqueue(()=>{paintingQueued=false;if(loaded)Paint();});}
    void Paint(){
        if(table.View==null || root.ActualWidth<1)return;
        Header();
        body.Children.Clear();
        if(page=="review"){body.Children.Add(Scroll(ReviewPage()));return;}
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
        board=new Board(table,colors){Previous=board.Previous};
        var area=new Grid{Width=w,Height=w};area.Children.Add(board);stage.Children.Add(area);
        var hint=table.Preview==null && i==v.Plies.Length?table.Hint:null;
        board.Draw(v,i,pref,hint,table.Heat);
        var value=ReadScore(v,i,hint);var bar=new Grid{Height=N("board.valueBar.height"),Background=Ink("surfaceSunken"),Margin=new(N("space.l"),0,0,0)};
        var fill=new Border{Width=Math.Max(1,(w-N("space.l"))*(.5+.5*Math.Tanh((value?.score??0)/2000.0))),HorizontalAlignment=HorizontalAlignment.Left,Background=Ink("ink")};bar.Children.Add(fill);stage.Children.Add(bar);
        if(value is {} verdict){var lead=Text(Lead(verdict),"label");lead.Margin=new(N("space.l"),N("space.xs"),0,0);stage.Children.Add(lead);}
        var tools=Stack(N("space.xs"),true);tools.HorizontalAlignment=HorizontalAlignment.Center;
        tools.Children.Add(Tool("action.undo","undo",table.Undo,"undo"));
        var branch=Tool("action.redo_here","branch",()=>{page="play";table.Branch();},"branch");branch.IsEnabled=table.Preview!=null;tools.Children.Add(branch);
        var advice=Tool("action.hint","hint",table.HintMode,"hint",false,table.Heat);advice.IsEnabled=table.Preview==null;tools.Children.Add(advice);tools.Children.Add(Tool("action.new","new",NewGame,"new",true));stage.Children.Add(tools);
        if(table.Preview!=null)stage.Children.Add(Button(T("action.back_to_game"),()=>{page="play";table.Live();},"back-live"));
        else if(v.Black is not Seat.Human && v.White is not Seat.Human || table.Paused)stage.Children.Add(Button(T(table.Paused?"action.resume":"action.pause"),table.Pause,"pause"));
        if(table.Notice!=null && table.Preview==null && v.Result==null){var notice=Card(table.Notice);notice.VerticalAlignment=VerticalAlignment.Top;area.Children.Add(notice);}
        if(v.Result!=null && table.Preview==null && !table.Reviewing){var over=Stack(N("space.m"));over.Children.Add(Text(Table.Result(v),"title"));over.Children.Add(Button(T("play.over.review"),()=>Go("review"),"over-review"));over.Children.Add(Button(T("play.over.again"),NewGame,"again"));area.Children.Add(Card(over));}
        if(page=="series")SeriesPanel(inspect);
        if(page=="play"){
            if(hint?.Reply.Best is {} best && pref.Suggest){inspect.Children.Add(Text(T("play.suggest",("move","")).Trim(),"heading"));
                var rec=Stack(N("space.m"),true);rec.Children.Add(Stone(p.Turn,34));var summary=Stack(0);summary.Children.Add(Text(Table.Square(best),"title"));
                if(value!=null)summary.Children.Add(Text(Lead(value.Value),"label","muted"));rec.Children.Add(summary);inspect.Children.Add(rec);}
            else inspect.Children.Add(Text(T("play.move_number",("n",i+(v.Result==null?1:0))),"heading"));
            if(pref.Details && hint!=null)inspect.Children.Add(Text(T("play.details",("seconds",(hint.ElapsedMs/1000).ToString("0.0"))),"caption","muted"));
        }
        Chart(inspect,v,i,iw);Moves(inspect,v,i);
        body.Children.Add(Scroll(pane));
    }
    static ScrollViewer Scroll(UIElement e)=>new(){Content=e,HorizontalScrollMode=ScrollMode.Disabled,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled,VerticalScrollBarVisibility=ScrollBarVisibility.Auto};
    Border Card(object content)=>new(){Child=content is UIElement u?u:Text(content.ToString()!,"heading"),CornerRadius=new(N("radius.card")),Padding=new(N("space.l")),Margin=new(N("space.l")),Background=Ink("surfaceRaised"),HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center,BorderBrush=Ink("line"),BorderThickness=new(1)};
    Microsoft.UI.Xaml.Shapes.Ellipse Stone(Side side,double size=12)=>new(){Width=size,Height=size,VerticalAlignment=VerticalAlignment.Center,Fill=Board.Material(side==Side.Black?"black":"white"),Stroke=Ink("faint"),StrokeThickness=.55};
    Grid Seats(GameView v,PositionView p){
        var row=new Grid();foreach(var width in new[]{new GridLength(1,GridUnitType.Star),GridLength.Auto,new GridLength(1,GridUnitType.Star)})row.ColumnDefinitions.Add(new(){Width=width});
        foreach(var side in new[]{Side.Black,Side.White}){
            bool black=side==Side.Black,active=p.Turn==side && v.Result==null;var seat=black?v.Black:v.White;
            var name=Table.Name(seat,!black && v.Black is Seat.Human);var labels=Stack(1);labels.VerticalAlignment=VerticalAlignment.Center;
            var btn=Button(name+" ⌄",null,black?"black-seat":"white-seat");Flat(btn);btn.Padding=new(0);btn.MinHeight=0;btn.FontWeight=Microsoft.UI.Text.FontWeights.SemiBold;
            btn.HorizontalAlignment=black?HorizontalAlignment.Left:HorizontalAlignment.Right;btn.Click+=(_,_)=>Choose(btn,seat,x=>table.SeatAt(side,x));labels.Children.Add(btn);
            var status=Text(active?(seat is Seat.Human?T("play.turn.yours"):T("play.turn.side",("side",Table.SideName(side)))):T(black?"seat.plays_black":"seat.plays_white"),"caption",active?"action":"muted");
            status.HorizontalAlignment=btn.HorizontalAlignment;labels.Children.Add(status);
            var count=Text((black?p.BlackCount:p.WhiteCount).ToString(),"display",active?"ink":"muted");
            double d=Narrow?24:32;var disc=new Border{Width=d+6,Height=d+6,CornerRadius=new(d),BorderThickness=new(active?1.7:0),BorderBrush=Ink("action"),Child=Stone(side,d),VerticalAlignment=VerticalAlignment.Center};
            var stripe=Stack(N(Narrow?"space.xs":"space.s"),true);stripe.VerticalAlignment=VerticalAlignment.Center;stripe.HorizontalAlignment=black?HorizontalAlignment.Left:HorizontalAlignment.Right;
            if(black){stripe.Children.Add(disc);stripe.Children.Add(labels);stripe.Children.Add(count);}else{stripe.Children.Add(count);stripe.Children.Add(labels);stripe.Children.Add(disc);}
            Grid.SetColumn(stripe,black?0:2);row.Children.Add(stripe);
        }
        var ply=Text(T("play.move_number",("n",table.Index+(v.Result==null?1:0))),"label","ink");Grid.SetColumn(ply,1);row.Children.Add(ply);return row;
    }
    static (int score,bool exact)? ReadScore(GameView v,int i,Analysis? advice){if(advice?.Reply.Value is int h)return(h*(v.Positions[i].Turn==Side.Black?1:-1),advice.Reply.Exact);
        if(i==v.Plies.Length && v.Result?.BlackDiscs is int final)return(final*100,true);if(i<v.Plies.Length && v.Plies[i].Value is int value)return(value*(v.Positions[i].Turn==Side.Black?1:-1),v.Plies[i].Exact);return null;}
    static string Lead((int score,bool exact) v){var s=v.score;return T(v.exact?(s==0?"play.sure.draw":s>0?"play.sure.black_wins":"play.sure.white_wins"):(s==0?"play.lead.even":s>0?"play.lead.black":"play.lead.white"),("discs",Math.Abs(Discs(s))));}
    void Chart(StackPanel host,GameView v,int index,double width){
        host.Children.Add(Text(T("play.chart"),"heading"));
        var c=new Canvas{Width=width,Height=196,Background=ClearBrush()};Identify(c,"chart");
        double max=Math.Max(400,Math.Max(v.Plies.Select(p=>Math.Abs(p.Value??0)).DefaultIfEmpty().Max(),Math.Abs(v.Result?.BlackDiscs??0)*100)),span=Math.Max(1,v.Plies.Length);
        double X(int n)=>8+(width-16)*n/span;
        void Line(double x,double y,double xx,double yy,string col,double weight)=>c.Children.Add(new Line{X1=x,Y1=y,X2=xx,Y2=yy,Stroke=Ink(col),StrokeThickness=weight,IsHitTestVisible=false});
        var points=new List<Point>();for(int n=0;n<=v.Plies.Length;n++)if(ReadScore(v,n,null) is {} sample)points.Add(new Point(X(n),98-Math.Clamp(sample.score/max,-1,1)*65));
        if(points.Count>1){var area=new Polygon{Fill=colors.Brush("plot-wash"),IsHitTestVisible=false};
            area.Points.Add(new Point(points[0].X,98));foreach(var pt in points)area.Points.Add(pt);area.Points.Add(new Point(points[^1].X,98));c.Children.Add(area);}
        Line(0,98,width,98,"line",.7);
        for(int n=1;n<points.Count;n++)Line(points[n-1].X,points[n-1].Y,points[n].X,points[n].Y,"ink",1.15);
        Line(X(index),18,X(index),178,"faint",1);
        if(ReadScore(v,index,null) is {} chosen){var marker=new Ellipse{Width=6,Height=6,Fill=Ink("ink"),IsHitTestVisible=false};Canvas.SetLeft(marker,X(index)-3);Canvas.SetTop(marker,95-Math.Clamp(chosen.score/max,-1,1)*65);c.Children.Add(marker);}
        foreach(var (key,y) in new[]{("black",0d),("white",176d)}){var l=Text(T("play.chart."+key),"caption","muted");Canvas.SetTop(l,y);l.IsHitTestVisible=false;c.Children.Add(l);}
        void Select(double x)=>table.Inspect((int)Math.Round(Math.Clamp((x-8)/(width-16),0,1)*span));
        // The curve is the slider's visible track; the native peer supplies arrow keys and range access.
        var scrub=new Slider{Width=width-16,Height=196,Minimum=0,Maximum=span,StepFrequency=1,Value=index,Opacity=.001,IsEnabled=v.Plies.Length>0};
        Canvas.SetLeft(scrub,8);AutomationProperties.SetName(scrub,T("play.chart"));Identify(scrub,"chart-position");c.Children.Add(scrub);
        bool dragging=false;
        scrub.AddHandler(UIElement.PointerPressedEvent,new PointerEventHandler((_,_)=>dragging=true),true);
        scrub.ValueChanged+=(_,e)=>{if(!dragging && (int)Math.Round(e.NewValue)!=table.Index){restorePlotFocus=scrub.FocusState==FocusState.Keyboard;table.Inspect((int)Math.Round(e.NewValue));}};
        c.AddHandler(UIElement.PointerReleasedEvent,new PointerEventHandler((_,e)=>{dragging=false;Select(e.GetCurrentPoint(c).Position.X);}),true);
        if(restorePlotFocus){restorePlotFocus=false;scrub.Loaded+=(_,_)=>scrub.Focus(FocusState.Keyboard);}host.Children.Add(c);
    }
    void Moves(StackPanel host,GameView v,int index){
        var head=new Grid();head.Children.Add(Text(T("play.moves"),"heading"));var total=Text(v.Plies.Length.ToString(),"caption","muted");total.HorizontalAlignment=HorizontalAlignment.Right;head.Children.Add(total);host.Children.Add(head);
        var grid=new Grid{ColumnSpacing=3,RowSpacing=2};const int cols=4;
        for(int j=0;j<cols;j++)grid.ColumnDefinitions.Add(new(){Width=new(1,GridUnitType.Star)});
        for(int j=0;j<v.Plies.Length;j++){if(j%cols==0)grid.RowDefinitions.Add(new(){Height=GridLength.Auto});int n=j+1;bool current=n==index;string name=Table.Square(v.Plies[j].Mv);
            var b=Button(name,()=>table.Inspect(n),"move-"+n);Flat(b);b.Padding=new(4,1,4,1);b.MinHeight=28;b.CornerRadius=new(N("radius.tile"));b.HorizontalAlignment=HorizontalAlignment.Stretch;
            if(current){b.Background=new SolidColorBrush(ColorOf("board.disc.black.mid"));b.BorderBrush=Ink("faint");b.BorderThickness=new(1);}var row=Stack(N("space.xs"),true);
            var ord=Text(n.ToString(),"caption","muted");var coord=Text(name,"label");if(current){ord.Foreground=new SolidColorBrush(ColorOf("color.dark.muted"));coord.Foreground=new SolidColorBrush(ColorOf("color.dark.ink"));}
            row.Children.Add(ord);row.Children.Add(Stone(v.Positions[j].Turn,8));row.Children.Add(coord);b.Content=row;AutomationProperties.SetName(b,T("review.position",("n",n),("move",name)));
            Grid.SetRow(b,j/cols);Grid.SetColumn(b,j%cols);grid.Children.Add(b);}
        var scroll=Scroll(grid);scroll.MaxHeight=180;if(index>0){int row=(index-1)/cols;scroll.Loaded+=(_,_)=>scroll.ChangeView(null,Math.Clamp((row+1)*30-scroll.ViewportHeight,0,scroll.ScrollableHeight),null,true);}host.Children.Add(scroll);
    }
}
