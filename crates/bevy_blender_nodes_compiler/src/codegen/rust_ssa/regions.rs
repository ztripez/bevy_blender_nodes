//! Fuse geometry with identical input dependencies. Only geometry crossing a
//! dependency boundary is retained. Field closures stay local to their kernel.
use super::{CompiledAssetBundle, ExecStage, GeoReg, RustValKind, emit_ssa_region};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

#[derive(Default)]
pub(super) struct Region {
    reads: BTreeSet<GeoReg>,
    inputs: BTreeSet<String>,
    instructions: BTreeSet<GeoReg>,
    pub(super) outputs: BTreeSet<GeoReg>,
}

pub(super) fn partition(bundle: &CompiledAssetBundle, dynamic: bool) -> Vec<Region> {
    let prog = &bundle.geo_ssa;
    let mut pending = if dynamic {
        if bundle.dynamic_stage_regs.is_empty() {
            return Vec::new();
        }
        vec![bundle.cpu_final_output]
    } else {
        bundle.boundary_geo_regs.clone()
    };
    let mut regions = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let owned = crate::geo_lower::zones_vol::collect_owned_body_regs(
        prog,
        (0..prog.instructions.len() as u32).map(GeoReg),
    );
    while let Some(root) = pending.pop() {
        let inputs = prog.param_dependencies(root);
        // A producer has a strict subset of its consumer's inputs, so sorting by
        // cardinality gives a topological ordering without reordering zone bodies.
        let region = regions
            .entry((inputs.len(), inputs.clone()))
            .or_insert_with(|| Region {
                inputs,
                ..Region::default()
            });
        region.outputs.insert(root);
        if !visited.insert(root) {
            continue;
        }
        let mut stack = vec![root];
        while let Some(reg) = stack.pop() {
            if dynamic && bundle.boundary_geo_regs.contains(&reg) {
                region.reads.insert(reg);
                continue;
            }
            let instr = &prog.instructions[reg.0 as usize];
            if reg != root
                && instr.produces_geometry()
                && !owned.contains(&reg)
                && prog.param_dependencies(reg) != region.inputs
            {
                region.reads.insert(reg);
                pending.push(reg);
                continue;
            }
            if region.instructions.insert(reg) {
                stack.extend(instr.operand_regs());
            }
        }
    }
    regions.into_values().collect()
}

// Keep large graphs within Bevy's query tuple arity.
fn tuple(mut fields: Vec<String>) -> String {
    if fields.is_empty() {
        return "()".into();
    }
    while fields.len() > 8 {
        fields = fields
            .chunks(8)
            .map(|chunk| format!("({},)", chunk.join(",")))
            .collect();
    }
    format!("({},)", fields.join(","))
}

impl Region {
    fn id(&self) -> u32 {
        // Every region was seeded by at least one requested output.
        self.outputs
            .first()
            .unwrap_or_else(|| unreachable!("empty graph region"))
            .0
    }

    fn unchanged(&self, bundle: &CompiledAssetBundle) -> String {
        let mut test = String::new();
        for input in &bundle.report.inputs {
            if self.inputs.contains(&input.input.name) {
                let (old, current) = if input.primary_stage == ExecStage::CpuCreation {
                    ("old_creation", "creation")
                } else {
                    ("old_dynamic", "dynamic")
                };
                let _ = write!(
                    test,
                    " && {old}.{0} == {current}.{0}",
                    input.input.rust_ident
                );
            }
        }
        test
    }

    // One kernel serves both direct trait calls and the generated ECS system.
    fn kernel(
        &self,
        bundle: &CompiledAssetBundle,
        kinds: &[RustValKind],
        dynamic: bool,
        pascal: &str,
    ) -> String {
        let id = self.id();
        let mut fields = String::new();
        let mut values = String::new();
        let mut args = String::new();
        for r in &self.outputs {
            let _ = write!(fields, "reg_{}: Arc<GeoData>,", r.0);
            let _ = write!(values, "reg_{},", r.0);
        }
        if dynamic {
            let _ = write!(args, "dynamic: &{pascal}DynamicParams,");
        }
        for r in &self.reads {
            let _ = write!(args, "reg_{}: Arc<GeoData>,", r.0);
        }
        let mut body = String::new();
        emit_ssa_region(
            &mut body,
            bundle,
            kinds,
            &self.instructions,
            &BTreeSet::new(),
            dynamic,
        );
        format!(
            r"
        #[derive(Component, Default)]
        struct Region{id} {{ {fields} elapsed_us: u128 }}
        impl {pascal}CreationParams {{
            fn kernel_{id}(&self, ctx: &StaticAssetContext, {args}) -> Region{id} {{
                let start = std::time::Instant::now();
                bevy_blender_nodes::core::domain::mesh_topology::bump_eval_epoch();
                let empty_geo = GeoData::default();
                {body}
                Region{id} {{ {values} elapsed_us: start.elapsed().as_micros() }}
            }}
        }}"
        )
    }

