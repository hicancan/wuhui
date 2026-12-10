//! Regression tests for the validity of alpha-beta bounds, independent of sibling witness publication.
use super::*;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Node(u8, u8); // remaining path after one of three root actions
struct Tree;
impl Game for Tree {
    type State = Node;
    type Action = u8;
    const MAX_SCORE: Score = 6400;
    fn initial_state() -> Node { Node(0, 0) }
    fn current_player(s: &Node) -> usize { usize::from(s.0 % 2) }
    fn legal_actions(s: &Node, out: &mut ActionBuf<u8>) {
        out.clear();
        if s.0 == 0 { out.push(0); out.push(1); out.push(2); }
        else if s.0 < 14 { out.push(0); }
    }
    fn apply(s: &Node, a: u8) -> Node { Node(s.0 + 1, if s.0 == 0 {a} else {s.1}) }
    fn terminal(s: &Node) -> Option<Score> {
        (s.0 == 14).then_some([-3000, -2400, -3200][s.1 as usize])
    }
    fn ply(s: &Node) -> u16 { s.0.into() }
    fn hash(s: &Node) -> u64 { (1 + u64::from(s.0) * 4 + u64::from(s.1)).wrapping_mul(0x9e3779b97f4a7c15) }
    fn encode_action(a: u8) -> u16 { a.into() }
    fn decode_action(a: u16) -> u8 { a as u8 }
}
struct Eval(bool);
impl Evaluator<Tree> for Eval {
    fn evaluate(&self, _: &Node) -> Score { 0 }
    fn evaluate_leaf(&self, s: &Node) -> (Score,bool) {
        if self.0 && let Some(value) = Tree::terminal(s) { (value, true) } else { (0,false) }
    }
    fn exact_horizon(&self, s: &Node) -> Option<u8> { Some(14-s.0) }
}
fn engine() -> AlphaBetaEngine<Tree> {
    let mut e=AlphaBetaEngine::new(1).with_mpc(false);
    e.exact_solve_pass=true;
    e
}
#[test]
fn fail_low_retains_best_etc_upper_in_both_first_move_paths() {
    for hinted in [false,true] {
        let mut e=engine();
        let root=Tree::initial_state();
        if hinted {
            e.tt.store(Tree::hash(&root),Some(0),0,2,Bound::Exact,Certainty::Heuristic,SEL_FULL_WIDTH,1);
        }
        // We know the d1 analogue fails low, but it is the best available move.
        let best_child=Tree::apply(&root,1);
        e.tt.store(Tree::hash(&best_child),None,2400,13,Bound::Lower,Certainty::Exact,SEL_EXACT,1);
        let (sc,ex)=e.negamax(&root,14,-2201,-2200,1,&Eval(true));
        assert!(ex && !e.aborted);
        assert_eq!(sc,-2400,"TT-first hint = {hinted}");
        assert_eq!(e.tt.probe(Tree::hash(&root)).unwrap().upper,-2400);
    }
}
#[test]
fn incomplete_ybwc_siblings_must_not_publish_an_upper_bound() {
    let mut e=engine();
    let root=Tree::initial_state();
    e.max_nodes=Some(16); // after one branch, before a second complete branch
    e.ybwc=Some(Arc::new(YbwcPool::new(4,Arc::new(AtomicBool::new(false)),None)));
    let _=e.negamax(&root,14,-2201,-2200,1,&Eval(true));
    assert!(e.aborted);
    assert!(e.tt.probe(Tree::hash(&root)).is_none(),"unfinished aggregate was stored");
}
#[test]
fn exact_window_rejects_heuristic_bounds_even_with_reserved_selectivity() {
    for child in [false,true] {
        let mut e=engine();
        let root=Tree::initial_state();
        if child {
            let b=Tree::apply(&root,1);
            e.tt.store(Tree::hash(&b),None,3500,13,Bound::Lower,Certainty::Heuristic,SEL_EXACT,2);
        } else {
            e.tt.store(Tree::hash(&root),None,-3500,14,Bound::Upper,Certainty::Heuristic,SEL_EXACT,2);
        }
        let (sc,ex)=e.negamax(&root,14,-2201,-2200,1,&Eval(true));
        assert!(ex && !e.aborted);
        assert_eq!(sc,-2400,"stale heuristic bound belongs to child={child}");
    }
}
#[test]
fn exact_mtd_does_not_promote_an_unproved_probe() {
    let mut e=engine();
    // The leaf oracle declines certification. A horizon is a scheduling hint,
    // not permission to promote its numeric estimate into an exact result.
    let r=e.search(&Tree::initial_state(),SearchBudget::depth(14),&Eval(false));
    assert_ne!(r.certainty,Certainty::Exact);
    if let Some(v)=e.tt.probe(Tree::hash(&Tree::initial_state())) {
        assert_ne!(v.certainty,Certainty::Exact);
    }
}
