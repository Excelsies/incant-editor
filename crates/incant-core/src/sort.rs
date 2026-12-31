//! Sorting. Everything is sorted by numbers with one function, as Rust would build one of its own for every type.

/// Sorts numbers, each with one that tells what it stands for.
pub fn sort(keys: &mut [(u64, u32)]) {
    keys.sort_unstable();
}

/// Sorts by numbers; those that have the same one keep their order.
pub fn by_key<T>(items: &mut [T], key: impl Fn(&T) -> u64) {
    if items.is_sorted_by_key(&key) {
        return;
    }
    let mut order: Vec<_> = items.iter().map(key).zip(0..).collect();
    sort(&mut order);
    for start in 0..items.len() {
        let mut at = start;
        loop {
            // An item that is in its place stands for itself.
            let from = std::mem::replace(&mut order[at].1, at as u32) as usize;
            if from == start || from == at {
                break;
            }
            items.swap(at, from);
            at = from;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_are_sorted_as_the_library_does_it() {
        let mut random = 1u64;
        for round in 0..2000 {
            let mut own: Vec<(u64, String)> = Vec::new();
            for at in 0..round % 60 {
                random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                own.push((random >> 60, at.to_string()));
            }
            let mut other = own.clone();
            by_key(&mut own, |item| item.0);
            other.sort_by_key(|item| item.0);
            assert_eq!(own, other);
        }
    }
}