    pub(super) fn direct(&self, out: &mut String, dynamic: bool) {
        let id = self.id();
        let mut args = if dynamic {
            String::from("dynamic,")
        } else {
            String::new()
        };
        let mut fields = String::new();
        for reg in &self.reads {
            let _ = write!(args, "Arc::clone(&reg_{}),", reg.0);
        }
        for reg in &self.outputs {
            let _ = write!(fields, "reg_{},", reg.0);
        }
        let _ = writeln!(
            out,
            "let Region{id} {{ {fields} .. }} = self.kernel_{id}(ctx, {args});"
        );
    }

    fn system(
        &self,
        bundle: &CompiledAssetBundle,
        sources: &BTreeMap<GeoReg, u32>,
        dynamic: bool,
        pascal: &str,
        schedule: &mut String,
    ) -> String {
        let id = self.id();
        let deps: BTreeSet<_> = self.reads.iter().map(|r| sources[r]).collect();
        let types = tuple(deps.iter().map(|d| format!("&Region{d}")).collect());
        let names = tuple(deps.iter().map(|d| format!("r{d}")).collect());
        let mut args = if dynamic {
            String::from("dynamic,")
        } else {
            String::new()
        };
        for reg in &self.reads {
            let _ = write!(args, "Arc::clone(&r{}.reg_{}),", sources[reg], reg.0);
        }
        let test = self.unchanged(bundle);
        let _ = write!(
            schedule,
            "app.register_required_components::<Self, Region{id}>().add_systems(Update, run_{id}.in_set(GraphSystems)"
        );
        for d in &deps {
            let _ = write!(schedule, ".after(run_{d})");
        }
        schedule.push_str(");\n");
        format!(
            r"
        fn run_{id}(mut roots: Query<(&{pascal}CreationParams, &{pascal}DynamicParams, &PreviousInputs<{pascal}CreationParams>, &mut Region{id}, {types}),
            Or<(Changed<{pascal}CreationParams>, Changed<{pascal}DynamicParams>)>>) {{
            let ctx = {pascal}CreationParams::static_context();
            roots.par_iter_mut().for_each(|(creation, dynamic, previous, mut output, {names})| {{
                if let Some((old_creation, old_dynamic)) = previous.get(){test} {{ return; }}
                *output = creation.kernel_{id}(&ctx, {args});
            }});
        }}"
        )
    }
}

pub(super) fn emit_graph(bundle: &CompiledAssetBundle, pascal: &str) -> (String, String) {
    let kinds = super::infer_register_kinds(&bundle.geo_ssa);
    let mut definitions = String::new();
    let mut schedule = String::from(
        "app.configure_sets(Update, GraphSystems.in_set(ProceduralSet::Evaluate).run_if(needs_graph));",
    );
    let mut sources = BTreeMap::new();
    let mut types = Vec::new();
    let mut names = Vec::new();
    let mut times = String::new();
    let mut order = String::new();
    for dynamic in [false, true] {
        for region in partition(bundle, dynamic) {
            let id = region.id();
            definitions.push_str(&region.kernel(bundle, &kinds, dynamic, pascal));
            definitions.push_str(&region.system(bundle, &sources, dynamic, pascal, &mut schedule));
            types.push(format!("Ref<Region{id}>"));
            names.push(format!("r{id}"));
            let stage = if dynamic { "dynamic_us" } else { "creation_us" };
            let _ = writeln!(
                times,
                "let {stage} = {stage} + if r{id}.is_changed() {{ r{id}.elapsed_us }} else {{ 0 }};"
            );
            let _ = write!(order, ".after(run_{id})");
            for output in region.outputs {
                sources.insert(output, id);
            }
        }
    }
    let final_reg = bundle.cpu_final_output;
    let owner = sources[&final_reg];
    let last = final_reg.0;
    let types = tuple(types);
    let names = tuple(names);
    let _ = writeln!(
        schedule,
        "app.add_systems(Update, finish_graph.in_set(GraphSystems){order});"
    );
    let _ = writeln!(
        definitions,
        r"
        #[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
        struct GraphSystems;

        fn needs_graph(roots: Query<(&{pascal}CreationParams, &{pascal}DynamicParams, &PreviousInputs<{pascal}CreationParams>),
            Or<(Changed<{pascal}CreationParams>, Changed<{pascal}DynamicParams>)>>) -> bool {{
            roots.iter().any(|(creation, dynamic, previous)| previous.needs_scene(creation, dynamic))
        }}

        fn finish_graph(mut roots: Query<(&{pascal}CreationParams, &{pascal}DynamicParams, &PreviousInputs<{pascal}CreationParams>, &mut Evaluation<{pascal}CreationParams>, {types}),
            Or<(Changed<{pascal}CreationParams>, Changed<{pascal}DynamicParams>)>>) {{
            let ctx = {pascal}CreationParams::static_context();
            roots.par_iter_mut().for_each(|(creation, dynamic, previous, mut result, {names})| {{
                if !previous.needs_scene(creation,dynamic) {{ return; }}
                let (creation_us, dynamic_us) = (0_u128,0_u128);
                {times}
                let start = std::time::Instant::now();
                let scene = creation.assemble(&ctx,dynamic,&r{owner}.reg_{last});
                result.publish(scene, creation_us, dynamic_us + start.elapsed().as_micros());
            }});
        }}"
    );
    (definitions, schedule)
}
