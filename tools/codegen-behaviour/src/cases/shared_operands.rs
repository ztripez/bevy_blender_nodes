//! Fields that reuse their operands, which generated code must still type-check quickly.

use super::{Case, case, node, sock, store, two_quads};

pub(super) fn all() -> Vec<Case> {
    vec![shared_operand_chain()]
}

/// How many Math nodes the chain has.
const DEPTH: usize = 30;

/// `Index`, then Math nodes that each add the two before them, stored as `chain`. Without
/// erasing closure types, rustc's type checking of such a chain is exponential in its depth.
fn shared_operand_chain() -> Case {
    let math = |k: usize| format!("M{k}");
    let mut nodes = vec![node(
        "Index",
        "GeometryNodeInputIndex",
        &[],
        vec![],
        vec![sock("Index", "Int")],
    )];
    let mut wires = vec![
        ("Index.Index".to_owned(), "M0.Value".to_owned()),
        ("Index.Index".to_owned(), "M0.Value_001".to_owned()),
        ("Index.Index".to_owned(), "M1.Value_001".to_owned()),
        ("M0.Value".to_owned(), "M1.Value".to_owned()),
    ];
    for k in 0..DEPTH {
        nodes.push(node(
            &math(k),
            "ShaderNodeMath",
            &[("operation", "ADD")],
            vec![sock("Value", "Float"), sock("Value_001", "Float")],
            vec![sock("Value", "Float")],
        ));
        if k >= 2 {
            wires.push((
                format!("{}.Value", math(k - 1)),
                format!("{}.Value", math(k)),
            ));
            wires.push((
                format!("{}.Value", math(k - 2)),
                format!("{}.Value_001", math(k)),
            ));
        }
    }
    nodes.push(store("chain", "POINT", "FLOAT", "Float"));
    wires.push(("In.Geometry".to_owned(), "chain.Geometry".to_owned()));
    wires.push((
        format!("{}.Value", math(DEPTH - 1)),
        "chain.Value".to_owned(),
    ));
    wires.push(("chain.Geometry".to_owned(), "Out.Geometry".to_owned()));
    let wires: Vec<(&str, &str)> = wires
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    case("shared_operand_chain", two_quads(vec![]), nodes, &wires)
}
