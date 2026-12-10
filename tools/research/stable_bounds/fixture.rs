pub mod board { pub use othello::board::*; }
mod endgame;
use std::sync::atomic::{AtomicBool,AtomicU64,Ordering::Relaxed};
use std::io::{self,BufRead,Write};
pub static OFF: AtomicBool = AtomicBool::new(false);
static REM: AtomicU64 = AtomicU64::new(0);
pub fn tick() { assert!(REM.fetch_update(Relaxed, Relaxed, |r| r.checked_sub(1)).is_ok(),"hard node cap"); }
pub fn threshold(e:usize, stock:i32)->i32{
    if OFF.load(Relaxed) && (5..=6).contains(&e) {99} else {stock}
}
fn main(){
 for line in io::stdin().lock().lines(){
  let ln=line.unwrap(); let v=ln.split_whitespace().collect::<Vec<_>>();
  let me=u64::from_str_radix(v[1],16).unwrap();let opp=u64::from_str_radix(v[2],16).unwrap();
  assert_eq!(me&opp,0);let a:i32=v[3].parse().unwrap();let b:i32=v[4].parse().unwrap();assert!(a<b);
  if v[0]=="q" {
   OFF.store(false,Relaxed);
   let (l,u)=board::stability_bounds(me,opp).unwrap_or((-6400,6400));
   let (wl,wu)=endgame::stability_bounds_windowed(me,opp,a*100,b*100).unwrap_or((-6400,6400));
   let cb=if b==a+1 {endgame::query_nws(me,opp,a)} else {None};
   println!("{:x} {:x} {} {} {} {} {}",board::stable_discs_mask(me,me|opp),board::stable_discs_mask(opp,me|opp),l/100,u/100,wl/100,wu/100,cb.unwrap_or(999));
  } else {
   assert!(v[0]=="on"||v[0]=="off");assert!((5..=6).contains(&(!(me|opp)).count_ones()));
   let cap:u64=v[5].parse().unwrap();
   OFF.store(v[0]=="off",Relaxed);REM.store(cap,Relaxed);tick();let mut n=0;
   let score=endgame::solve_endgame_exact(me,opp,a*100,b*100,&mut n);
   assert_eq!(cap-REM.load(Relaxed),n+1);
   assert_eq!(score%100,0);println!("{} {}",score/100,n);
  }
  io::stdout().flush().unwrap();
 }
}
