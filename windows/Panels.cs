using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Verum.Kernel;
using Windows.Storage.Pickers;
using static Verum.Design;

namespace Verum;

internal sealed partial class TableWindow
{
    void Choose(FrameworkElement anchor,Seat current,Action<Seat> apply)
    {
        chooser?.Hide();var fly=new Flyout();chooser=fly;var s=Stack(N("space.xs"));s.Width=248;s.Children.Add(Text(T("seat.title"),"heading"));
        void Option(Seat seat,string id){var item=Button(Table.Name(seat),()=>{fly.Hide();apply(seat);},"choice-"+id,seat==current);item.HorizontalAlignment=HorizontalAlignment.Stretch;s.Children.Add(item);}
        Option(new Seat.Human(),"human");foreach(var level in Enum.GetValues<Level>())Option(new Seat.Verum(level),level.ToString().ToLowerInvariant());
        foreach(var url in pref.Remotes??[]){var u=url;var opt=Button(u,()=>{fly.Hide();apply(new Seat.Remote(u));});s.Children.Add(opt);}
        var field=new TextBox{PlaceholderText=T("seat.remote.placeholder")};Identify(field,"remote-url");s.Children.Add(field);
        var add=Button(T("seat.remote.add"),()=>{if(Uri.TryCreate(field.Text,UriKind.Absolute,out var u) && u.Scheme is "ws" or "wss" && string.IsNullOrEmpty(u.UserInfo)){
            var url=u.AbsoluteUri;Save(pref with {Remotes=(pref.Remotes??[]).Append(url).Distinct().ToArray()});fly.Hide();apply(new Seat.Remote(url));}else field.Description=T("seat.remote.failed");},"remote-add");s.Children.Add(add);
        fly.Content=Scroll(s);fly.ShowAt(anchor);
    }
    void SeriesPanel(StackPanel host){
        host.Children.Add(Text(T("series.title"),"title"));if(table.Contest==null){
            host.Children.Add(Text(T("series.setup"),"body","muted"));var row=Stack(N("space.s"),true);
            foreach(var first in new[]{true,false}){var btn=Button(Table.Name(first?a:b),null,first?"series-a":"series-b");btn.Click+=(_,_)=>Choose(btn,first?a:b,x=>{if(first)a=x;else b=x;Draw();});row.Children.Add(btn);}host.Children.Add(row);
            var inputs=Stack(N("space.m"),true);var np=new NumberBox{Header=T("series.pairs"),Minimum=1,Maximum=VerumAppMethods.XotCount(),Value=pairs,Width=110,SpinButtonPlacementMode=NumberBoxSpinButtonPlacementMode.Compact};np.ValueChanged+=(_,e)=>{if(double.IsFinite(e.NewValue))pairs=(uint)Math.Max(1,e.NewValue);};inputs.Children.Add(np);
            var limits=new ComboBox{Header=T("series.per_move")};foreach(var n in new[]{1,2,5,10,30})limits.Items.Add(T("unit.seconds",("n",n)));limits.SelectedIndex=Array.IndexOf(new[]{1,2,5,10,30},(int)seconds);limits.SelectionChanged+=(_,_)=>{if(limits.SelectedIndex>=0)seconds=new[]{1,2,5,10,30}[limits.SelectedIndex];};inputs.Children.Add(limits);host.Children.Add(inputs);
            host.Children.Add(Button(T("action.start"),()=>table.StartSeries(a,b,pairs,seconds),"start-series",true));
        }else{var s=table.Contest.View();host.Children.Add(Text(T("series.progress",("n",(s.Current??(uint)(s.Games.Length-1))+1),("total",s.Games.Length)),"body","muted"));
            host.Children.Add(Text($"{s.Wins} {T("series.win")}   {s.Draws} {T("series.draw")}   {s.Losses} {T("series.loss")}","heading"));
            if(s.DiscMargin is double d)host.Children.Add(Text(T("series.margin_per_game",("discs",Discs(d*100)))));
        }
    }
    void ReviewPanel(StackPanel host){
        host.Children.Add(Text(T("nav.review"),"title"));var row=Stack(N("space.s"),true);row.Children.Add(Button(T("action.import"),()=>_=FileIn(),"import"));row.Children.Add(Button(T("action.export"),()=>_=FileOut(),"export"));host.Children.Add(row);
        if(table.View.Plies.Length==0){host.Children.Add(Text(T("review.empty"),"body","muted"));return;}
        host.Children.Add(Text(T("review.mistakes"),"heading"));
        if(table.Audited<table.View.Plies.Length){host.Children.Add(Text(T("review.analyzing"),"caption","muted"));host.Children.Add(new ProgressBar{Maximum=table.View.Plies.Length,Value=table.Audited});}
        var cards=Stack(N("space.s"),true);
        foreach(var side in new[]{Side.Black,Side.White}){
            var lost=table.Losses.Where(x=>x.Side==side).ToArray();var group=Stack(N("space.xs"));var stats=Stack(N("space.xs"),true);
            stats.Children.Add(Stone(side));stats.Children.Add(Text(Table.SideName(side),"label"));group.Children.Add(stats);group.Children.Add(Text(T("review.total_lost",("discs",(lost.Any(x=>!x.Exact)?"≈":"")+Discs(lost.Sum(x=>(long)x.Regret))),("count",lost.Length)),"label"));
            cards.Children.Add(new Border{Child=group,Background=Ink("surface"),CornerRadius=new(N("radius.control")),Padding=new(N("space.s"))});}
        host.Children.Add(cards);
        var losses=table.Losses.OrderByDescending(l=>l.Regret).ToArray();var lossList=Stack(N("space.xs"));
        if(losses.Length==0 && table.Audited>=table.View.Plies.Length)host.Children.Add(Text(T("review.none"),"body","muted"));
        foreach(var l in losses){string title=T("review.position",("n",l.Ply+1),("move",Table.Square(l.Played)))+"   "+T("review.mistake",("discs",(l.Exact?"":"≈")+Discs(l.Regret)))+"\n"+T("review.better",("move",Table.Square(l.Best)));
            var item=Button(title,()=>table.Inspect((int)l.Ply),"loss-"+l.Ply);var line=Stack(N("space.s"),true);line.Children.Add(Stone(l.Side));line.Children.Add(Text(title,"label","regret"));item.Content=line;lossList.Children.Add(item);}
        if(losses.Length>0){var scroll=Scroll(lossList);scroll.MaxHeight=160;host.Children.Add(scroll);}
    }
    async Task FileIn(){
        var pick=new FileOpenPicker();WinRT.Interop.InitializeWithWindow.Initialize(pick,WinRT.Interop.WindowNative.GetWindowHandle(this));pick.FileTypeFilter.Add(".games");
        if(await pick.PickSingleFileAsync() is {} file){try{table.Import(await File.ReadAllBytesAsync(file.Path));page="review";await table.Review();}catch(Exception){body.Children.Clear();body.Children.Add(Card(T("review.empty")));}}
    }
    async Task FileOut(){
        var pick=new FileSavePicker{SuggestedFileName=T("app.latin")};WinRT.Interop.InitializeWithWindow.Initialize(pick,WinRT.Interop.WindowNative.GetWindowHandle(this));pick.FileTypeChoices.Add(T("play.moves"),new List<string>{".games"});if(await pick.PickSaveFileAsync() is {} file)await File.WriteAllBytesAsync(file.Path,table.Game.Export());
    }
    UIElement Settings(){
        var s=Stack(N("space.l"));s.Width=Math.Max(280,Math.Min(580,root.ActualWidth-2*N("space.xl")));s.Margin=new(N("space.xl"));s.HorizontalAlignment=HorizontalAlignment.Center;s.Children.Add(Text(T("nav.settings"),"title"));
        s.Children.Add(Text(T("settings.appearance"),"heading"));var themes=Stack(N("space.s"),true);foreach(var key in new[]{"system","light","dark"})themes.Children.Add(Button(T("settings.theme."+key),()=>Save(pref with{Theme=key}),"theme-"+key,pref.Theme==key));s.Children.Add(themes);
        s.Children.Add(Text(T("settings.board"),"heading"));void Toggle(string key,bool on,Func<Preferences,bool,Preferences> change){var cb=new CheckBox{Content=T("settings."+key),IsChecked=on};cb.Resources["CheckBoxCheckBackgroundFillChecked"]=Ink("action");cb.Resources["CheckBoxCheckBackgroundStrokeChecked"]=Ink("action");cb.Resources["CheckBoxCheckGlyphForegroundChecked"]=Ink("onAction");cb.Click+=(_,_)=>Save(change(pref,cb.IsChecked==true));s.Children.Add(cb);}
        Toggle("show_legal",pref.Legal,(p,x)=>p with{Legal=x});Toggle("show_suggestion",pref.Suggest,(p,x)=>p with{Suggest=x});Toggle("show_coords",pref.Coordinates,(p,x)=>p with{Coordinates=x});Toggle("show_details",pref.Details,(p,x)=>p with{Details=x});Toggle("sound",pref.Sound,(p,x)=>p with{Sound=x});
        s.Children.Add(Text(T("settings.engines"),"heading"));if(pref.Remotes is not {Length:>0})s.Children.Add(Text(T("settings.engines.none"),"body","muted"));else foreach(var u in pref.Remotes)s.Children.Add(Text(u,"label"));
        s.Children.Add(Text(T("settings.about"),"heading"));s.Children.Add(Text(T("settings.version",("version",Product.GetProperty("version").GetString()!)),"body","muted"));
        var links=Stack(N("space.s"),true);var license=Button(T("settings.license"));license.Click+=(_,_)=>new Flyout{Content=Scroll(new TextBlock{Text=File.ReadAllText(Path.Combine(AppContext.BaseDirectory,"LICENSE")),MaxWidth=420,TextWrapping=TextWrapping.Wrap})}.ShowAt(license);links.Children.Add(license);links.Children.Add(new HyperlinkButton{Content=T("settings.integration"),NavigateUri=new Uri(Product.GetProperty("origin").GetString()+"/protocol/")});s.Children.Add(links);return s;
    }
}