//! Which parts of the new text are parts of the old one, and which take their place.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::Piece;
use crate::model::Kind;
use crate::origin::Origin;
use crate::sequence::common;

/// A block, an item or a row, as `plan` compares it.
pub struct Unit<'a> {
    /// Those of an old one in each form that the text can have.
    pub keys: Vec<String>,
    pub kind: UnitKind,
    pub piece: Piece<'a>,
}

/// One that has changed takes the place of one of the same kind.
#[derive(Clone, Copy, PartialEq)]
pub enum UnitKind {
    Text,
    /// The line that stands for a macro is none of text, and neither is an image.
    Macro,
    Image,
    Heading,
    Code,
    Quote,
    List {
        ordered: bool,
    },
    Tasks,
    Table,
    Rule,
    Footnotes,
    Callout(Kind),
    Item,
    Row {
        is_header: bool,
    },
}

/// What becomes of the old units and where the new ones come from, in their order.
#[derive(Debug, Clone, Copy)]
pub enum Step {
    Keep(usize),
    /// An old one and what takes its place.
    Change(usize, usize),
    /// Whether it is open if this one is gone or another one.
    Remove(usize, bool),
    /// An old one that `Move` puts somewhere else.
    Leave(usize),
    Add(usize),
    /// An old one that is now here.
    Move(usize, usize),
}

/// The old and the new units between two that have stayed.
struct Gap<'p> {
    olds: &'p [usize],
    news: &'p [usize],
    /// The numbers of the words of each, in their order.
    old_words: Vec<Vec<usize>>,
    new_words: Vec<Vec<usize>>,
    /// Whether an old one has something that Markdown does not show.
    hides: Vec<bool>,
    /// Whether it is known by what it is bound to.
    is_bound: Vec<bool>,
}

