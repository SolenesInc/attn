use std::collections::HashMap;
use std::hash::Hash;

pub fn changed<T: Copy + Eq + Hash>(
    a: &[T],
    b: &[T],
    budget: usize,
) -> (Vec<bool>, Vec<bool>, bool) {
    let mut ids = HashMap::new();
    let mut intern = |tokens: &[T]| -> Vec<usize> {
        tokens
            .iter()
            .map(|&t| {
                let next = ids.len();
                *ids.entry(t).or_insert(next)
            })
            .collect()
    };
    let (a, b) = (intern(a), intern(b));
    let mut d = Differ {
        a_changed: vec![false; a.len()],
        b_changed: vec![false; b.len()],
        a,
        b,
        steps: 0,
        budget,
    };
    d.compare(0, d.a.len(), 0, d.b.len());
    (d.a_changed, d.b_changed, d.steps <= budget)
}

struct Differ {
    a: Vec<usize>,
    b: Vec<usize>,
    a_changed: Vec<bool>,
    b_changed: Vec<bool>,
    steps: usize,
    budget: usize,
}

impl Differ {
    fn compare(&mut self, mut a_lo: usize, mut a_hi: usize, mut b_lo: usize, mut b_hi: usize) {
        while a_lo < a_hi && b_lo < b_hi && self.a[a_lo] == self.b[b_lo] {
            a_lo += 1;
            b_lo += 1;
        }
        while a_lo < a_hi && b_lo < b_hi && self.a[a_hi - 1] == self.b[b_hi - 1] {
            a_hi -= 1;
            b_hi -= 1;
        }
        if a_lo == a_hi || b_lo == b_hi || self.steps > self.budget {
            return self.replace(a_lo, a_hi, b_lo, b_hi);
        }
        match self.bisect(a_lo, a_hi, b_lo, b_hi) {
            Some((x, y)) if (x, y) != (a_lo, b_lo) && (x, y) != (a_hi, b_hi) => {
                self.compare(a_lo, x, b_lo, y);
                self.compare(x, a_hi, y, b_hi);
            }
            _ => self.replace(a_lo, a_hi, b_lo, b_hi),
        }
    }

    fn replace(&mut self, a_lo: usize, a_hi: usize, b_lo: usize, b_hi: usize) {
        self.a_changed[a_lo..a_hi].fill(true);
        self.b_changed[b_lo..b_hi].fill(true);
    }

    fn bisect(
        &mut self,
        a_lo: usize,
        a_hi: usize,
        b_lo: usize,
        b_hi: usize,
    ) -> Option<(usize, usize)> {
        let (n, m) = ((a_hi - a_lo) as isize, (b_hi - b_lo) as isize);
        let most = (n + m + 1) / 2;
        let offset = most;
        let size = 2 * most + 2;
        let mut forward = vec![-1isize; size as usize];
        let mut backward = vec![-1isize; size as usize];
        forward[(offset + 1) as usize] = 0;
        backward[(offset + 1) as usize] = 0;
        let delta = n - m;
        let odd = delta % 2 != 0;
        let (a, b) = (&self.a, &self.b);
        let at_a = |i: isize| a[(a_lo as isize + i) as usize];
        let at_b = |j: isize| b[(b_lo as isize + j) as usize];
        let (mut f_start, mut f_end, mut b_start, mut b_end) = (0, 0, 0, 0);
        let mut step = 0;
        while step < most && self.steps <= self.budget {
            let mut k = -step + f_start;
            while k <= step - f_end {
                let at = (offset + k) as usize;
                let mut x = if k == -step || (k != step && forward[at - 1] < forward[at + 1]) {
                    forward[at + 1]
                } else {
                    forward[at - 1] + 1
                };
                let mut y = x - k;
                let snake = x;
                while x < n && y < m && at_a(x) == at_b(y) {
                    x += 1;
                    y += 1;
                }
                self.steps += (x - snake + 1) as usize;
                forward[at] = x;
                if x > n {
                    f_end += 2;
                } else if y > m {
                    f_start += 2;
                } else if odd {
                    let other = offset + delta - k;
                    if (0..size).contains(&other)
                        && backward[other as usize] != -1
                        && x >= n - backward[other as usize]
                    {
                        return Some(((a_lo as isize + x) as usize, (b_lo as isize + y) as usize));
                    }
                }
                k += 2;
            }
            let mut k = -step + b_start;
            while k <= step - b_end {
                let at = (offset + k) as usize;
                let mut x = if k == -step || (k != step && backward[at - 1] < backward[at + 1]) {
                    backward[at + 1]
                } else {
                    backward[at - 1] + 1
                };
                let mut y = x - k;
                let snake = x;
                while x < n && y < m && at_a(n - x - 1) == at_b(m - y - 1) {
                    x += 1;
                    y += 1;
                }
                self.steps += (x - snake + 1) as usize;
                backward[at] = x;
                if x > n {
                    b_end += 2;
                } else if y > m {
                    b_start += 2;
                } else if !odd {
                    let other = offset + delta - k;
                    if (0..size).contains(&other) && forward[other as usize] != -1 {
                        let fx = forward[other as usize];
                        let fy = offset + fx - other;
                        if fx >= n - x {
                            return Some((
                                (a_lo as isize + fx) as usize,
                                (b_lo as isize + fy) as usize,
                            ));
                        }
                    }
                }
                k += 2;
            }
            step += 1;
        }
        None
    }
}
