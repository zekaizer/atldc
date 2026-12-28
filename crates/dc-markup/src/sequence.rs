//! What two sequences have in common.

/// The longest sequence of pairs that are the `same`, with both numbers rising, of two sequences with as many members as
/// `old` and `new`.
pub fn common(old: usize, new: usize, same: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    /// Of 80 MB. What is larger has nothing in common but its start and its end.
    const MOST: usize = 1 << 24;
    let start = (0..old.min(new)).take_while(|i| same(*i, *i)).count();
    let end = (1..=old.min(new) - start).take_while(|i| same(old - i, new - i)).count();
    let mut found: Vec<_> = (0..start).map(|i| (i, i)).collect();
    // How many are between the two.
    let (height, width) = (old - start - end, new - start - end);
    if height > 0 && width > 0 && (height + 1) * (width + 1) <= MOST {
        let is_same: Vec<bool> = (0..height)
            .flat_map(|i| (0..width).map(move |j| (i, j)))
            .map(|(i, j)| same(start + i, start + j))
            .collect();
        let is_same = |i: usize, j: usize| is_same[i * width + j];
        let at = |i: usize, j: usize| i * (width + 1) + j;
        // The length for what starts at each pair.
        let mut lengths = vec![0u32; (height + 1) * (width + 1)];
        for i in (0..height).rev() {
            for j in (0..width).rev() {
                lengths[at(i, j)] = if is_same(i, j) {
                    lengths[at(i + 1, j + 1)] + 1
                } else {
                    lengths[at(i + 1, j)].max(lengths[at(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < height && j < width {
            if is_same(i, j) {
                found.push((start + i, start + j));
                (i, j) = (i + 1, j + 1);
            } else if lengths[at(i + 1, j)] >= lengths[at(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    found.extend((1..=end).rev().map(|i| (old - i, new - i)));
    found
}
