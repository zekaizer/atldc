//! What two sequences have in common.

/// The longest sequence of pairs that are the `same`, with both numbers rising.
pub fn common(old: &[usize], new: &[usize], same: &dyn Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    /// Of 80 MB. What is larger has nothing in common but its start and its end.
    const MOST: usize = 1 << 24;
    let shared = old.iter().zip(new).take_while(|(i, j)| same(**i, **j)).count();
    let mut found: Vec<_> = old.iter().copied().zip(new.iter().copied()).take(shared).collect();
    let (old, new) = (&old[shared..], &new[shared..]);
    let ends = old.iter().rev().zip(new.iter().rev()).take_while(|(i, j)| same(**i, **j)).count();
    let (old, old_end) = old.split_at(old.len() - ends);
    let (new, new_end) = new.split_at(new.len() - ends);
    let width = new.len() + 1;
    if !old.is_empty() && !new.is_empty() && (old.len() + 1) * width <= MOST {
        let is_same: Vec<bool> = old.iter().flat_map(|i| new.iter().map(|j| same(*i, *j))).collect();
        let is_same = |i: usize, j: usize| is_same[i * new.len() + j];
        // The length for what starts at each pair.
        let mut lengths = vec![0u32; (old.len() + 1) * width];
        for i in (0..old.len()).rev() {
            for j in (0..new.len()).rev() {
                lengths[i * width + j] = if is_same(i, j) {
                    lengths[(i + 1) * width + j + 1] + 1
                } else {
                    lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < old.len() && j < new.len() {
            if is_same(i, j) {
                found.push((old[i], new[j]));
                (i, j) = (i + 1, j + 1);
            } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    found.extend(old_end.iter().copied().zip(new_end.iter().copied()));
    found
}
