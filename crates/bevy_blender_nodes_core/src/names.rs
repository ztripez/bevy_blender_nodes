//! Datablock name ordering and the `Collection Children` node.

use bevy_blender_nodes_ir::CollectionChildrenIr;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

/// `char` comparison of the C implementation: bytes are signed, so non-ASCII sorts first.
fn signed(byte: u8) -> i8 {
    i8::from_ne_bytes([byte])
}

fn lower(byte: u8) -> i8 {
    signed(byte.to_ascii_lowercase())
}

/// `left_number_strcmp`: compares the numbers at the start of `a` and `b`.
fn left_number(a: &[u8], b: &[u8], tiebreaker: &mut Ordering) -> Ordering {
    let zeros = |s: &[u8]| s.iter().take_while(|&&c| c == b'0').count();
    let (z1, z2) = (zeros(a), zeros(b));
    let (p1, p2) = (&a[z1..], &b[z2..]);
    let digit = |s: &[u8], i: usize| s.get(i).is_some_and(u8::is_ascii_digit);
    let mut count = 0;
    loop {
        match (digit(p1, count), digit(p2, count)) {
            (true, true) => count += 1,
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            (false, false) => break,
        }
    }
    let compare = p1[..count].cmp(&p2[..count]);
    if compare != Ordering::Equal {
        return compare;
    }
    if *tiebreaker == Ordering::Equal {
        *tiebreaker = z1.cmp(&z2);
    }
    Ordering::Equal
}

/// Blender's `BLI_strcasecmp_natural`: case-insensitive, with digit runs compared as numbers,
/// and `.` sorting before any other character.
#[must_use]
pub fn strcasecmp_natural(a: &str, b: &str) -> Ordering {
    let (s1, s2) = (a.as_bytes(), b.as_bytes());
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let (mut d1, mut d2) = (0, 0);
    let mut tiebreaker = Ordering::Equal;
    loop {
        if at(s1, d1).is_ascii_digit() && at(s2, d2).is_ascii_digit() {
            let numbers = left_number(&s1[d1..], &s2[d2..], &mut tiebreaker);
            if numbers != Ordering::Equal {
                return numbers;
            }
            d1 += 1 + s1[d1 + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            d2 += 1 + s2[d2 + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
        }
        let (c1, c2) = (at(s1, d1), at(s2, d2));
        if c1 == 0 || c2 == 0 {
            break;
        }
        let (l1, l2) = (lower(c1), lower(c2));
        if l1 != l2 {
            return if l1 == signed(b'.') {
                Ordering::Less
            } else if l2 == signed(b'.') {
                Ordering::Greater
            } else {
                l1.cmp(&l2)
            };
        }
        d1 += 1;
        d2 += 1;
    }
    if tiebreaker != Ordering::Equal {
        return tiebreaker;
    }
    s1.cmp(s2)
}

/// Outputs of `Collection Children` (`node_geo_collection_children.cc`): the child
/// collections and the objects of `collection`, each sorted by name like Blender. `Recursive`
/// adds every descendant collection and its objects, each once.
#[must_use]
pub fn collection_children(
    hierarchy: &BTreeMap<String, CollectionChildrenIr>,
    collection: &str,
    recursive: bool,
) -> (Vec<String>, Vec<String>) {
    let children = |name: &str| hierarchy.get(name).map(|c| c.collections.as_slice());
    let mut collections = Vec::new();
    if recursive {
        let mut visited = BTreeSet::new();
        let mut stack: Vec<String> = children(collection)
            .unwrap_or_default()
            .iter()
            .rev()
            .cloned()
            .collect();
        while let Some(child) = stack.pop() {
            if visited.insert(child.clone()) {
                stack.extend(children(&child).unwrap_or_default().iter().rev().cloned());
                collections.push(child);
            }
        }
    } else {
        collections.extend(children(collection).unwrap_or_default().iter().cloned());
    }
    collections.sort_by(|a, b| strcasecmp_natural(a, b));
    let mut sources = vec![collection.to_owned()];
    if recursive {
        sources.extend(collections.iter().cloned());
    }
    let mut seen = BTreeSet::new();
    let mut objects: Vec<String> = sources
        .iter()
        .filter_map(|c| hierarchy.get(c))
        .flat_map(|c| c.objects.iter())
        .filter(|o| seen.insert((*o).clone()))
        .cloned()
        .collect();
    objects.sort_by(|a, b| strcasecmp_natural(a, b));
    (collections, objects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_compares_numbers_and_ignores_case() {
        let mut names = vec!["b10", "B2", "a.1", "a 1", "a", "b02", "b2", "Ä", "_x"];
        names.sort_by(|a, b| strcasecmp_natural(a, b));
        assert_eq!(
            names,
            ["Ä", "_x", "a", "a.1", "a 1", "B2", "b2", "b02", "b10"]
        );
    }

    #[test]
    fn recursive_children_follow_blender() {
        let entry = |collections: &[&str], objects: &[&str]| CollectionChildrenIr {
            collections: collections.iter().map(|s| (*s).to_owned()).collect(),
            objects: objects.iter().map(|s| (*s).to_owned()).collect(),
        };
        let hierarchy = BTreeMap::from([
            ("Root".to_owned(), entry(&["Z", "A"], &["o3", "o1"])),
            ("Z".to_owned(), entry(&["A"], &["o2", "o1"])),
            ("A".to_owned(), entry(&[], &["o10"])),
        ]);
        let (direct, objects) = collection_children(&hierarchy, "Root", false);
        assert_eq!(
            (direct, objects),
            (vec!["A".into(), "Z".into()], vec!["o1".into(), "o3".into()])
        );
        let (all, objects) = collection_children(&hierarchy, "Root", true);
        assert_eq!(all, ["A", "Z"]);
        assert_eq!(objects, ["o1", "o2", "o3", "o10"]);
        assert_eq!(
            collection_children(&hierarchy, "Missing", true),
            (vec![], vec![])
        );
    }
}
