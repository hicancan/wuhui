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
        var options=Scroll(s);options.Background=Ink("surfaceRaised");fly.Content=options;fly.ShowAt(anchor);
    }
    void SeriesPanel(StackPanel host){
        host.Children.Add(Text(T("series.title"),"title"));if(table.Contest==null){
            host.Children.Add(Text(T("series.setup"),"body","muted"));var row=Stack(N("space.s"),true);
            foreach(var first in new[]{true,false}){var btn=Button(Table.Name(first?a:b),null,first?"series-a":"series-b");btn.Click+=(_,_)=>Choose(btn,first?a:b,x=>{if(first)a=x;else b=x;Draw();});row.Children.Add(btn);}host.Children.Add(row);
            var inputs=Stack(N("space.m"),true);var np=new NumberBox{Header=T("series.pairs"),Minimum=1,Maximum=VerumAppMethods.XotCount(),Value=pairs,Width=110,SpinButtonPlacementMode=NumberBoxSpinButtonPlacementMode.Compact};Identify(np,"series-pairs");np.ValueChanged+=(_,e)=>{if(double.IsFinite(e.NewValue))pairs=(uint)Math.Max(1,e.NewValue);};inputs.Children.Add(np);
            var limits=new ComboBox{Header=T("series.per_move")};Identify(limits,"series-time");foreach(var n in new[]{1,2,5,10,30})limits.Items.Add(T("unit.seconds",("n",n)));limits.SelectedIndex=Array.IndexOf(new[]{1,2,5,10,30},(int)seconds);limits.SelectionChanged+=(_,_)=>{if(limits.SelectedIndex>=0)seconds=new[]{1,2,5,10,30}[limits.SelectedIndex];};inputs.Children.Add(limits);host.Children.Add(inputs);
            host.Children.Add(Button(T("action.start"),()=>table.StartSeries(a,b,pairs,seconds),"start-series",true));
        }else{var s=table.Contest.View();host.Children.Add(Text(T("series.progress",("n",(s.Current??(uint)(s.Games.Length-1))+1),("total",s.Games.Length)),"body","muted"));
            host.Children.Add(Text($"{s.Wins} {T("series.win")}   {s.Draws} {T("series.draw")}   {s.Losses} {T("series.loss")}","heading"));
            if(s.DiscMargin is double d)host.Children.Add(Text(T("series.margin_per_game",("discs",Discs(d*100)))));
        }
    }
    UIElement ReviewPage(){
        var v=table.View;int i=table.Index;double gap=N(Narrow?"space.m":"space.xl");
        double width=Math.Max(235,Math.Min(1120,root.ActualWidth-2*gap-14));var all=Stack(N("space.l"));all.Width=width;all.Margin=new(gap);all.HorizontalAlignment=HorizontalAlignment.Center;
        var heading=new Grid();heading.ColumnDefinitions.Add(new(){Width=new(1,GridUnitType.Star)});heading.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        var names=Stack(N("space.xs"));names.Children.Add(Text(T("nav.review"),"title"));var players=T("review.title",("black",Table.Name(v.Black)),("white",Table.Name(v.White,v.Black is Seat.Human)));
        names.Children.Add(Text(players+(v.Result!=null?"    "+Table.Result(v):""),"body","muted"));heading.Children.Add(names);var files=Stack(N("space.s"),true);
        files.Children.Add(Tool("action.import","import",()=>_=FileIn(),"import"));files.Children.Add(Tool("action.export","export",()=>_=FileOut(),"export"));
        if(!Narrow){files.VerticalAlignment=VerticalAlignment.Center;Grid.SetColumn(files,1);heading.Children.Add(files);}all.Children.Add(heading);if(Narrow)all.Children.Add(files);
        if(v.Plies.Length==0){all.Children.Add(Text(T("review.empty"),"body","muted"));return all;}
        Chart(all,v,i,width);var columns=Stack(gap,!Narrow);all.Children.Add(columns);
        var play=Stack(N("space.s"));play.Width=Narrow?width:Math.Min(466,(width-gap)*.43);columns.Children.Add(play);
        board=new(table,colors);var area=new Grid{Width=play.Width,Height=play.Width};area.Children.Add(board);play.Children.Add(area);
        var selected=table.Losses.FirstOrDefault(x=>x.Ply==i);board.Draw(v,i,pref,null,false,selected);
        var steps=Stack(N("space.s"),true);steps.HorizontalAlignment=HorizontalAlignment.Center;
        foreach(var (glyph,target) in new[]{("first",0),("prev",Math.Max(0,i-1)),("next",Math.Min(i+1,v.Plies.Length)),("last",v.Plies.Length)}){
            var step=Button(T("play.move_number",("n",target)),()=>table.Inspect(target),"step-"+glyph);Flat(step);step.Content=Glyph(glyph,Ink("ink"));steps.Children.Add(step);}
        play.Children.Add(steps);play.Children.Add(Tool("action.redo_here","branch",()=>{page="play";table.Branch();},"branch"));
        var losses=Stack(N("space.m"));losses.Width=Narrow?width:width-play.Width-gap;columns.Children.Add(losses);losses.Children.Add(Text(T("review.mistakes"),"heading"));
        if(table.Audited<v.Plies.Length){losses.Children.Add(Text(T("review.analyzing"),"caption","muted"));losses.Children.Add(new ProgressBar{Maximum=v.Plies.Length,Value=table.Audited});}
        var cards=new Grid{ColumnSpacing=N("space.s")};foreach(var side in new[]{Side.Black,Side.White}){cards.ColumnDefinitions.Add(new(){Width=new(1,GridUnitType.Star)});
            var lost=table.Losses.Where(x=>x.Side==side).ToArray();var group=Stack(N("space.s"));var name=Stack(N("space.xs"),true);name.Children.Add(Stone(side,11));name.Children.Add(Text(Table.SideName(side),"label"));group.Children.Add(name);
            group.Children.Add(Text(T("review.total_lost",("discs",(lost.Any(x=>!x.Exact)?"≈":"")+Discs(lost.Sum(x=>(long)x.Regret))),("count",lost.Length)),"heading"));
            var box=new Border{Child=group,Background=Ink("surface"),CornerRadius=new(N("radius.card")),Padding=new(N("space.m"))};Grid.SetColumn(box,side==Side.Black?0:1);cards.Children.Add(box);}losses.Children.Add(cards);
        if(table.Losses.Count==0 && table.Audited==v.Plies.Length)losses.Children.Add(Text(T("review.none"),"body","muted"));
        foreach(var l in table.Losses.OrderByDescending(x=>x.Regret)){
            string played=Table.Square(l.Played),title=T("play.move_number",("n",l.Ply+1)),better=T("review.better",("move",Table.Square(l.Best))),lost=T("review.mistake",("discs",(l.Exact?"":"≈")+Discs(l.Regret)));
            var item=Button(title,()=>table.Inspect((int)l.Ply),"loss-"+l.Ply);Flat(item);item.Padding=new(N("space.s"),N("space.xs"),N("space.s"),N("space.xs"));item.HorizontalAlignment=HorizontalAlignment.Stretch;item.HorizontalContentAlignment=HorizontalAlignment.Stretch;
            var row=new Grid();row.ColumnDefinitions.Add(new(){Width=new(1,GridUnitType.Star)});row.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
            var left=Stack(N("space.xs"),true);left.Children.Add(Text(title,"caption","muted"));left.Children.Add(Stone(l.Side,10));left.Children.Add(Text(played,"label"));left.Children.Add(Text(better,"caption","muted"));row.Children.Add(left);
            var delta=Text(lost,"label","regret");Grid.SetColumn(delta,1);row.Children.Add(delta);item.Content=row;AutomationProperties.SetName(item,title+" "+played+" "+better+" "+lost);losses.Children.Add(item);losses.Children.Add(new Border{Height=1,Background=Ink("line")});}
        return all;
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
        var update=Stack(N("space.s"),true);update.Children.Add(Button(T("update.check"),()=>_=CheckNow(),"update-check"));if(checkNote!=null)update.Children.Add(Text(checkNote,"label","muted"));if(checkNote==T("update.portable"))update.Children.Add(new HyperlinkButton{Content=T("update.page"),NavigateUri=new Uri(Product.GetProperty("origin").GetString()+"/download/")});s.Children.Add(update);
        var links=Stack(N("space.s"),true);var license=Button(T("settings.license"));license.Click+=(_,_)=>new Flyout{Content=Scroll(new TextBlock{Text=File.ReadAllText(Path.Combine(AppContext.BaseDirectory,"LICENSE")),MaxWidth=420,TextWrapping=TextWrapping.Wrap})}.ShowAt(license);links.Children.Add(license);links.Children.Add(new HyperlinkButton{Content=T("settings.integration"),NavigateUri=new Uri(Product.GetProperty("origin").GetString()+"/protocol/")});s.Children.Add(links);return s;
    }
}