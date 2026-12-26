//! Emits one Bevy component and kernel for each region of a graph.
//!
//! The component holds the geometry that other regions read or that leaves the graph. A field that
//! two regions use is emitted in both.

use super::rust_ssa::{RustValKind, emit_ssa_region, infer_register_kinds, param_owner};
use crate::{
    analysis::{CompiledAssetBundle, InputClassification},
    geo_lower::GeoReg,
    regions::{Region, RegionInput},
};
use bevy_blender_nodes_ir::ExecStage;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

/// A tuple of `fields`, nested where Bevy's queries limit the length.
fn tuple(mut fields: Vec<String>) -> String {
    if fields.is_empty() {
        return "()".into();
    }
    while fields.len() > 8 {
        fields = fields
            .chunks(8)
            .map(|chunk| format!("({},)", chunk.join(", ")))
            .collect();
    }
    format!("({},)", fields.join(", "))
}

impl Region {
    /// Names the region after its first output.
    fn id(&self) -> u32 {
        self.outputs.first().map_or(0, |reg| reg.0)
    }

    /// The parameters among the region's inputs.
    fn params<'a>(
        &'a self,
        bundle: &'a CompiledAssetBundle,
    ) -> impl Iterator<Item = &'a InputClassification> {
        bundle.report.inputs.iter().filter(|input| {
            super::param_field(&input.input).is_some()
                && self
                    .inputs
                    .contains(&RegionInput::Param(input.input.name.clone()))
        })
    }

    /// The condition under which the region is evaluated again.
    fn staleness(&self, bundle: &CompiledAssetBundle) -> String {
        let mut changes: Vec<_> = self
            .params(bundle)
            .map(|input| {
                let field = format!("{}.{}", param_owner(input), input.input.rust_ident);
                format!("old.{field} != new.{field}")
            })
            .collect();
        if self.inputs.contains(&RegionInput::Geometry) {
            changes.push("!old.geometry.shares_with(&new.geometry)".into());
        }
        if changes.is_empty() {
            "false".into()
        } else {
            changes.join(" || ")
        }
    }

    fn description(&self, bundle: &CompiledAssetBundle) -> String {
        let geometry = self.inputs.contains(&RegionInput::Geometry);
        let names: Vec<_> = self
            .params(bundle)
            .map(|input| format!("`{}`", input.input.name))
            .chain(geometry.then(|| "the input geometry".into()))
            .collect();
        if names.is_empty() {
            "Geometry that depends on no input.".into()
        } else {
            format!("Geometry that depends on {}.", names.join(", "))
        }
    }

    /// The component that holds the outputs, and the kernel that computes them.
    fn emit(
        &self,
        bundle: &CompiledAssetBundle,
        kinds: &[RustValKind],
        owners: &BTreeMap<GeoReg, u32>,
        pascal: &str,
    ) -> String {
        let id = self.id();
        let doc = self.description(bundle);
        let stale = self.staleness(bundle);
        let is_dynamic = self
            .params(bundle)
            .any(|input| input.primary_stage != ExecStage::CpuCreation);
        let mut fields = String::new();
        let mut outputs = String::new();
        for GeoReg(reg) in &self.outputs {
            let _ = write!(fields, "reg_{reg}: Arc<GeoData>, ");
            let _ = write!(outputs, "reg_{reg}, ");
        }
        let producers = self.producers(owners);
        let types = tuple(
            producers
                .iter()
                .map(|r| format!("&'static Region{r}"))
                .collect(),
        );
        let names = tuple(producers.iter().map(|r| format!("region_{r}")).collect());
        let mut body = String::new();
        for reg in &self.reads {
            let _ = writeln!(
                body,
                "let reg_{0} = Arc::clone(&region_{1}.reg_{0});",
                reg.0, owners[reg]
            );
        }
        emit_ssa_region(&mut body, bundle, kinds, &self.instructions);
        format!(
            r"
#[doc = {doc:?}]
#[derive(Component, Clone, Debug, Default)]
pub struct Region{id} {{ {fields} }}

impl GraphRegion for Region{id} {{
    type Asset = {pascal}CreationParams;
    type Reads = {types};
    const IS_DYNAMIC: bool = {is_dynamic};

    fn is_stale(old: &AssetInputs<Self::Asset>, new: &AssetInputs<Self::Asset>) -> bool {{
        {stale}
    }}

    fn evaluate(
        AssetInputs {{ creation, dynamic, .. }}: &AssetInputs<Self::Asset>,
        {names}: QueryItem<'_, '_, Self::Reads>,
        ctx: &StaticAssetContext,
    ) -> Self {{
        bevy_blender_nodes::core::domain::mesh_topology::bump_eval_epoch();
        let empty_data = GeoData::default();
        let empty_geo = FieldCtx::new(&empty_data);
{body}
        Self {{ {outputs} }}
    }}
}}
"
        )
    }

    /// The regions whose geometry this region reads.
    fn producers(&self, owners: &BTreeMap<GeoReg, u32>) -> BTreeSet<u32> {
        self.reads.iter().map(|reg| owners[reg]).collect()
    }
}

