//! 求差（Myers）：两串记号对齐成「一样、删、加」。先去掉相同的头尾；差得太多（编辑距离超过上限）交 `None`，
//! 调用方当成整块删、整块加。

use engine_core::Cancel;

/// 对齐的一步，按先后
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    /// 旧的第 i 个 = 新的第 j 个
    Same(usize, usize),
    /// 旧的第 i 个没了
    Del(usize),
    /// 新的第 j 个是加的
    Ins(usize),
}

/// 编辑距离的上限：内存按它的平方算（2000 约 32 MB）
pub(crate) const MAX_D: usize = 2000;

/// 对齐两串；差得太多交 `None`
pub(crate) fn diff<T: PartialEq>(a: &[T], b: &[T], max_d: usize) -> Option<Vec<Op>> {
    diff_impl(a, b, max_d, None)
}

/// 给读回用：超出中间的编辑距离时仍交回精确的首尾。
pub(crate) fn diff_preserving_edges<T: PartialEq>(
    a: &[T],
    b: &[T],
    cancel: &Cancel,
) -> Result<Vec<Op>, engine_core::Cancelled> {
    cancel.check()?;
    let ops = diff_impl(a, b, MAX_D, Some(cancel));
    cancel.check()?;
    Ok(ops.unwrap_or_default())
}

fn diff_impl<T: PartialEq>(
    a: &[T],
    b: &[T],
    max_d: usize,
    readback: Option<&Cancel>,
) -> Option<Vec<Op>> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut ops: Vec<Op> = (0..head).map(|i| Op::Same(i, i)).collect();
    let middle = match myers(ma, mb, max_d, readback) {
        Some(ops) => ops,
        None if readback.is_some_and(|c| !c.is_cancelled()) => replace_all(ma.len(), mb.len()),
        None => return None,
    };
    for op in middle {
        ops.push(match op {
            Op::Same(i, j) => Op::Same(i + head, j + head),
            Op::Del(i) => Op::Del(i + head),
            Op::Ins(j) => Op::Ins(j + head),
        });
    }
    let (ea, eb) = (a.len() - tail, b.len() - tail);
    ops.extend((0..tail).map(|k| Op::Same(ea + k, eb + k)));
    Some(ops)
}

/// 整块删、整块加（对不齐时用）
pub(crate) fn replace_all(a: usize, b: usize) -> Vec<Op> {
    (0..a).map(Op::Del).chain((0..b).map(Op::Ins)).collect()
}

fn myers<T: PartialEq>(a: &[T], b: &[T], max_d: usize, cancel: Option<&Cancel>) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as i64, b.len() as i64);
    if n == 0 || m == 0 {
        return Some(replace_all(a.len(), b.len()));
    }
    let lim = ((n + m) as usize).min(max_d) as i64;
    let off = lim + 1;
    let mut v = vec![0i64; (2 * lim + 3) as usize];
    // 每一步开始时 v 的一截（k 从 -(d+1) 到 d+1）
    let mut trace: Vec<Vec<i64>> = Vec::new();
    let mut found = false;
    'outer: for d in 0..=lim {
        if cancel.is_some_and(Cancel::is_cancelled) {
            return None;
        }
        let lo = (off - d - 1) as usize;
        let hi = (off + d + 1) as usize;
        trace.push(v[lo..=hi].to_vec());
        let mut k = -d;
        while k <= d {
            let i = (off + k) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) {
                v[i + 1]
            } else {
                v[i - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x >= n && y >= m {
                found = true;
                break 'outer;
            }
            k += 2;
        }
    }
    if !found {
        return None;
    }
    let mut ops = Vec::new();
    let (mut x, mut y) = (n, m);
    for (d, snap) in trace.iter().enumerate().rev() {
        let d = d as i64;
        let at = |k: i64| snap[(k + d + 1) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(Op::Same((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                ops.push(Op::Ins((y - 1) as usize));
            } else {
                ops.push(Op::Del((x - 1) as usize));
            }
        }
        x = prev_x;
        y = prev_y;
    }
    ops.reverse();
    Some(ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(a: &[char], b: &[char], ops: &[Op]) {
        let (mut i, mut j) = (0, 0);
        for op in ops {
            match *op {
                Op::Same(x, y) => {
                    assert_eq!((x, y), (i, j));
                    assert_eq!(a[x], b[y]);
                    i += 1;
                    j += 1;
                }
                Op::Del(x) => {
                    assert_eq!(x, i);
                    i += 1;
                }
                Op::Ins(y) => {
                    assert_eq!(y, j);
                    j += 1;
                }
            }
        }
        assert_eq!((i, j), (a.len(), b.len()));
    }

    #[test]
    fn diffs_cover_both_sides_in_order() {
        for (a, b) in [
            ("abcabba", "cbabac"),
            ("", "abc"),
            ("abc", ""),
            ("abc", "abc"),
            ("今天天气很好", "今天天气不好啊"),
            ("xyz", "abc"),
        ] {
            let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
            let ops = diff(&a, &b, MAX_D).unwrap();
            apply(&a, &b, &ops);
            let same = ops.iter().filter(|o| matches!(o, Op::Same(..))).count();
            // 最长公共子序列的长度
            let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
            for i in 0..a.len() {
                for j in 0..b.len() {
                    dp[i + 1][j + 1] = if a[i] == b[j] {
                        dp[i][j] + 1
                    } else {
                        dp[i][j + 1].max(dp[i + 1][j])
                    };
                }
            }
            assert_eq!(same, dp[a.len()][b.len()]);
        }
        let a: Vec<u32> = (0..50).collect();
        let b: Vec<u32> = (100..150).collect();
        assert!(diff(&a, &b, 10).is_none());
    }
}
