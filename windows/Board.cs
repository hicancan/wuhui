using System.Numerics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Verum.Kernel;
using Windows.Foundation;
using Windows.UI;
using static Verum.Design;

namespace Verum;

internal sealed partial class Board : Grid
{
    const double C=64, Pad=14, MarginLabel=24;
    readonly Canvas canvas=new(){Width=C*8+2*Pad+MarginLabel,Height=C*8+2*Pad+MarginLabel};
    readonly Table table;
    public string? Previous {get;set;}
    public Board(Table game){table=game;Children.Add(new Viewbox{Child=canvas,Stretch=Stretch.Uniform});}
    static Brush Solid(string path)=>new SolidColorBrush(ColorOf(path));
    static Brush Felt(string path){
        var b=new LinearGradientBrush{StartPoint=new Point(0,0),EndPoint=new Point(1,1)};
        b.GradientStops.Add(new(){Color=ColorOf(path+".feltLit")});
        b.GradientStops.Add(new(){Color=ColorOf(path+".felt"),Offset=.5});
        b.GradientStops.Add(new(){Color=ColorOf(path+".feltShade"),Offset=1});return b;
    }
    internal static Brush Material(string side){
        string d="board.disc."+side;
        var b=new RadialGradientBrush{Center=new Point(.36,.29),GradientOrigin=new Point(.30,.22),RadiusX=.83,RadiusY=.82};
        foreach(var (role,offset) in new[]{("lit",0d),("mid",.28),("core",.85),("rim",1d)})b.GradientStops.Add(new(){Color=ColorOf(d+"."+role),Offset=offset});
        return b;
    }
    void Put(FrameworkElement element,double x,double y){Canvas.SetLeft(element,x);Canvas.SetTop(element,y);canvas.Children.Add(element);}
    Ellipse Circle(double cx,double cy,double d,Brush b,double opacity=1){
        var e=new Ellipse{Width=d,Height=d,Fill=b,Opacity=opacity,IsHitTestVisible=false};Put(e,cx-d/2,cy-d/2);return e;
    }
    void Caption(string s,double x,double y,Brush brush,double w,double h){
        var label=new TextBlock{Text=s,FontSize=N("type.label.size"),FontWeight=Microsoft.UI.Text.FontWeights.SemiBold,Foreground=brush,TextAlignment=TextAlignment.Center,VerticalAlignment=VerticalAlignment.Center,IsHitTestVisible=false};
        var box=new Grid{Width=w,Height=h,IsHitTestVisible=false};box.Children.Add(label);Put(box,x,y);
    }
    void Spin(UIElement e,int sq,int anchor,bool placed){
        if(!new Windows.UI.ViewManagement.UISettings().AnimationsEnabled)return;
        var vis=ElementCompositionPreview.GetElementVisual(e);var compositor=vis.Compositor;
        if(placed){var drop=compositor.CreateVector3KeyFrameAnimation();drop.InsertKeyFrame(0,new Vector3(0,-26,0));drop.InsertKeyFrame(1,Vector3.Zero);drop.Duration=TimeSpan.FromMilliseconds(N("motion.place"));ElementCompositionPreview.SetIsTranslationEnabled(e,true);vis.StartAnimation("Translation",drop);return;}
        int dx=sq%8-anchor%8,dy=sq/8-anchor/8;var ring=Math.Max(Math.Abs(dx),Math.Abs(dy));if(ring==0)return;
        vis.CenterPoint=new Vector3((float)(C*N("board.disc.diameter")/2));vis.RotationAxis=Vector3.Normalize(new Vector3(-dy,dx,0));
        var anim=compositor.CreateScalarKeyFrameAnimation();anim.InsertKeyFrame(0,180);anim.InsertKeyFrame(1,0);
        anim.DelayTime=TimeSpan.FromMilliseconds(N("motion.flipDelay")+(ring-1)*N("motion.flipStagger"));anim.Duration=TimeSpan.FromMilliseconds(N("motion.flip"));vis.StartAnimation("RotationAngleInDegrees",anim);
    }
    public void Draw(GameView view,int index,Preferences pref,bool dark,Analysis? hint,bool heat,AuditView? loss=null){
        var p=view.Positions[index];bool animate=index>0 && index==view.Plies.Length && Previous==view.Positions[index-1].Position && p.Last is <64;
        Previous=p.Position;canvas.Children.Clear();var palette="board."+(dark?"dark":"light");double c0=MarginLabel+Pad;
        double radius=C*N("board.frameRadius");Put(new Border{Width=C*8+2*Pad,Height=C*8+2*Pad+3,CornerRadius=new(radius),Background=Solid(palette+".edge")},MarginLabel,MarginLabel);
        Put(new Border{Width=C*8+2*Pad,Height=C*8+2*Pad,CornerRadius=new(radius),Background=Felt(palette)},MarginLabel,MarginLabel);
        var line=Solid(palette+".grid");var font=Solid(palette+".coord");
        for(int i=0;i<=8;i++){Put(new Rectangle{Width=N("board.gridLine"),Height=C*8,Fill=line},c0+i*C,c0);Put(new Rectangle{Height=N("board.gridLine"),Width=C*8,Fill=line},c0,c0+i*C);
            if(i<8 && pref.Coordinates){Caption(((char)('a'+i)).ToString(),c0+i*C,0,font,C,MarginLabel);Caption((i+1).ToString(),0,c0+i*C,font,MarginLabel,C);}}
        foreach(var coord in At("board.starPoints").EnumerateArray()){string s=coord.GetString()!; Circle(c0+(s[0]-'a')*C,c0+(s[1]-'1')*C,N("board.starDiameter")*C,Solid(palette+".star"));}
        var disc=new[]{Material("white"),Material("black")};var moveTone=Solid(p.Turn==Side.Black?"board.disc.black.core":"board.disc.white.lit");double d=C*N("board.disc.diameter");
        foreach(var sq in Enumerable.Range(0,64)){
            double x=c0+(sq%8+.5)*C,y=c0+(sq/8+.5)*C;int val=p.Cells[sq];
            if(val!=0){
                Circle(x+2,y+4,d, line);var e=Circle(x,y,d,disc[val>0?1:0]);
                if(animate && view.Positions[index-1].Cells[sq]!=val)Spin(e,sq,p.Last!.Value,sq==p.Last);
                if(sq==p.Last)Circle(x,y,C*N("board.marks.lastMove.diameter"),Solid(val>0?"board.disc.white.lit":"board.disc.black.core"),N("board.marks.lastMove.opacity"));
            }else if(p.Legal.Contains((byte)sq)){
                var ev=hint?.MoveEvals.FirstOrDefault(m=>m.Action==sq);bool best=hint?.Reply.Best==sq && (pref.Suggest || heat);
                if(heat && ev!=null){var hi=hint!.MoveEvals.Max(e=>e.Score);var lo=hint.MoveEvals.Min(e=>e.Score);double ratio=hi==lo?1:(ev.Score-lo)/(double)(hi-lo);Circle(x,y,d,Solid("board.disc.white.lit"),N("board.marks.heat.lightMin")+ratio*(N("board.marks.heat.lightMax")-N("board.marks.heat.lightMin")));
                    Caption((ev.Certainty==Certainty.Exact?"":"≈")+Discs(ev.Score).ToString("+0;-0;0"),x-C/2,y-C/2,Solid("board.disc.white.lit"),C,C);}
                else if(pref.Legal)Circle(x,y,C*N("board.marks.legal.diameter"),moveTone,N("board.marks.legal.opacity"));
                if(best){var ring=Circle(x,y,d,new SolidColorBrush(Microsoft.UI.Colors.Transparent));ring.Stroke=moveTone;ring.StrokeThickness=C*N("board.marks.recommended.ring");}
                if(loss!=null && sq==loss.Played && loss.Played!=loss.Best){var ink=Solid("color."+(dark?"dark":"light")+".regret");Circle(x,y,d,moveTone,.24);foreach(int sign in new[]{-1,1})Put(new Line{X1=0,Y1=sign<0?13:0,X2=13,Y2=sign<0?0:13,Stroke=ink,StrokeThickness=1.6},x-6.5,y-6.5);}
                if(loss!=null && sq==loss.Best){var mark=Circle(x,y,d,new SolidColorBrush(Microsoft.UI.Colors.Transparent));mark.Stroke=moveTone;mark.StrokeThickness=C*N("board.marks.recommended.ring");}
                if(table.Preview==null && table.Turn is Turn.Human){var hit=new Button{Width=C,Height=C,Padding=new(0),Background=new SolidColorBrush(Microsoft.UI.Colors.Transparent),BorderThickness=new(0),Opacity=.01};AutomationProperties.SetAutomationId(hit,"square-"+sq);AutomationProperties.SetName(hit,Table.Square((byte)sq));hit.Click+=(_,_)=>table.Play((byte)sq);Put(hit,x-C/2,y-C/2);}
            }
        }
    }
}