impl<'p> Gap<'p> {
    /// `is_bound` is for a number in `olds`.
    fn new(
        is_bound: &dyn Fn(usize) -> bool,
        origins: &[Origin],
        old: &[Unit<'_>],
        new: &[Unit<'_>],
        olds: &'p [usize],
        news: &'p [usize],
    ) -> Self {
        let mut numbers: HashMap<String, usize> = HashMap::new();
        let mut words = |unit: &Unit<'_>| {
            let mut lines = Vec::new();
            unit.piece.add_lines(&mut lines);
            let mut words = Vec::new();
            for word in lines.into_iter().flatten() {
                let next = numbers.len();
                words.push(*numbers.entry(word).or_insert(next));
            }
            words.sort_unstable();
            words
        };
        Gap {
            olds,
            news,
            old_words: olds.iter().map(|i| words(&old[*i])).collect(),
            new_words: news.iter().map(|j| words(&new[*j])).collect(),
            hides: olds.iter().map(|i| !origins[*i].all_lost().is_empty()).collect(),
            is_bound: olds.iter().map(|i| is_bound(*i)).collect(),
        }
    }

    /// How many words both have. The numbers here and below are those in the gap.
    fn shared(&self, a: usize, b: usize) -> usize {
        let (old, new) = (&self.old_words[a], &self.new_words[b]);
        let (mut i, mut j, mut count) = (0, 0, 0);
        while i < old.len() && j < new.len() {
            match old[i].cmp(&new[j]) {
                Ordering::Less => i += 1,
                Ordering::Greater => j += 1,
                Ordering::Equal => (i, j, count) = (i + 1, j + 1, count + 1),
            }
        }
        count
    }

    /// Whether the new one can have what the old one hides, if they have `shared` words in common.
    fn can_pair(&self, a: usize, shared: usize) -> bool {
        shared > 0 || !self.hides[a] || self.is_bound[a] || self.old_words[a].is_empty()
    }

    /// The pairs of the same kind, with both numbers rising, that share the most words. Of these, the most pairs, and then
    /// those of which the least hide something: if two old ones are equally like a new one, it is open which it was.
    fn pairs(&self, is_kind: &dyn Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
        /// The most pairs to compare. The parts of a larger gap are paired in their order.
        const MOST: usize = 1 << 20;
        let (count, width) = (self.olds.len(), self.news.len());
        if count * width > MOST {
            let has_half = |a: usize, b: usize| self.shared(a, b) * 2 >= self.old_words[a].len();
            return common(count, width, |a, b| is_kind(a, b) && (!self.hides[a] || has_half(a, b)));
        }
        let most = count.min(width) + 1;
        let mut found = Vec::new();
        let mut weights = vec![0; count * width];
        for (at, weight) in weights.iter_mut().enumerate() {
            let (a, b) = (at / width, at % width);
            let shared = self.shared(a, b);
            if is_kind(a, b) && self.can_pair(a, shared) {
                *weight = (shared * most + 1) * most + usize::from(!self.hides[a]);
            }
        }
        // The weight of the best pairs of what starts at each pair.
        let mut best = vec![0; (count + 1) * (width + 1)];
        let at = |a: usize, b: usize| a * (width + 1) + b;
        for a in (0..count).rev() {
            for b in (0..width).rev() {
                let pair = if weights[a * width + b] > 0 { best[at(a + 1, b + 1)] + weights[a * width + b] } else { 0 };
                best[at(a, b)] = pair.max(best[at(a + 1, b)]).max(best[at(a, b + 1)]);
            }
        }
        let (mut a, mut b) = (0, 0);
        while a < count && b < width {
            let weight = weights[a * width + b];
            if weight > 0 && best[at(a, b)] == best[at(a + 1, b + 1)] + weight {
                found.push((a, b));
                (a, b) = (a + 1, b + 1);
            } else if best[at(a, b)] == best[at(a + 1, b)] {
                a += 1;
            } else {
                b += 1;
            }
        }
        found
    }

    /// Whether a new one can be what became of the old one, which is in none of the `pairs`: one that has nothing in common
    /// with an old one, or not more with that of its pair than with this one.
    fn is_open(&self, a: usize, pairs: &[(usize, usize)]) -> bool {
        let mut shared = vec![0; self.news.len()];
        pairs.iter().for_each(|(a, b)| shared[*b] = self.shared(*a, *b));
        shared.iter().enumerate().any(|(b, shared)| self.shared(a, b) >= *shared)
    }
}

/// `can_change` is whether an old unit that is bound to another one can become a new one in its place.
pub fn plan(
    origins: &[Origin],
    old: &[Unit<'_>],
    new: &[Unit<'_>],
    can_change: &dyn Fn(usize, usize) -> bool,
) -> Vec<Step> {
    /// Which old one a new one is, or takes the place of.
    #[derive(Clone, Copy, PartialEq)]
    enum Match {
        Same(usize),
        Alike(usize),
        Moved(usize),
        /// The same as an old one that cannot be moved.
        Again,
        Nothing,
    }
    let is_same = |i: usize, j: usize| old[i].keys.contains(&new[j].keys[0]);
    let mut from = vec![Match::Nothing; new.len()];
    let mut is_used = vec![false; old.len()];
    let mut counts = vec![false; old.len()];
    let pairs = common(old.len(), new.len(), is_same);
    for (i, j) in &pairs {
        from[*j] = Match::Same(*i);
        is_used[*i] = true;
    }
    let is_bound = |i: usize| origins[i].is_bound || i > 0 && origins[i - 1].is_bound;
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    for i in (0..old.len()).rev().filter(|i| !is_used[*i]) {
        old[i].keys.iter().for_each(|key| by_key.entry(key).or_default().push(i));
    }
    for j in 0..new.len() {
        if from[j] != Match::Nothing {
            continue;
        }
        let Some(known) = by_key.get_mut(new[j].keys[0].as_str()) else { continue };
        while let Some(i) = known.pop() {
            if is_used[i] {
                continue;
            }
            is_used[i] = true;
            from[j] = if is_bound(i) || origins[i].places.len() != 1 {
                counts[i] = true;
                Match::Again
            } else {
                Match::Moved(i)
            };
            break;
        }
    }
    let (mut next_old, mut next_new) = (0, 0);
    for (i, j) in pairs.iter().copied().chain([(old.len(), new.len())]) {
        let olds: Vec<_> = (next_old..i).filter(|i| !is_used[*i]).collect();
        let news: Vec<_> = (next_new..j).filter(|j| from[*j] == Match::Nothing).collect();
        (next_old, next_new) = (i + 1, j + 1);
        if olds.is_empty() || news.is_empty() {
            continue;
        }
        let gap = Gap::new(&is_bound, origins, old, new, &olds, &news);
        let alike = gap.pairs(&|a, b| old[olds[a]].kind == new[news[b]].kind);
        for (a, b) in &alike {
            from[news[*b]] = Match::Alike(olds[*a]);
            is_used[olds[*a]] = true;
        }
        for (a, i) in olds.iter().enumerate().filter(|(a, _)| gap.hides[*a]) {
            counts[*i] = !is_used[*i] && gap.is_open(a, &alike);
        }
    }
    // What is bound together stays as a whole, or goes.
    let mut to = vec![None; old.len()];
    for (j, from) in from.iter().enumerate() {
        if let Match::Same(i) | Match::Alike(i) = from {
            to[*i] = Some((j, *from));
        }
    }
    let mut start = 0;
    while start < old.len() {
        let end = start + origins[start..].iter().take_while(|origin| origin.is_bound).count();
        let end = end.min(old.len() - 1);
        let is_fine = |i: usize| match to[i] {
            Some((_, Match::Same(_))) => true,
            Some((j, _)) => can_change(i, j),
            None => false,
        };
        let is_row = |i: usize| i == start || to[i].map(|(j, _)| j) == to[i - 1].map(|(j, _)| j + 1);
        if end > start && (start..=end).any(|i| to[i].is_some()) && !(start..=end).all(|i| is_fine(i) && is_row(i)) {
            for i in start..=end {
                counts[i] = true;
                if let Some((j, _)) = to[i].take() {
                    from[j] = Match::Nothing;
                }
            }
        }
        start = end + 1;
    }
    let mut is_left = vec![false; old.len()];
    for from in &from {
        if let Match::Moved(i) = from {
            is_left[*i] = true;
        }
    }
    let gone = |i: usize| if is_left[i] { Step::Leave(i) } else { Step::Remove(i, counts[i]) };
    let mut steps = Vec::new();
    let mut next = 0;
    for (j, from) in from.iter().enumerate() {
        if let Match::Same(i) | Match::Alike(i) = from {
            steps.extend((next..*i).map(gone));
            next = i + 1;
        }
        steps.push(match from {
            Match::Same(i) => Step::Keep(*i),
            Match::Alike(i) => Step::Change(*i, j),
            Match::Moved(i) => Step::Move(*i, j),
            Match::Again | Match::Nothing => Step::Add(j),
        });
    }
    steps.extend((next..old.len()).map(gone));
    steps
}
