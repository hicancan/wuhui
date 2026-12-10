//! Tiny deterministic actual-engine entry: no clock, matches, book, private positions or weights.
use gamecore::{AlphaBetaEngine, Game, SearchBudget};
use gamecore::alphabeta::BudgetMove;
use othello::{HeuristicEval, Move, Othello, OthelloState};

fn budget(depth: u8, cap: u64) -> SearchBudget {
    let mut budget = SearchBudget::depth(depth);
    budget.max_nodes = Some(cap);
    budget
}
fn trial(id: &str, engine: &mut AlphaBetaEngine<Othello>, root: &OthelloState,
         depth: u8, cap: u64, total: &mut u64) -> BudgetMove<Move> {
    let (decision, nodes) = engine.search_budget_move(root, budget(depth,cap), &HeuristicEval);
    assert!(nodes <= cap);
    *total += nodes;
    let (kind, mv) = match decision {
        BudgetMove::Finished(a) => ("finished",Some(a)),
        BudgetMove::Interrupted { last_completed_here } => ("interrupted",last_completed_here),
    };
    if let Some(m) = mv { assert!(!m.is_pass() && root.is_legal(m)); }
    println!("trial={id} board={:016x}:{:016x}:{:?} depth={depth} cap={cap} nodes={nodes} kind={kind} move={}",
             root.black,root.white,root.turn,mv.map_or("none".to_string(),|m|m.to_algebraic()));
    decision
}
fn main() {
    let mut e = AlphaBetaEngine::<Othello>::new(1);
    let root = OthelloState::INITIAL;
    let mut n = 0;
    let no_saved = BudgetMove::Interrupted { last_completed_here: None };
    // One complete child and an interrupted second child: not a joined root.
    assert_eq!(trial("partial-first-iteration",&mut e,&root,2,2,&mut n),no_saved);
    let first = match trial("joined-reference",&mut e,&root,1,64,&mut n) {
        BudgetMove::Finished(m) => m, _ => panic!("reference did not finish"),
    };
    // Same board, same TT, same engine. A warm value or legal choice is NOT
    // automatically a root iteration completed *during this invocation*.
    assert_eq!(trial("warm-identical-root-abort",&mut e,&root,2,1,&mut n),no_saved);
    let ordinary = e.search(&root,budget(2,1),&HeuristicEval);
    assert!(ordinary.nodes<=1);
    n += ordinary.nodes;
    assert!(ordinary.best_action==first && root.is_legal(ordinary.best_action));
    println!("control=ordinary-warm nodes={} action={} claimed_depth={}",ordinary.nodes,ordinary.best_action,ordinary.depth);

    // Select a real two-ply prefix strictly by move-legality (no eval or new search).
    // The previous move being legal again defeats a 'check legal only' cache.
    let (a,b,different) = (0u8..64).filter_map(|i| {
        let a=Move(i);
        if !root.is_legal(a) { return None }
        let w=Othello::apply(&root,a);
        (0u8..64).find_map(|j| {
            let b=Move(j);
            if !w.is_legal(b) { return None }
            let x=Othello::apply(&w,b);
            (x!=root && x.is_legal(first)).then_some((a,b,x))
        })
    }).next().expect("two-ply stale-but-legal witness");
    println!("prefix={a},{b} stale_move={first} legal_again=true");
    assert_eq!(trial("new-position-abort",&mut e,&different,2,1,&mut n),no_saved);

    // Fresh engine, same budgeted entry: d1 completes, d2 is interrupted.
    let mut cold=AlphaBetaEngine::<Othello>::new(1);
    assert_eq!(trial("completed-then-partial",&mut cold,&root,2,6,&mut n),
               BudgetMove::Interrupted { last_completed_here: Some(first) });
    assert_eq!(trial("same-root-after-saved-abort",&mut cold,&root,2,1,&mut n),no_saved);
    // One process, two independent TT instances. The sum of caps is 76.
    assert!(n<=76);
    println!("PASS total_search_nodes={n} sum_hard_caps=76");
}
