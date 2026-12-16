//! Fold constant string subgraphs before entering the numeric field interpreter.
//! Driver and field dependent values must never fall back to a socket default.

use super::{
    GeoInstr, GeoTreeIr, GraphNodeIr, SocketValue, find_geo_node, has_incoming_link, sockets,
};

type Result<T> = std::result::Result<T, String>;

// Bound both deep graphs and exponential expansion through repeated joins.
const MAX_BYTES: usize = 1 << 20;
struct Folder<'a> {
    tree: &'a GeoTreeIr,
    remaining: usize,
}

impl<'a> Folder<'a> {
    fn new(tree: &'a GeoTreeIr) -> Self {
        Self {
            tree,
            remaining: MAX_BYTES,
        }
    }

    fn literal<'n>(&self, node: &'n GraphNodeIr, id: &str) -> Result<Option<&'n SocketValue>> {
        let Some(socket) = sockets::input(node, id) else {
            return Ok(None);
        };
        if has_incoming_link(self.tree, &node.name, &socket.identifier) {
            return Err(format!("{} requires constant {id}", node.name));
        }
        Ok(socket.default_value.as_ref())
    }

    fn input(&mut self, node: &GraphNodeIr, id: &str, depth: usize) -> Result<String> {
        let Some(socket) = sockets::input(node, id) else {
            return Ok(String::new());
        };
        if let Some(link) = self
            .tree
            .links
            .iter()
            .find(|l| l.to_node == node.name && l.to_socket == socket.identifier)
        {
            self.output(&link.from_node, &link.from_socket, depth + 1)
        } else {
            Ok(socket
                .default_value
                .as_ref()
                .and_then(SocketValue::as_str)
                .unwrap_or_default()
                .into())
        }
    }

    fn output(&mut self, name: &str, port: &str, depth: usize) -> Result<String> {
        if depth > 128 || self.remaining == 0 {
            return Err("cyclic or oversized constant string graph".into());
        }
        let n = find_geo_node(self.tree, name)
            .ok_or_else(|| format!("missing string source {name}"))?;
        let text = match n.bl_idname.as_str() {
            "FunctionNodeInputString" => super::node_prop_str(n, "string", "").to_owned(),
            "FunctionNodeInputSpecialCharacters" => match port {
                "Line Break" => "\n".into(),
                "Tab" => "\t".into(),
                _ => return Err(format!("invalid special character {port}")),
            },
            "NodeReroute" => self.input(n, "Input", depth)?,
            "FunctionNodeReverseString" => self.input(n, "String", depth)?.chars().rev().collect(),
            "FunctionNodeSliceString" => {
                let s = self.input(n, "String", depth)?;
                let start = self.literal(n, "Position")?.map_or(0, SocketValue::as_i32);
                let length = self.literal(n, "Length")?.map_or(10, SocketValue::as_i32);
                let end = start.saturating_add(length).max(0);
                s.chars()
                    .skip(start.max(0) as usize)
                    .take((end - start.max(0)).max(0) as usize)
                    .collect()
            }
            "FunctionNodeSetStringCase" => {
                let s = self.input(n, "String", depth)?;
                match self.menu(n, "Case", "UPPERCASE")?.as_str() {
                    "UPPERCASE" => s.to_uppercase(),
                    "LOWERCASE" => s.to_lowercase(),
                    mode => return Err(format!("unsupported case {mode}")),
                }
            }
            "FunctionNodeTrimString" => {
                let s = self.input(n, "String", depth)?;
                let mut chars = self.input(n, "Characters", depth)?;
                let enabled = |id| {
                    self.literal(n, id)
                        .map(|v| v.is_none_or(SocketValue::as_bool))
                };
                if enabled("Whitespace")? {
                    chars.push_str(" \t\n\r");
                }
                let trim = |c| chars.contains(c);
                let s = if enabled("Start")? {
                    s.trim_start_matches(trim)
                } else {
                    &s
                };
                if enabled("End")? {
                    s.trim_end_matches(trim).into()
                } else {
                    s.into()
                }
            }
            "FunctionNodeReplaceString" => {
                let s = self.input(n, "String", depth)?;
                let find = self.input(n, "Find", depth)?;
                let replacement = self.input(n, "Replace", depth)?;
                if find.is_empty() {
                    s
                } else {
                    let growth = replacement.len().saturating_sub(find.len());
                    if s.matches(&find).count().saturating_mul(growth) > self.remaining {
                        return Err("constant string replacement too large".into());
                    }
                    s.replace(&find, &replacement)
                }
            }
            "GeometryNodeStringJoin" => self.join(n, depth)?,
            other => {
                return Err(format!(
                    "linked string requires a constant expression, found {other}"
                ));
            }
        };
        self.remaining = self
            .remaining
            .checked_sub(text.len() + 1)
            .ok_or("constant string graph too large")?;
        Ok(text)
    }

    fn join(&mut self, n: &GraphNodeIr, depth: usize) -> Result<String> {
        let name = &n.name;

        let delim = self.input(n, "Delimiter", depth)?;
        let mut links: Vec<_> = self
            .tree
            .links
            .iter()
            .filter(|l| &l.to_node == name && l.to_socket == "Strings")
            .collect();
        links.sort_by_key(|l| l.multi_input_sort_id);
        let mut joined = String::new();
        for (i, l) in links.into_iter().enumerate() {
            let item = self.output(&l.from_node, &l.from_socket, depth + 1)?;
            if i > 0 {
                joined.push_str(&delim);
            }
            joined.push_str(&item);
            if joined.len() > self.remaining {
                return Err("constant string join too large".into());
            }
        }
        Ok(joined)
    }

    fn menu(&self, node: &GraphNodeIr, id: &str, default: &str) -> Result<String> {
        Ok(self
            .literal(node, id)?
            .and_then(SocketValue::as_str)
            .unwrap_or(default)
            .to_ascii_uppercase()
            .replace(' ', "_"))
    }
}

pub(super) fn input(tree: &GeoTreeIr, node: &GraphNodeIr, id: &str) -> Result<String> {
    Folder::new(tree).input(node, id, 0)
}

pub(super) fn query(tree: &GeoTreeIr, n: &GraphNodeIr, port: &str) -> Result<Option<GeoInstr>> {
    let mut folder = Folder::new(tree);
    let result = match n.bl_idname.as_str() {
        "FunctionNodeStringLength" => {
            GeoInstr::ConstInt(folder.input(n, "String", 0)?.chars().count() as i32)
        }
        "FunctionNodeMatchString" => {
            let text = folder.input(n, "String", 0)?;
            let key = folder.input(n, "Key", 0)?;
            GeoInstr::ConstBool(match folder.menu(n, "Operation", "STARTS_WITH")?.as_str() {
                "STARTS_WITH" => text.starts_with(&key),
                "ENDS_WITH" => text.ends_with(&key),
                "CONTAINS" => text.contains(&key),
                mode => return Err(format!("unsupported match operation {mode}")),
            })
        }
        "FunctionNodeFindInString" => {
            let text = folder.input(n, "String", 0)?;
            let key = folder.input(n, "Search", 0)?;
            let value = if key.is_empty() || text.is_empty() {
                0
            } else if port == "Count" {
                text.matches(&key).count()
            } else {
                let pos = match folder.menu(n, "Mode", "FROM_START")?.as_str() {
                    "FROM_START" => text.find(&key),
                    "FROM_END" => text.rfind(&key),
                    mode => return Err(format!("unsupported search mode {mode}")),
                };
                text[..pos.unwrap_or(text.len())].chars().count()
            };
            GeoInstr::ConstInt(value as i32)
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}