/// Emits the components and kernels of all regions, and the bundle that holds them.
pub(super) fn emit_regions(bundle: &CompiledAssetBundle, pascal: &str) -> String {
    let kinds = infer_register_kinds(&bundle.geo_ssa);
    let regions = &bundle.regions;
    let owners: BTreeMap<GeoReg, u32> = regions
        .iter()
        .flat_map(|region| region.outputs.iter().map(|&reg| (reg, region.id())))
        .collect();

    let mut out = String::new();
    let [mut fields, mut copies, mut updates, mut registrations] = [const { String::new() }; 4];
    for region in regions {
        let id = region.id();
        out.push_str(&region.emit(bundle, &kinds, &owners, pascal));
        let reads = region.producers(&owners);
        let reads = tuple(reads.iter().map(|r| format!("&self.region_{r}")).collect());
        let _ = writeln!(fields, "    region_{id}: Region{id},");
        let _ = writeln!(copies, "            region_{id}: region_{id}.clone(),");
        let _ = writeln!(
            updates,
            "        run.update(&mut self.region_{id}, {reads});"
        );
        let _ = writeln!(registrations, "        add_region::<Region{id}>(app);");
    }
    let ids = regions.iter().map(Region::id);
    let types = tuple(
        ids.clone()
            .map(|id| format!("&'static Region{id}"))
            .collect(),
    );
    let names = tuple(ids.map(|id| format!("region_{id}")).collect());
    let output = bundle.cpu_final_output;
    let owner = owners[&output];
    let _ = write!(
        out,
        r"
/// The regions of the node graph. Each keeps its geometry until one of its inputs changes.
#[derive(Bundle, Clone, Debug, Default)]
pub struct {pascal}Regions {{
{fields}}}

impl RegionBundle for {pascal}Regions {{
    type Asset = {pascal}CreationParams;
    type Query = {types};

    fn from_query({names}: QueryItem<'_, '_, Self::Query>) -> Self {{
        Self {{
{copies}        }}
    }}

    fn update(&mut self, run: &RegionRun<'_, Self::Asset>) {{
{updates}    }}

    fn output(&self) -> &Arc<GeoData> {{
        &self.region_{owner}.reg_{output}
    }}

    fn register(app: &mut App) {{
{registrations}    }}
}}
",
        output = output.0
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_tuples_nest() {
        let fields = |n: usize| (0..n).map(|i| i.to_string()).collect();
        assert_eq!(tuple(fields(0)), "()");
        assert_eq!(tuple(fields(1)), "(0,)");
        assert_eq!(tuple(fields(10)), "((0, 1, 2, 3, 4, 5, 6, 7,), (8, 9,),)");
    }
}
