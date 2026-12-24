//! `--set NAME=VALUE`: other input values than the exported ones.

use anyhow::{Context, bail, ensure};
use bevy_blender_nodes_compiler::menu_items;
use bevy_blender_nodes_ir::{AssetInputIr, InputSourceIr, ProjectIr, SocketValue, ValueType};

/// Replaces the default value of each input named in `settings`. The last setting of an input wins.
pub fn apply(project: &mut ProjectIr, settings: &[String]) -> anyhow::Result<()> {
    for setting in settings {
        let (index, text) = find(&project.inputs, setting)?;
        let input = &project.inputs[index];
        let value =
            parse(project, input, text).with_context(|| format!("cannot set `{}`", input.name))?;
        project.inputs[index].default_value = value;
    }
    Ok(())
}

/// The input that `setting` names, and the text after its `=`. A Blender name can hold a `=` too.
fn find<'a>(inputs: &[AssetInputIr], setting: &'a str) -> anyhow::Result<(usize, &'a str)> {
    let mut splits = setting.match_indices('=').peekable();
    ensure!(
        splits.peek().is_some(),
        "expected --set \"NAME=VALUE\", got `{setting}`"
    );
    splits
        .find_map(|(at, _)| {
            let name = setting[..at].trim();
            let index = inputs.iter().position(|i| i.name.trim() == name)?;
            Some((index, setting[at + 1..].trim()))
        })
        .with_context(|| {
            let known: Vec<_> = inputs.iter().map(|i| format!("`{}`", i.name)).collect();
            format!(
                "no input matches `{setting}`; this asset has {}",
                known.join(", ")
            )
        })
}

fn parse(project: &ProjectIr, input: &AssetInputIr, text: &str) -> anyhow::Result<SocketValue> {
    let identifier = match &input.source {
        InputSourceIr::ModifierSocket { identifier } => Some(identifier),
        _ => None,
    };
    if let Some(driver) = project
        .modifier_drivers
        .iter()
        .find(|d| Some(&d.socket_identifier) == identifier)
    {
        let mut read: Vec<_> = driver.expr.names().into_iter().collect();
        for name in &mut read {
            *name = driver.variables.get(name).unwrap_or(name).clone();
        }
        bail!("a driver computes it from {}", read.join(", "));
    }
    Ok(match input.value_type {
        ValueType::Float => SocketValue::Float(number(text)?),
        ValueType::Int => {
            let value: i32 = text
                .parse()
                .with_context(|| format!("expected a whole number, got `{text}`"))?;
            ensure!(
                value.unsigned_abs() <= 1 << f32::MANTISSA_DIGITS,
                "eval holds whole numbers exactly only up to {}",
                1 << f32::MANTISSA_DIGITS
            );
            SocketValue::Int(value)
        }
        ValueType::Bool => SocketValue::Bool(match text.to_ascii_lowercase().as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => bail!("expected true or false, got `{text}`"),
        }),
        ValueType::Vec3 | ValueType::Rotation => match numbers(text)?[..] {
            [x, y, z] => SocketValue::Vec3([x, y, z]),
            _ => bail!("expected three numbers such as `0,0,1.5`, got `{text}`"),
        },
        ValueType::Color => match numbers(text)?[..] {
            [r, g, b] => SocketValue::Vec4([r, g, b, 1.0]),
            [r, g, b, a] => SocketValue::Vec4([r, g, b, a]),
            _ => bail!("expected three or four numbers such as `0.8,0.2,0.1`, got `{text}`"),
        },
        ValueType::Menu => {
            let items = identifier.map_or_else(Vec::new, |id| menu_items(project, id));
            ensure!(
                items.is_empty() || items.iter().any(|item| item == text),
                "expected one of the menu items {}, got `{text}`",
                items.join(", ")
            );
            SocketValue::Str(text.into())
        }
        ValueType::String => SocketValue::Str(text.into()),
        other => bail!("inputs of type {other:?} keep their exported value"),
    })
}

