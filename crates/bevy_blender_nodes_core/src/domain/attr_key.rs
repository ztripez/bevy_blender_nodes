//! Allocation-free lookups in maps keyed by `(domain, attribute name)`.
//!
//! Fields read named attributes once per element, so a lookup must not build an owned key.

use super::AttrDomainIr;
use std::{borrow::Borrow, cmp::Ordering, collections::BTreeMap};

/// An owned or borrowed `(domain, name)` key.
trait AttrKey {
    fn parts(&self) -> (AttrDomainIr, &str);
}

impl AttrKey for (AttrDomainIr, String) {
    fn parts(&self) -> (AttrDomainIr, &str) {
        (self.0, &self.1)
    }
}

impl AttrKey for (AttrDomainIr, &str) {
    fn parts(&self) -> (AttrDomainIr, &str) {
        *self
    }
}

impl<'a> Borrow<dyn AttrKey + 'a> for (AttrDomainIr, String) {
    fn borrow(&self) -> &(dyn AttrKey + 'a) {
        self
    }
}

// `Borrow` requires the same order as the owned tuple: domain first, then the name.
impl Ord for dyn AttrKey + '_ {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts().cmp(&other.parts())
    }
}

impl PartialOrd for dyn AttrKey + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for dyn AttrKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn AttrKey + '_ {}

/// Reads an attribute map by borrowed name.
pub(crate) trait AttributeMap {
    /// The stored values of one attribute.
    type Column;

    /// The attribute `name` stored on exactly `domain`.
    fn column(&self, domain: AttrDomainIr, name: &str) -> Option<&Self::Column>;

    /// Whether `name` is stored on exactly `domain`.
    fn has_column(&self, domain: AttrDomainIr, name: &str) -> bool {
        self.column(domain, name).is_some()
    }
}

impl<V> AttributeMap for BTreeMap<(AttrDomainIr, String), V> {
    type Column = V;

    fn column(&self, domain: AttrDomainIr, name: &str) -> Option<&V> {
        self.get(&(domain, name) as &dyn AttrKey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_lookups_find_what_owned_lookups_find() {
        let domains = [
            AttrDomainIr::Point,
            AttrDomainIr::Edge,
            AttrDomainIr::Face,
            AttrDomainIr::Corner,
            AttrDomainIr::Instance,
            AttrDomainIr::Curve,
        ];
        let names = ["", "a", "ab", "b", "position", "é", "z"];
        let mut map = BTreeMap::new();
        for (d, &domain) in domains.iter().enumerate() {
            for (n, name) in names.iter().enumerate() {
                if (d + n) % 3 != 0 {
                    map.insert((domain, (*name).to_owned()), (d, n));
                }
            }
        }
        for &domain in &domains {
            for name in names.iter().copied().chain(["missing"]) {
                let owned = map.get(&(domain, name.to_owned()));
                assert_eq!(map.column(domain, name), owned, "{domain:?} {name:?}");
                assert_eq!(map.has_column(domain, name), owned.is_some());
            }
        }
    }
}
