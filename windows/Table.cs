using System.Net.WebSockets;
using System.Text;
using Verum.Kernel;
using static Verum.Design;

namespace Verum;

// One active generation owns its turn, even when a new board happens to have the same squares.
internal sealed class Table
{
    public Match Game {get; private set;} = new(new Start.Initial(),new Seat.Human(),new Seat.Verum(Level.Expert),null);
    Engine engine = new(32,1);
    public Series? Contest {get; private set;}
    public GameView View {get; private set;} = null!;
    public Turn Turn {get; private set;} = null!;
    public Analysis? Hint {get; private set;}
    public bool Heat {get;set;}
    public bool Suggest {get;set;} = true;
    public bool Paused {get;private set;}
    public string? Notice {get;private set;}
    public int? Preview {get;private set;}
    public List<AuditView> Losses {get;} = [];
    public int Audited {get;private set;}
    public bool Reviewing {get;private set;}
    public event Action? Changed;
    CancellationTokenSource generation = new();
    int passStamp;
    public int Index => Preview ?? View.Plies.Length;
    static SearchBudget Guide => new(null,null,5,true,null,false);
    public void Refresh() => Changed?.Invoke();
    void Cancel(){
        var old=generation; generation=new();old.Cancel();engine.Stop();old.Dispose();Hint=null;
    }
    void Reset(){Cancel();engine=new(32,1);Preview=null;Notice=null;Paused=false;Heat=false;Reviewing=false;Losses.Clear();Audited=0;}
    public void New(){Reset();Contest=null;Game=new(new Start.Initial(),new Seat.Human(),new Seat.Verum(Level.Expert),null);Run();}
    public void Import(byte[] bytes){var imported=Match.Import(bytes,0,new Seat.Human(),new Seat.Human(),null); Reset();Contest=null;Game=imported;Run();}
    public void StartSeries(Seat a,Seat b,uint pairs,double seconds){
        var next=new Series(a,b,pairs,0,new TimeControl(null,TimeSpan.Zero,TimeSpan.FromSeconds(seconds)));
        Reset();Contest=next;Game=next.Game();Run();
    }
    public void SeatAt(Side side, Seat seat){Cancel();Game.SetSeat(side,seat);Preview=null;Notice=null;Run();}
    public void Branch(){if(Preview is not {} i)return;Reset();Contest=null;Game.Branch((uint)i);Run();}
    public void Undo(){
        for(int i=View.Plies.Length-1;i>=0;i--){var p=View.Positions[i];if(p.Legal.Length>0 && (p.Turn==Side.Black?View.Black:View.White) is Seat.Human){ Reset();Contest=null;Game.Branch((uint)i);Run();return;}}
    }
    public void Inspect(int i){if(!Reviewing)Cancel();Preview=Math.Clamp(i,0,View.Plies.Length);Refresh();}
    public void Live(){Cancel();Preview=null;Reviewing=false;Run();}
    public void Pause(){Cancel();Paused=!Paused;if(!Paused)Notice=null;Run();}
    public void HintMode(){Cancel();Heat=!Heat;Run();}
    public void Play(byte square){
        if(Preview!=null || Reviewing || Paused || Turn is not Turn.Human h || !h.Legal.Contains(square))return;
        Cancel();Game.Play(h.Position,new Reply(square,null,null,false));Run();
    }
    public void Stop(){Cancel();Paused=true;}
    public void Run()=> _=Drive(generation.Token,engine);
    async Task Drive(CancellationToken token,Engine worker){
        try{
            while(!token.IsCancellationRequested){
                int previous=View?.Plies.Length??0;
                Turn=Game.Next();View=Game.View();Hint=null;
                var pass=Array.FindLastIndex(View.Plies,p=>p.Mv==64);
                if(pass>=previous){var side=View.Positions[pass].Turn;Notice=T("play.pass",("side",SideName(side)),("other",SideName(side==Side.Black?Side.White:Side.Black)));_=ExpirePass(++passStamp);}
                Refresh();
                if(Paused || Preview!=null || Reviewing)return;
                if(Turn is Turn.Over){
                    if(Contest==null || Contest.View().Current==null)return;
                    await Task.Delay((int)N("motion.pass"),token);
                    var next=Contest.NextGame();
                    if(next==null){Refresh();return;}Game=next;View=Game.View();engine=worker=new(32,1);continue;
                }
                if(Turn is Turn.Human human){
                    if(Suggest || Heat){var advice=await Task.Run(()=>worker.Think(human.Position,Guide),token);token.ThrowIfCancellationRequested();Hint=advice;Refresh();}
                    return;
                }
                var timer=System.Diagnostics.Stopwatch.StartNew();
                var (pos,analysis)=Turn switch{
                    Turn.Engine local=>(local.Position,await Task.Run(()=>worker.Think(local.Position,local.Budget),token)),
                    Turn.Remote remote=>(remote.Position,await Fetch(remote,token)),
                    _=>throw new InvalidOperationException()
                };
                token.ThrowIfCancellationRequested();
                if(Contest==null && View.Black is not Seat.Human && View.White is not Seat.Human){
                    var wait=(int)(N("motion.flip")+N("motion.flipDelay")-timer.ElapsedMilliseconds);
                    if(wait>0)await Task.Delay(wait,token);
                }
                Game.Play(pos,analysis.Reply);
            }
        }catch(OperationCanceledException) when(token.IsCancellationRequested){}
        catch(Exception) when(!token.IsCancellationRequested){Paused=true;Notice=T(Turn is Turn.Remote?"seat.remote.failed":"play.over.failure",("side",SideName(View.Positions[^1].Turn)));Refresh();}
    }
    async Task ExpirePass(int stamp){await Task.Delay((int)N("motion.pass"));if(stamp==passStamp && Notice!=null){Notice=null;Refresh();}}
    static async Task<Analysis> Fetch(Turn.Remote remote,CancellationToken token){
        using var socket=new ClientWebSocket();
        await socket.ConnectAsync(new Uri(remote.Url),token);
        await socket.SendAsync(Encoding.UTF8.GetBytes(remote.Request).AsMemory(),WebSocketMessageType.Text,true,token);
        using var output=new MemoryStream();var data=new byte[8192];
        while(true){var part=await socket.ReceiveAsync(data.AsMemory(),token);if(part.MessageType!=WebSocketMessageType.Text || output.Length+part.Count>1_048_576)throw new InvalidDataException();
            output.Write(data,0,part.Count);if(part.EndOfMessage)return VerumAppMethods.ReadReply(Encoding.UTF8.GetString(output.ToArray()));}
    }
    public async Task Review(){
        Cancel();Reviewing=true;Preview=View.Plies.Length;Losses.Clear();Audited=0;Refresh();
        var token=generation.Token;var source=Game;var worker=engine;
        for(int i=0;i<View.Plies.Length;i++){
            if(token.IsCancellationRequested)return;
            var idx=(uint)i;var line=await Task.Run(()=>worker.Audit(source,idx,Guide));if(token.IsCancellationRequested)return;
            if(line is {Regret:>0})Losses.Add(line);Audited=i+1;
            if(Audited%6==0 || Audited==View.Plies.Length)Refresh();
        }
    }
    public static string SideName(Side side)=>T(side==Side.Black?"side.black":"side.white");
    public static string Name(Seat seat,bool second=false)=> seat switch{
        Seat.Human=>T(second?"seat.opponent":"seat.you"), Seat.Verum v=>T("seat.verum",("level",T("level."+v.Level.ToString().ToLowerInvariant()))),_=>T("seat.remote")};
    public static string Square(byte sq)=>sq==64?T("move.pass_short"):VerumAppMethods.MoveName(sq).ToUpperInvariant();
    public static string Result(GameView v){
        var r=v.Result!;var p=v.Positions[^1];
        if(r.End is End.TimeForfeit t)return T("play.over.time",("side",SideName(t.Side)));
        if(r.End is End.SeatFailure f)return T("play.over.failure",("side",SideName(f.Side)));
        return T(r.BlackPoints==1?"play.over.black":r.BlackPoints==0?"play.over.white":"play.over.draw",("black",p.BlackCount),("white",p.WhiteCount));
    }
}