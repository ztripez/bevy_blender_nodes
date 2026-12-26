//! Splits a geometry graph into regions, the unit in which a plugin evaluates it.
//!
//! A region is the part of the graph that depends on the same inputs, so it has to be evaluated
//! again exactly when one of them changes. Only geometry crosses from one region to the next.
//! Fields and the bodies of zones belong to every region that uses them.
//!
//! Geometry that a region keeps for others has a price: it takes memory, and the next node that
//! edits it has to copy it. So geometry that is as cheap to make as to copy is not kept.

use crate::geo_lower::{GeoInstr, GeoReg, GeoSsaProgram, zones_vol::collect_owned_body_regs};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// Something outside the graph that a node reads.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RegionInput {
    /// The geometry at the Group Input.
    Geometry,
    /// The parameter with this name.
    Param(String),
}

type Inputs = Rc<BTreeSet<RegionInput>>;

/// The nodes of a graph that depend on the same inputs.
#[derive(Clone, Debug)]
pub struct Region {
    /// What the nodes depend on, directly or through other regions.
    pub inputs: Rc<BTreeSet<RegionInput>>,
    /// Geometry of other regions that the nodes read.
    pub reads: BTreeSet<GeoReg>,
    /// All registers that the region computes.
    pub instructions: BTreeSet<GeoReg>,
    /// Geometry that other regions read, or that leaves the graph.
    pub outputs: BTreeSet<GeoReg>,
}

/// The inputs that each register depends on, directly or through its operands.
fn inputs_of_registers(prog: &GeoSsaProgram) -> Vec<Inputs> {
    fn visit(prog: &GeoSsaProgram, reg: GeoReg, found: &mut Vec<Option<Inputs>>) -> Inputs {
        if let Some(inputs) = &found[reg.0 as usize] {
            return Rc::clone(inputs);
        }
        let instr = &prog.instructions[reg.0 as usize];
        let mut inputs: BTreeSet<RegionInput> =
            instr.params().into_iter().map(RegionInput::Param).collect();
        if matches!(instr, GeoInstr::InputGeometry) {
            inputs.insert(RegionInput::Geometry);
        }
        for operand in instr.operand_regs() {
            inputs.extend(visit(prog, operand, found).iter().cloned());
        }
        let inputs = Rc::new(inputs);
        found[reg.0 as usize] = Some(Rc::clone(&inputs));
        inputs
    }
    let mut found = vec![None; prog.instructions.len()];
    (0..prog.instructions.len() as u32)
        .map(|reg| visit(prog, GeoReg(reg), &mut found))
        .collect()
}

/// Whether the node only hands out geometry of the exported asset, which is shared.
const fn is_source(instr: &GeoInstr) -> bool {
    matches!(
        instr,
        GeoInstr::InputGeometry
            | GeoInstr::ObjectInfoGeometry {
                relative_transform: None,
                ..
            }
    )
}

/// Whether the node costs about as much as a copy of its result, or nothing.
fn costs_a_copy(instr: &GeoInstr) -> bool {
    matches!(
        instr,
        GeoInstr::JoinGeometry { .. } | GeoInstr::RealizeInstances { .. }
    ) || is_source(instr)
        || !instr.produces_geometry() && instr.operand_regs().is_empty()
}

/// Moves the nodes of cheap regions into the one region that reads them.
fn absorb_cheap_regions(prog: &GeoSsaProgram, mut regions: Vec<Region>) -> Vec<Region> {
    let mut index = 0;
    while index < regions.len() {
        let region = &regions[index];
        let mut readers =
            (0..regions.len()).filter(|&r| !regions[r].reads.is_disjoint(&region.outputs));
        let is_cheap = |reg: &GeoReg| costs_a_copy(&prog.instructions[reg.0 as usize]);
        if let (Some(reader), None) = (readers.next(), readers.next())
            && region.instructions.iter().all(is_cheap)
        {
            let cheap = regions.remove(index);
            // The reader comes later, so it moved up by one.
            let reader = &mut regions[reader - 1];
            reader.reads.retain(|reg| !cheap.outputs.contains(reg));
            reader.reads.extend(cheap.reads);
            reader.instructions.extend(cheap.instructions);
        } else {
            index += 1;
        }
    }
    regions
}

