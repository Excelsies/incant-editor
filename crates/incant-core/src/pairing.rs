//! Which lines of a text became which ones of another version of it, for edits that keep the places in them.
//!
//! Lines are the same when they are but for their blanks, as a change of indentation is no change of the line. So a
//! bracket is not taken for one of another level that happens to stand where it stood.

use crate::changes::{Blocks, aligned, hashed, is_blank};
use crate::version::Block;

/// Lines that only came or only went are moved by at most this many to where more of the others are equal.
const MAX_SLIDE: usize = 500;
const SEED: u64 = 0xCBF2_9CE4_8422_2325;

/// Numbers for the lines of a text.
pub(crate) struct Lines {
    // Of the whole line. When two are the same by chance, only a choice between equals gets worse.
    whole: Vec<u8>,
    // Without blanks. Odd when the line has a letter or a digit, so that one can tell it from others by them.
    solid: Vec<u64>,
}

impl Lines {
    pub(crate) fn with_capacity(count: usize) -> Self {
        Self { whole: Vec::with_capacity(count), solid: Vec::with_capacity(count) }
    }

    pub(crate) fn push(&mut self, line: impl Iterator<Item = u8>) {
        let (mut whole, mut solid, mut has_letters) = (SEED, SEED, false);
        for byte in line {
            whole = hashed(whole, byte);
            if !is_blank(byte) && byte != b'\n' {
                solid = hashed(solid, byte);
                has_letters |= byte.is_ascii_alphanumeric() || !byte.is_ascii();
            }
        }
        self.whole.push((whole >> 32) as u8);
        self.solid.push(solid & !1 | u64::from(has_letters));
    }
}

/// The blocks of lines that differ in more than blanks. Among as few of them, those that leave the most lines equal.
/// `tries` is as for [`aligned`].
pub(crate) fn paired(a: &Lines, b: &Lines, tries: &mut usize) -> Vec<Block> {
    let mut found = Blocks(Vec::new());
    aligned(&a.solid, &b.solid, &mut found, tries);
    let mut blocks = without_chance(a, found.0);
    slide(a, b, &mut blocks);
    blocks
}

/// Joins blocks with only brackets and blank lines between them, as such lines are the same by chance. When each block
/// is as long on both sides, its lines are in the same places anyway.
fn without_chance(a: &Lines, blocks: Vec<Block>) -> Vec<Block> {
    let mut found: Vec<Block> = Vec::with_capacity(blocks.len());
    for block in blocks {
        if let Some(last) = found.last_mut() {
            let (more_a, more_b) = (block.a.1 - last.a.0, block.b.1 - last.b.0);
            let kept = block.a.0 - last.a.1;
            let uneven = |block: &Block| block.a.1 - block.a.0 != block.b.1 - block.b.0;
            if more_a > kept
                && more_b > kept
                && (uneven(last) || uneven(&block))
                && a.solid[last.a.1..block.a.0].iter().all(|line| line & 1 == 0)
            {
                (last.a.1, last.b.1) = (block.a.1, block.b.1);
                continue;
            }
        }
        found.push(block);
    }
    found
}

