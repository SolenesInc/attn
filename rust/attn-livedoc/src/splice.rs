use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Splice {
    pub at: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub del: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ins: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Op {
    pub id: String,
    #[serde(default)]
    pub base: usize,
    #[serde(default)]
    pub client: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splices: Vec<Splice>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl Op {
    pub fn transform(&self, over: &Op) -> Op {
        if over.splices.is_empty() {
            return self.clone();
        }
        let (splices, _) = transform_lists(
            deletes_and_inserts(&self.splices),
            deletes_and_inserts(&over.splices),
            self.client < over.client,
        );
        Op {
            splices,
            ..self.clone()
        }
    }
}

pub fn transform_both(a: &[Splice], b: &[Splice], a_first: bool) -> (Vec<Splice>, Vec<Splice>) {
    if a.is_empty() || b.is_empty() {
        return (a.to_vec(), b.to_vec());
    }
    transform_lists(deletes_and_inserts(a), deletes_and_inserts(b), a_first)
}

fn deletes_and_inserts(splices: &[Splice]) -> Vec<Splice> {
    let mut out = Vec::new();
    for s in splices {
        if s.del > 0 {
            out.push(Splice {
                at: s.at,
                del: s.del,
                ins: String::new(),
            });
        }
        if !s.ins.is_empty() {
            out.push(Splice {
                at: s.at,
                del: 0,
                ins: s.ins.clone(),
            });
        }
    }
    out
}

fn transform_lists(
    mut a: Vec<Splice>,
    b: Vec<Splice>,
    a_first: bool,
) -> (Vec<Splice>, Vec<Splice>) {
    let mut b_after_a = Vec::new();
    for splice in b {
        let mut pieces = vec![splice];
        let mut next = Vec::with_capacity(a.len());
        for s in a {
            let (after, rest) = transform_over_pieces(s, pieces, a_first);
            next.extend(after);
            pieces = rest;
        }
        a = next;
        b_after_a.extend(pieces);
    }
    (a, b_after_a)
}

fn transform_over_pieces(
    s: Splice,
    pieces: Vec<Splice>,
    a_first: bool,
) -> (Vec<Splice>, Vec<Splice>) {
    let mut s_after = vec![s];
    let mut pieces_after = Vec::new();
    for p in pieces {
        let mut ps = vec![p];
        let mut next = Vec::with_capacity(s_after.len());
        for x in s_after {
            let (after, rest) = if ps.len() == 1 {
                transform_pair(&x, &ps[0], a_first)
            } else {
                transform_lists(vec![x], ps, a_first)
            };
            next.extend(after);
            ps = rest;
        }
        s_after = next;
        pieces_after.extend(ps);
    }
    (s_after, pieces_after)
}

pub fn insert(at: usize, ins: &str) -> Splice {
    Splice {
        at,
        del: 0,
        ins: ins.to_owned(),
    }
}

pub fn delete(at: usize, del: usize) -> Splice {
    Splice {
        at,
        del,
        ins: String::new(),
    }
}

fn transform_pair(a: &Splice, b: &Splice, a_first: bool) -> (Vec<Splice>, Vec<Splice>) {
    if a.del > 0 && b.del > 0 {
        return (after_delete(a, b), after_delete(b, a));
    }
    if a.del > 0 {
        return (
            around_insert(a, b),
            vec![insert(through_delete(b.at, a), &b.ins)],
        );
    }
    if b.del > 0 {
        return (
            vec![insert(through_delete(a.at, b), &a.ins)],
            around_insert(b, a),
        );
    }
    if a.at < b.at || a.at == b.at && a_first {
        return (vec![a.clone()], vec![insert(b.at + a.ins.len(), &b.ins)]);
    }
    (vec![insert(a.at + b.ins.len(), &a.ins)], vec![b.clone()])
}

pub fn through_delete(at: usize, d: &Splice) -> usize {
    if at <= d.at {
        at
    } else if at < d.at + d.del {
        d.at
    } else {
        at - d.del
    }
}

fn after_delete(a: &Splice, d: &Splice) -> Vec<Splice> {
    let (start, end) = (through_delete(a.at, d), through_delete(a.at + a.del, d));
    if end == start {
        return Vec::new();
    }
    vec![delete(start, end - start)]
}

fn around_insert(d: &Splice, ins: &Splice) -> Vec<Splice> {
    let n = ins.ins.len();
    if ins.at <= d.at {
        vec![delete(d.at + n, d.del)]
    } else if ins.at >= d.at + d.del {
        vec![d.clone()]
    } else {
        vec![
            delete(d.at, ins.at - d.at),
            delete(d.at + n, d.at + d.del - ins.at),
        ]
    }
}