/// The regions that produce geometry `output`, each after the regions it reads.
pub(crate) fn partition(prog: &GeoSsaProgram, output: GeoReg) -> Vec<Region> {
    let inputs = inputs_of_registers(prog);
    let in_zone = collect_owned_body_regs(prog, (0..prog.instructions.len() as u32).map(GeoReg));

    // A region reads only regions with fewer inputs than its own, so the count orders them.
    let mut regions: BTreeMap<(usize, Inputs), Region> = BTreeMap::new();
    let mut pending = vec![output];
    let mut done = BTreeSet::new();
    while let Some(output) = pending.pop() {
        let of_region = &inputs[output.0 as usize];
        let region = regions
            .entry((of_region.len(), Rc::clone(of_region)))
            .or_insert_with(|| Region {
                inputs: Rc::clone(of_region),
                reads: BTreeSet::new(),
                instructions: BTreeSet::new(),
                outputs: BTreeSet::new(),
            });
        region.outputs.insert(output);
        if !done.insert(output) {
            continue;
        }
        let mut stack = vec![output];
        while let Some(reg) = stack.pop() {
            let instr = &prog.instructions[reg.0 as usize];
            if instr.produces_geometry()
                && !in_zone.contains(&reg)
                && !is_source(instr)
                && inputs[reg.0 as usize] != region.inputs
            {
                region.reads.insert(reg);
                pending.push(reg);
            } else if region.instructions.insert(reg) {
                stack.extend(instr.operand_regs());
            }
        }
    }
    absorb_cheap_regions(prog, regions.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(program: &mut GeoSsaProgram, name: &str) -> GeoReg {
        program.push(GeoInstr::InputParam {
            name: name.into(),
            rust_ident: name.into(),
            default_value: 0.,
            is_int: false,
            is_bool: false,
        })
    }

    fn points(program: &mut GeoSsaProgram, points: GeoReg, radius: GeoReg) -> GeoReg {
        program.push(GeoInstr::SetPointRadius {
            points,
            selection: None,
            radius,
        })
    }

    fn program() -> GeoSsaProgram {
        GeoSsaProgram {
            instructions: Vec::new(),
            final_output: GeoReg(0),
            grid_regs: BTreeSet::new(),
        }
    }

    /// What each region reads and keeps, and its number of inputs.
    fn summary(regions: &[Region]) -> Vec<(Vec<GeoReg>, Vec<GeoReg>, usize)> {
        let list = |set: &BTreeSet<GeoReg>| set.iter().copied().collect();
        regions
            .iter()
            .map(|r| (list(&r.reads), list(&r.outputs), r.inputs.len()))
            .collect()
    }

    #[test]
    fn nodes_with_equal_inputs_share_a_region() {
        let mut program = program();
        let input = program.push(GeoInstr::InputGeometry);
        let _ = param(&mut program, "unused");
        let [a, b] = ["a", "b"].map(|name| param(&mut program, name));
        let one = program.push(GeoInstr::ConstFloat(1.));
        let fixed = points(&mut program, input, one);
        let scaled = points(&mut program, fixed, a);
        let twice = points(&mut program, scaled, a);
        let last = points(&mut program, twice, b);
        let regions = partition(&program, last);
        assert_eq!(
            summary(&regions),
            [
                (vec![], vec![fixed], 1),
                (vec![fixed], vec![twice], 2),
                (vec![twice], vec![last], 3),
            ]
        );
        assert_eq!(
            regions[1].instructions,
            BTreeSet::from([a, scaled, twice]),
            "geometry that stays inside is not kept"
        );
    }

    #[test]
    fn sources_and_joins_are_made_again_instead_of_kept() {
        let mut program = program();
        let input = program.push(GeoInstr::InputGeometry);
        let [a, b, c] = ["a", "b", "c"].map(|name| param(&mut program, name));
        let left = points(&mut program, input, a);
        let right = points(&mut program, input, b);
        let joined = program.push(GeoInstr::JoinGeometry {
            inputs: vec![left, right],
        });
        let last = points(&mut program, joined, c);
        let regions = partition(&program, last);
        let sides = [(vec![], vec![left], 2), (vec![], vec![right], 2)];
        let [first, second] = sides;
        assert_eq!(
            summary(&regions),
            [first, second, (vec![left, right], vec![last], 4)]
        );
        assert!(regions[2].instructions.contains(&joined));

        // Two regions read it now, and each would make its own.
        let d = param(&mut program, "d");
        let other = points(&mut program, joined, d);
        let both = program.push(GeoInstr::JoinGeometry {
            inputs: vec![last, other],
        });
        let kept: Vec<_> = partition(&program, both)
            .into_iter()
            .flat_map(|r| r.outputs)
            .collect();
        assert_eq!(kept, [left, right, joined, last, other, both]);
    }

    #[test]
    fn an_unchanged_input_is_a_region() {
        let mut program = program();
        let input = program.push(GeoInstr::InputGeometry);
        assert_eq!(
            summary(&partition(&program, input)),
            [(vec![], vec![input], 1)]
        );
    }
}