fn number(text: &str) -> anyhow::Result<f32> {
    let value: f32 = text
        .parse()
        .with_context(|| format!("expected a number, got `{text}`"))?;
    ensure!(value.is_finite(), "expected a finite number, got `{text}`");
    Ok(value)
}

fn numbers(text: &str) -> anyhow::Result<Vec<f32>> {
    text.split(',').map(|part| number(part.trim())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_blender_nodes_ir::{DriverExprIr, ModifierInputDriverIr};
    use std::collections::BTreeMap;

    fn project() -> ProjectIr {
        let mut project = ProjectIr::new("Fern", "Fern");
        for (name, value_type, default_value) in [
            ("Leaf loss", ValueType::Float, SocketValue::Float(0.)),
            ("Seed", ValueType::Int, SocketValue::Int(1)),
            ("Wet", ValueType::Bool, SocketValue::Bool(false)),
            ("Wind", ValueType::Vec3, SocketValue::Vec3([0.; 3])),
            ("Tint", ValueType::Color, SocketValue::Vec4([1.; 4])),
            ("Label", ValueType::String, SocketValue::Str("a".into())),
            ("Parts", ValueType::Collection, SocketValue::Str("P".into())),
            ("Driven", ValueType::Float, SocketValue::Float(0.)),
            ("a=b", ValueType::Float, SocketValue::Float(0.)),
        ] {
            project.inputs.push(AssetInputIr {
                name: name.into(),
                rust_ident: name.to_lowercase(),
                panel: None,
                value_type,
                default_value,
                min_value: None,
                max_value: None,
                description: String::new(),
                hidden: false,
                source: InputSourceIr::ModifierSocket {
                    identifier: name.into(),
                },
            });
        }
        project.modifier_drivers.push(ModifierInputDriverIr {
            socket_identifier: "Driven".into(),
            socket_name: "Driven".into(),
            variables: BTreeMap::from([("s".into(), "Seed".into())]),
            expr: DriverExprIr::Var("s".into()),
        });
        project
    }

    fn set(setting: &str) -> anyhow::Result<SocketValue> {
        let mut project = project();
        let (index, _) = find(&project.inputs, setting)?;
        apply(&mut project, &[setting.into()])?;
        Ok(project.inputs.swap_remove(index).default_value)
    }

    #[test]
    fn values_are_read_as_the_type_of_their_input() -> anyhow::Result<()> {
        for (setting, expected) in [
            ("Leaf loss=0.4", SocketValue::Float(0.4)),
            (" Leaf loss = 2 ", SocketValue::Float(2.)),
            ("Seed=-7", SocketValue::Int(-7)),
            ("Wet=true", SocketValue::Bool(true)),
            ("Wet=0", SocketValue::Bool(false)),
            ("Wind=0, 0,1.5", SocketValue::Vec3([0., 0., 1.5])),
            ("Tint=0.5,0.25,0", SocketValue::Vec4([0.5, 0.25, 0., 1.])),
            ("Label=x = y", SocketValue::Str("x = y".into())),
            ("a=b=3", SocketValue::Float(3.)),
        ] {
            assert_eq!(set(setting)?, expected, "{setting}");
        }
        Ok(())
    }

    #[test]
    fn unusable_settings_say_what_to_do() {
        for (setting, reason) in [
            ("Leafloss=1", "this asset has `Leaf loss`, `Seed`"),
            ("Seed", "NAME=VALUE"),
            ("Seed=1.5", "expected a whole number"),
            ("Seed=16777217", "only up to 16777216"),
            ("Leaf loss=lots", "expected a number"),
            ("Leaf loss=inf", "expected a finite number"),
            ("Wet=maybe", "expected true or false"),
            ("Wind=1", "expected three numbers"),
            ("Parts=Q", "keep their exported value"),
            ("Driven=1", "a driver computes it from Seed"),
        ] {
            let error = set(setting).err().map(|e| format!("{e:#}"));
            assert!(
                error.as_ref().is_some_and(|e| e.contains(reason)),
                "{setting}: {error:?}"
            );
        }
    }
}
