//! The one domain and type of each named attribute that joined geometry stores.
//!
//! A geometry holds a name once. Where the inputs of a join disagree, Blender keeps the domain
//! with the highest priority and the most complex type among all of them, and reads every input
//! there (`GeometrySet::GatheredAttributes::add`, `realize_instances.cc`).

use super::{AttrColumn, AttrDomainIr, PlacedInstance};
use std::collections::BTreeMap;

/// Where and as what an attribute is stored.
pub(super) struct Kind {
    pub domain: AttrDomainIr,
    /// A column of the type, without elements.
    pub empty: AttrColumn,
}

/// The kind of every attribute gathered so far, by name.
#[derive(Default)]
pub(super) struct Kinds(BTreeMap<String, Kind>);

impl Kinds {
    /// Counts an attribute that is on `domain` and has the type of `like`.
    pub fn add(&mut self, name: &str, domain: AttrDomainIr, like: &AttrColumn) {
        let Some(kind) = self.0.get_mut(name) else {
            let empty = like.zeros_like(0);
            self.0.insert(name.to_owned(), Kind { domain, empty });
            return;
        };
        if priority(domain) > priority(kind.domain) {
            kind.domain = domain;
        }
        if complexity(like) > complexity(&kind.empty) {
            kind.empty = like.zeros_like(0);
        }
    }

    /// Counts the attributes that `instance` gives to its contents.
    pub fn add_instance(&mut self, instance: &PlacedInstance) {
        for (name, value) in &instance.attributes {
            let like = AttrColumn::filled(*value, 0);
            self.add(name, AttrDomainIr::Instance, &like);
        }
    }

    /// Counts the attributes of `instances`, which realizing puts on `domain`.
    pub fn add_realized(&mut self, instances: &Self, domain: AttrDomainIr) {
        for (name, kind) in &instances.0 {
            self.add(name, domain, &kind.empty);
        }
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|name, _| keep(name));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Kind)> {
        self.0.iter().map(|(name, kind)| (name.as_str(), kind))
    }

    pub fn into_columns(self) -> BTreeMap<(AttrDomainIr, String), AttrColumn> {
        self.0
            .into_iter()
            .map(|(name, kind)| ((kind.domain, name), kind.empty))
            .collect()
    }
}

/// `attribute_domain_priority` in Blender's `attribute_storage` code.
pub(super) fn priority(domain: AttrDomainIr) -> u8 {
    match domain {
        AttrDomainIr::Instance => 0,
        AttrDomainIr::Curve => 1,
        AttrDomainIr::Face => 2,
        AttrDomainIr::Edge => 3,
        AttrDomainIr::Point => 4,
        AttrDomainIr::Corner => 5,
    }
}

/// `attribute_data_type_complexity` in Blender's attribute code.
fn complexity(column: &AttrColumn) -> u8 {
    match column {
        AttrColumn::Bool(_) => 0,
        AttrColumn::Int(_) => 1,
        AttrColumn::Float(_) => 2,
        AttrColumn::Vec3(_) => 3,
        AttrColumn::Quat(_) => 4,
        AttrColumn::Color(_) => 5,
        AttrColumn::Mat4(_) => 6,
    }
}
