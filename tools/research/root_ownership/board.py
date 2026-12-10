"""Bitboards from A048 root_split.py; legal public inputs, no search or scores."""
BOARDS = (
    (1588, '-------------------XO------OOO----OXXX---O-X-------X------------ X',
     'f5 d6 c5 b6 d3 e3 d7 f4', 'A034/frozen.json:opening'),
    (1793, '-------------O-----X-O----OOOO-----XXXX------O------------------ X',
     'f5 f4 f3 f6 d3 f2 g5 c4', 'A023/plan.json:families[row1=1793]'),
)
WORKERS, CAP = 4, 2049   # root is charged once; fixed child quota invariant across arms
ALL = (1 << 64) - 1
LEFT, RIGHT = 0x0101010101010101, 0x8080808080808080
DIRECTIONS = tuple((dx + 8*dy, (ALL ^ RIGHT) if dx == 1 else (ALL ^ LEFT) if dx == -1 else ALL)
                  for dy in (-1,0,1) for dx in (-1,0,1) if dx or dy)

def shift(bb, d):
    s,m = d
    a = bb & m
    return ((a << s) & ALL) if s > 0 else (a >> -s)

def indices(mask):
    while mask:
        v = mask & -mask
        yield v.bit_length() - 1
        mask ^= v

def legal(p,o):
    ret = 0
    for d in DIRECTIONS:
        run = shift(p,d) & o
        reach = run
        while run:
            run = shift(run,d) & o
            reach |= run
        ret |= shift(reach,d)
    return ret & (ALL ^ (p|o))

def apply(st, sq):  # callers supply an independently legal square
    b,w,t = st
    p,o = (b,w) if t == 0 else (w,b)
    v = 1 << sq
    flips = 0
    for d in DIRECTIONS:
        nxt = shift(v,d)
        line = 0
        while nxt & o:
            line |= nxt
            nxt = shift(nxt,d)
        if nxt & p:
            flips |= line
    assert flips and not (v & (p|o))
    op, oo = p | v | flips, o ^ flips
    return (op,oo,1) if t == 0 else (oo,op,0)

def board(text):
    squares,stm = text.split()
    assert len(squares)==64 and stm in ('X','O') and set(squares)<=set('-XO')
    return (sum(1<<i for i,v in enumerate(squares) if v=='X'),
            sum(1<<i for i,v in enumerate(squares) if v=='O'), int(stm=='O'))

def square(token):
    return ord(token[0])-97 + 8*(int(token[1])-1)

def algebraic(i):
    return chr(97+i%8)+str(1+i//8)

def root_input(line, obf):
    st = board('---------------------------OX------XO--------------------------- X')
    for s in line.split():
        b,w,t=st
        mask=legal(w,b) if t else legal(b,w)
        j=square(s)
        assert mask & (1<<j)
        st=apply(st,j)
    assert st==board(obf)
    return st

def continuations(st):
    b,w,t=st
    p,o=(b,w) if t==0 else (w,b)
    mask=legal(p,o)
    if mask:
        return tuple(apply(st,j) for j in indices(mask))
    if legal(o,p):
        return ((b,w,1-t),)
    return ()