/// Lines that only came or went can often be others just as well, such as the last of some brackets.
fn slide(a: &Lines, b: &Lines, blocks: &mut [Block]) {
    for i in 0..blocks.len() {
        let block = blocks[i];
        let (own, other, more, less) = if block.a.0 == block.a.1 {
            (block.b, block.a.0, b, a)
        } else if block.b.0 == block.b.1 {
            (block.a, block.b.0, a, b)
        } else {
            continue;
        };
        let count = own.1 - own.0;
        // How far it is to the blocks beside it, of which it touches none.
        let up = block.a.0 - i.checked_sub(1).map_or(0, |i| blocks[i].a.1 + 1);
        let down = blocks.get(i + 1).map_or(a.solid.len(), |next| next.a.0 - 1) - block.a.1;
        let equal = |line: usize, of: usize| i32::from(more.whole[line] == less.whole[of]);
        let (mut best, mut most, mut score) = (0isize, 0, 0);
        for n in 1..=up.min(MAX_SLIDE) {
            let line = own.0 - n;
            if more.solid[line] != more.solid[line + count] {
                break;
            }
            score += equal(line + count, other - n) - equal(line, other - n);
            if score > most {
                (best, most) = (-(n as isize), score);
            }
        }
        score = 0;
        for n in 0..down.min(MAX_SLIDE) {
            let line = own.0 + n;
            if more.solid[line] != more.solid[line + count] {
                break;
            }
            score += equal(line, other + n) - equal(line + count, other + n);
            if score > most {
                (best, most) = (n as isize + 1, score);
            }
        }
        let moved = |at: usize| at.wrapping_add_signed(best);
        blocks[i] = Block { a: (moved(block.a.0), moved(block.a.1)), b: (moved(block.b.0), moved(block.b.1)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Lines {
        let mut lines = Lines::with_capacity(0);
        text.split('|').for_each(|line| lines.push(line.bytes()));
        lines
    }

    fn blocks(a: &str, b: &str) -> Vec<((usize, usize), (usize, usize))> {
        paired(&lines(a), &lines(b), &mut { 16 }).iter().map(|block| (block.a, block.b)).collect()
    }

    #[test]
    fn blanks_make_no_other_line() {
        assert_eq!(blocks("a|  b|}", "  a|b |  }"), []);
        assert_eq!(blocks("f(a, b)|c", "f( a,b )|d"), [((1, 2), (1, 2))]);
    }

    #[test]
    fn of_lines_that_are_the_same_the_equal_ones_stay() {
        // What came is the first, the middle one or the last bracket, and so is what went.
        for (all, rest, at) in [
            ("a|  }|    }|x", "a|    }|x", 1),
            ("a|    }|  }|x", "a|    }|x", 2),
            ("a|      }|    }|  }|x", "a|      }|  }|x", 2),
        ] {
            assert_eq!(blocks(rest, all), [((at, at), (at, at + 1))], "{all}");
            assert_eq!(blocks(all, rest), [((at, at + 1), (at, at))], "{all}");
        }
        // Further than one line, up and down, and of places as good as each other the first.
        assert_eq!(blocks("}|}", " }|}|}"), [((0, 0), (0, 1))]);
        assert_eq!(blocks("a|b|}|}", "b|}|}| }"), [((0, 1), (0, 0)), ((4, 4), (3, 4))]);
        assert_eq!(blocks("}", "}|}"), [((1, 1), (1, 2))]);
        assert_eq!(blocks("}|a", "a|}|a|a"), [((0, 0), (0, 1)), ((1, 1), (2, 3))]);
        // It leaves a line between it and the next change.
        assert_eq!(blocks("a|}|}|b", "a|}|}| }|c"), [((3, 4), (3, 5))]);
    }

    #[test]
    fn what_stays_is_the_same_and_parts_any_two_blocks() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as usize
        };
        let words = ["}", " }", "  }", "", " ", "a", " a", "b"];
        for _ in 0..50_000 {
            let mut text = || (0..1 + below(9)).map(|_| words[below(words.len())]).collect::<Vec<_>>();
            let (a, b) = (text(), text());
            let found = blocks(&a.join("|"), &b.join("|"));
            let mut from = (0, 0);
            for (i, &(old, new)) in found.iter().chain([&((a.len(), a.len()), (b.len(), b.len()))]).enumerate() {
                assert_eq!(old.0 - from.0, new.0 - from.1, "{a:?} {b:?} {found:?}");
                assert!(i == 0 || i == found.len() || old.0 > from.0, "{a:?} {b:?} {found:?}");
                for n in 0..old.0 - from.0 {
                    assert_eq!(a[from.0 + n].trim(), b[from.1 + n].trim(), "{a:?} {b:?} {found:?}");
                }
                from = (old.1, new.1);
            }
        }
    }

    #[test]
    fn brackets_and_blank_lines_do_not_part_a_change() {
        assert_eq!(blocks("a|b|c|}|d|x", "e|}|f|g|h|x"), [((0, 5), (0, 5))]);
        assert_eq!(blocks("a|b|c||d|x", "e||f|g|h|x"), [((0, 5), (0, 5))]);
        // Lines with letters do, and so do those between blocks that are as long on both sides.
        assert_eq!(blocks("a|b|c|y|d|x", "e|y|f|g|h|x"), [((0, 3), (0, 1)), ((4, 5), (2, 5))]);
        assert_eq!(blocks("a|}|b|x", "c|}|d|x"), [((0, 1), (0, 1)), ((2, 3), (2, 3))]);
        // Lines that only came are none of others.
        assert_eq!(blocks("a|}|x", "a|b|c|}|d|x"), [((1, 1), (1, 3)), ((2, 2), (4, 5))]);
        assert_eq!(blocks("a|b|c|}|d|x", "a|}|x"), [((1, 3), (1, 1)), ((4, 5), (2, 2))]);
        // Either block may be the uneven one, and letters are those of any script.
        assert_eq!(blocks("}|}", "a|}|a"), [((0, 2), (0, 3))]);
        assert_eq!(blocks("a|b|c|é|d|x", "e|é|f|g|h|x"), [((0, 3), (0, 1)), ((4, 5), (2, 5))]);
    }

    /// Lines that came between others like them may go either way, and the way up says nothing about the one down.
    #[test]
    fn each_way_counts_for_itself() {
        let (a, b) = (lines("}| }|x"), lines("}| }|}|x"));
        let mut blocks = [Block { a: (1, 1), b: (1, 2) }];
        slide(&a, &b, &mut blocks);
        assert_eq!((blocks[0].a, blocks[0].b), ((2, 2), (2, 3)));
    }
}
