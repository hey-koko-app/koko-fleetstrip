//! Where a picture may not be as it was: in each of its rows, from one pixel to before another.

use std::ops::Range;

/// A stretch for each row of a picture; an empty one where nothing changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spans(Vec<(usize, usize)>);

const NONE: (usize, usize) = (usize::MAX, 0);

impl Spans {
    /// Nothing changed in a picture so many rows high.
    pub fn none(height: usize) -> Self {
        Self(vec![NONE; height])
    }

    pub fn all(width: usize, height: usize) -> Self {
        Self(vec![(0, width); height])
    }

    /// How many rows the picture has.
    pub fn height(&self) -> usize {
        self.0.len()
    }

    /// That may have changed too, all of it.
    pub fn add(&mut self, across: Range<usize>, down: Range<usize>) {
        for row in &mut self.0[down] {
            *row = (row.0.min(across.start), row.1.max(across.end));
        }
    }

    /// So may what `others` says, of a picture as high.
    pub fn join(&mut self, others: &Spans) {
        self.0.iter_mut().zip(&others.0).for_each(|(a, b)| *a = (a.0.min(b.0), a.1.max(b.1)));
    }

    /// The rows in which something did, and there from where to where.
    pub fn rows(&self) -> impl Iterator<Item = (usize, Range<usize>)> {
        self.0.iter().enumerate().filter(|(_, s)| s.0 < s.1).map(|(y, s)| (y, s.0..s.1))
    }

    /// The same of the picture, `width` pixels wide, upside down.
    pub fn upside_down(&self, width: usize) -> Self {
        Self(self.0.iter().rev().map(|s| if s.0 < s.1 { (width - s.1, width - s.0) } else { NONE }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_has_one_stretch_with_all_that_changed() {
        let mut s = Spans::none(4);
        assert!(s.rows().next().is_none() && s.height() == 4);
        s.add(10..20, 1..3);
        s.add(5..8, 2..3);
        let of = |s: &Spans| s.rows().collect::<Vec<_>>();
        assert_eq!(of(&s), [(1, 10..20), (2, 5..20)]);
        assert_eq!(of(&s.upside_down(100)), [(1, 80..95), (2, 80..90)]);
        let mut other = Spans::none(4);
        other.add(90..100, 2..4);
        s.join(&other);
        assert_eq!(of(&s), [(1, 10..20), (2, 5..100), (3, 90..100)]);
        assert_eq!(of(&Spans::all(7, 2)), [(0, 0..7), (1, 0..7)]);
    }
}
