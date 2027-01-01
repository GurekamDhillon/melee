//! Multi-prop Assemblies (reusable creations) and compact clipboard share codes.
//!
//! An [`Assembly`] is a named collection of [`PropInstance`]s (preserving internal `Parent::Prop`
//! hierarchies) that can be saved from a fighter's full loadout or a selected prop's subtree,
//! persisted in `<toybox>/assemblies.txt`, shared as a single-line `TOYBOX1|...|PROP1;...` code,
//! and spawned onto any of the 27 fighters.

use super::glb_import;
use super::model::{Behaviour, Parent, PropInstance, SocketId, MAX_PROPS_PER_FIGHTER};
use super::save;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const ASSEMBLIES_HEADER: &str = "ToyBoxAssemblies1";
const SHARE_PREFIX: &str = "TOYBOX1|";

#[derive(Clone, Debug, PartialEq)]
pub struct Assembly {
    pub name: String,
    pub props: Vec<PropInstance>,
    pub builtin: bool,
}

fn inst(
    id: u32,
    prop: &str,
    parent: Parent,
    pos: [f32; 3],
    rot: [f32; 3],
    scale: [f32; 3],
    tint: [u8; 4],
) -> PropInstance {
    PropInstance {
        id,
        prop: prop.to_string(),
        parent,
        position: pos,
        rotation_deg: rot,
        scale,
        tint,
        visible: true,
        behaviour: Behaviour::Rigid,
    }
    .clamped()
}

/// Curated built-in assemblies that demonstrate multi-prop stacking, Melee items, and primitive construction.
pub fn builtin_assemblies() -> Vec<Assembly> {
    let white = [255, 255, 255, 255];
    vec![
        Assembly {
            name: "Royal Monarch".into(),
            builtin: true,
            props: vec![
                inst(1, "crown", Parent::Socket(SocketId::Head), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.05, 1.05, 1.05], white),
                inst(2, "sunglasses", Parent::Socket(SocketId::Face), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], white),
                inst(3, "wings", Parent::Socket(SocketId::Chest), [0.0, 0.45, -1.45], [0.0, 0.0, 0.0], [0.72, 0.72, 0.72], [255, 238, 185, 255]),
                inst(4, "sword", Parent::Socket(SocketId::Weapon), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.95, 0.95, 0.95], white),
            ],
        },
        Assembly {
            name: "Dapper Duck".into(),
            builtin: true,
            props: vec![
                inst(1, "top_hat", Parent::Socket(SocketId::Head), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.05, 1.05, 1.05], white),
                inst(2, "rubber_duck", Parent::Prop(1), [0.0, 0.92, 0.0], [0.0, 12.0, 0.0], [0.72, 0.72, 0.72], white),
                inst(3, "monocle", Parent::Socket(SocketId::Face), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], white),
            ],
        },
        Assembly {
            name: "Melee Collector".into(),
            builtin: true,
            props: vec![
                inst(1, "melee_bunny_hood", Parent::Socket(SocketId::Head), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], white),
                inst(2, "melee_green_shell", Parent::Socket(SocketId::Chest), [0.0, 0.0, -0.35], [0.0, 0.0, 0.0], [0.80, 0.80, 0.80], white),
                inst(3, "melee_beam_sword", Parent::Socket(SocketId::Weapon), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.95, 0.95, 0.95], white),
                inst(4, "melee_super_star", Parent::Prop(1), [0.0, 1.05, 0.0], [0.0, 0.0, 0.0], [0.55, 0.55, 0.55], white).with_behaviour(Behaviour::Hover),
            ],
        },
        Assembly {
            name: "Cyber Halo".into(),
            builtin: true,
            props: vec![
                inst(1, "horns", Parent::Socket(SocketId::Head), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.1, 1.1, 1.1], [245, 72, 72, 255]),
                inst(2, "halo", Parent::Socket(SocketId::Head), [0.0, 0.35, 0.0], [8.0, 0.0, 0.0], [1.15, 1.15, 1.15], [72, 224, 255, 255]).with_behaviour(Behaviour::Hover),
                inst(3, "prim_torus", Parent::Prop(2), [0.0, 0.0, 0.0], [-22.0, 0.0, 18.0], [1.25, 1.25, 1.25], [255, 214, 72, 255]).with_behaviour(Behaviour::Spin),
            ],
        },
        Assembly {
            name: "Mech Visor".into(),
            builtin: true,
            props: vec![
                inst(1, "prim_cube", Parent::Socket(SocketId::Face), [0.0, 0.08, 0.30], [0.0, 0.0, 0.0], [1.15, 0.30, 0.32], [44, 48, 60, 255]),
                inst(2, "prim_cube", Parent::Prop(1), [0.0, 0.0, 0.12], [0.0, 0.0, 0.0], [0.92, 0.14, 0.12], [72, 224, 255, 255]),
                inst(3, "prim_cylinder", Parent::Socket(SocketId::Head), [0.0, 0.35, 0.0], [0.0, 0.0, 0.0], [0.22, 0.62, 0.72], [255, 214, 72, 255]),
                inst(4, "prim_cone", Parent::Prop(3), [0.46, 0.12, 0.0], [0.0, 0.0, -35.0], [0.24, 0.65, 0.24], [72, 224, 255, 255]),
                inst(5, "prim_cone", Parent::Prop(3), [-0.46, 0.12, 0.0], [0.0, 0.0, 35.0], [0.24, 0.65, 0.24], [72, 224, 255, 255]),
            ],
        },
        Assembly {
            name: "Skater Bandit".into(),
            builtin: true,
            props: vec![
                inst(1, "cowboy_hat", Parent::Socket(SocketId::Head), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.05, 1.05, 1.05], white),
                inst(2, "sunglasses", Parent::Socket(SocketId::Face), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], white),
                inst(3, "skateboard", Parent::Socket(SocketId::Chest), [0.0, 0.0, -0.15], [0.0, 0.0, 20.0], [1.05, 1.05, 1.05], white),
                inst(4, "melee_mr_saturn", Parent::Socket(SocketId::HandL), [0.0, 0.15, 0.0], [0.0, 0.0, 0.0], [0.95, 0.95, 0.95], white),
            ],
        },
    ]
}

/// Normalize a list of props into a self-contained assembly slice with contiguous IDs `1..=N`.
/// Any `Parent::Prop(pid)` whose target is missing from `source` is promoted to the root socket of that
/// prop's registry default so the resulting assembly is always self-contained.
pub fn normalize_props(source: &[PropInstance]) -> Vec<PropInstance> {
    let mut id_map: HashMap<u32, u32> = HashMap::new();
    let mut out = Vec::with_capacity(source.len().min(MAX_PROPS_PER_FIGHTER));
    for (i, p) in source.iter().take(MAX_PROPS_PER_FIGHTER).enumerate() {
        id_map.insert(p.id, (i + 1) as u32);
    }
    for (i, p) in source.iter().take(MAX_PROPS_PER_FIGHTER).enumerate() {
        let mut copy = p.clone().clamped();
        copy.id = (i + 1) as u32;
        if let Parent::Prop(pid) = copy.parent {
            copy.parent = match id_map.get(&pid) {
                Some(&mapped) if mapped != copy.id => Parent::Prop(mapped),
                _ => {
                    let fallback = glb_import::lookup_default_socket(&copy.prop).unwrap_or(SocketId::Head);
                    Parent::Socket(fallback)
                }
            };
        }
        out.push(copy);
    }
    out
}

/// Extract a single placed prop and all of its direct/transitive child props into a standalone assembly.
/// If the root prop was itself parented to another prop outside the subtree, it attaches to the nearest
/// ancestor socket so the saved subtree can spawn cleanly on any fighter.
pub fn extract_subtree(props: &[PropInstance], root_id: u32) -> Vec<PropInstance> {
    let Some(root_prop) = props.iter().find(|p| p.id == root_id) else {
        return Vec::new();
    };
    // Resolve the root's ultimate ancestor socket in case it was nested under another prop.
    let root_socket = resolve_ancestor_socket(props, root_prop.parent)
        .unwrap_or_else(|| glb_import::lookup_default_socket(&root_prop.prop).unwrap_or(SocketId::Head));

    let mut included: HashSet<u32> = HashSet::new();
    included.insert(root_id);
    loop {
        let mut added = false;
        for p in props {
            if !included.contains(&p.id) {
                if let Parent::Prop(pid) = p.parent {
                    if included.contains(&pid) {
                        included.insert(p.id);
                        added = true;
                    }
                }
            }
        }
        if !added {
            break;
        }
    }

    let mut subset: Vec<PropInstance> = props
        .iter()
        .filter(|p| included.contains(&p.id))
        .cloned()
        .collect();
    if let Some(r) = subset.iter_mut().find(|p| p.id == root_id) {
        r.parent = Parent::Socket(root_socket);
    }
    normalize_props(&subset)
}

fn resolve_ancestor_socket(props: &[PropInstance], mut parent: Parent) -> Option<SocketId> {
    for _ in 0..=props.len() {
        match parent {
            Parent::Socket(s) => return Some(s),
            Parent::Prop(pid) => {
                parent = props.iter().find(|p| p.id == pid)?.parent;
            }
        }
    }
    None
}

/// Spawn an [`Assembly`] onto `target`, remapping IDs to avoid collisions and preserving internal parenting.
/// Returns the index of the first newly spawned prop in `target`.
pub fn spawn_assembly(target: &mut Vec<PropInstance>, assembly: &Assembly) -> Result<usize, String> {
    if assembly.props.is_empty() {
        return Err("Assembly is empty".into());
    }
    let room = MAX_PROPS_PER_FIGHTER.saturating_sub(target.len());
    if room == 0 {
        return Err(format!("Prop limit reached ({MAX_PROPS_PER_FIGHTER})"));
    }
    let take_n = assembly.props.len().min(room);
    let mut next_id = target.iter().map(|p| p.id).max().unwrap_or(0).saturating_add(1);
    let mut remap: HashMap<u32, u32> = HashMap::with_capacity(take_n);
    for p in &assembly.props[..take_n] {
        remap.insert(p.id, next_id);
        next_id = next_id.saturating_add(1);
    }
    let first_idx = target.len();
    for p in &assembly.props[..take_n] {
        let mut copy = p.clone().clamped();
        copy.id = remap[&p.id];
        if let Parent::Prop(old_pid) = copy.parent {
            copy.parent = match remap.get(&old_pid) {
                Some(&new_pid) if new_pid != copy.id => Parent::Prop(new_pid),
                _ => {
                    let fallback = glb_import::lookup_default_socket(&copy.prop).unwrap_or(SocketId::Head);
                    Parent::Socket(fallback)
                }
            };
        }
        target.push(copy);
    }
    Ok(first_idx)
}

fn sanitize_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|&c| !matches!(c, '|' | '\t' | '\r' | '\n'))
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        "Custom Set".into()
    } else {
        trimmed.chars().take(32).collect()
    }
}

/// Encode a creation as a single-line clipboard share code (`TOYBOX1|<name>|PROP1;...`).
pub fn encode_share_code(name: &str, props: &[PropInstance]) -> String {
    let norm = normalize_props(props);
    let safe_name = sanitize_name(name);
    format!("{SHARE_PREFIX}{safe_name}|{}", save::encode_recipe(&norm))
}

/// Decode a clipboard share code (`TOYBOX1|<name>|PROP1;...` or bare `PROP1;...`).
pub fn decode_share_code(raw: &str) -> Result<(String, Vec<PropInstance>), String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return Err("Clipboard is empty".into());
    }
    let (name, recipe_str) = if let Some(rest) = trimmed.strip_prefix(SHARE_PREFIX) {
        let Some((n, r)) = rest.split_once('|') else {
            return Err("Invalid TOYBOX1 share code".into());
        };
        (sanitize_name(n), r.trim())
    } else if trimmed.starts_with("PROP1;") || trimmed == "PROP1" {
        ("Shared Set".into(), trimmed)
    } else {
        return Err("Clipboard has no Toy Box code".into());
    };
    let decoded = save::decode_recipe(recipe_str).ok_or_else(|| "Malformed prop recipe".to_string())?;
    let valid: Vec<PropInstance> = decoded
        .into_iter()
        .filter(|p| glb_import::exists_any(&p.prop))
        .collect();
    if valid.is_empty() {
        return Err("Code contains no known props".into());
    }
    Ok((name, normalize_props(&valid)))
}

/// Serialize user-saved assemblies to `assemblies.txt` text.
pub fn serialize_assemblies(assemblies: &[Assembly]) -> String {
    let mut out = format!("{ASSEMBLIES_HEADER}\n");
    for a in assemblies {
        if a.builtin || a.props.is_empty() {
            continue;
        }
        let name = sanitize_name(&a.name);
        let norm = normalize_props(&a.props);
        out.push_str(&format!("{name}\t{}\n", save::encode_recipe(&norm)));
    }
    out
}

/// Parse user-saved assemblies from `assemblies.txt`.
pub fn parse_assemblies(text: &str) -> Result<Vec<Assembly>, String> {
    let mut lines = text.lines();
    let Some(first) = lines.next() else { return Ok(Vec::new()) };
    if first.trim() != ASSEMBLIES_HEADER {
        return Err("Unrecognized Toy Box assemblies file".into());
    }
    let mut out = Vec::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let Some((name, recipe)) = line.split_once('\t') else { continue };
        let Some(props) = save::decode_recipe(recipe) else { continue };
        let valid: Vec<PropInstance> = props
            .into_iter()
            .filter(|p| glb_import::exists_any(&p.prop))
            .collect();
        if !valid.is_empty() {
            out.push(Assembly {
                name: sanitize_name(name),
                props: normalize_props(&valid),
                builtin: false,
            });
        }
    }
    Ok(out)
}

pub fn read_assemblies_file(path: &Path) -> Result<Vec<Assembly>, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => parse_assemblies(&s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn write_assemblies_file(path: &Path, assemblies: &[Assembly]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serialize_assemblies(assemblies);
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).or_else(|_| std::fs::write(path, text.as_bytes())).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_reference_valid_registry_props() {
        let list = builtin_assemblies();
        assert!(list.len() >= 6);
        for a in &list {
            assert!(!a.props.is_empty(), "empty builtin {}", a.name);
            for p in &a.props {
                assert!(glb_import::exists_any(&p.prop), "unknown prop {} in {}", p.prop, a.name);
            }
        }
    }

    #[test]
    fn subtree_extract_spawn_and_share_code_round_trip() {
        let p1 = PropInstance::new(10, "top_hat", SocketId::Head);
        let mut p2 = PropInstance::new(20, "rubber_duck", SocketId::Head);
        p2.parent = Parent::Prop(10);
        p2.position = [0.0, 0.9, 0.0];
        let p3 = PropInstance::new(30, "skateboard", SocketId::Chest);
        let all = vec![p1, p2, p3];

        // Extract only the top_hat + child rubber_duck subtree (ignoring skateboard).
        let sub = extract_subtree(&all, 10);
        assert_eq!(sub.len(), 2);
        assert_eq!(sub[0].id, 1);
        assert_eq!(sub[0].parent, Parent::Socket(SocketId::Head));
        assert_eq!(sub[1].id, 2);
        assert_eq!(sub[1].parent, Parent::Prop(1));

        // Share code round-trip.
        let code = encode_share_code("Duck Stack", &sub);
        assert!(code.starts_with("TOYBOX1|Duck Stack|PROP1;"));
        let (name, decoded) = decode_share_code(&code).unwrap();
        assert_eq!(name, "Duck Stack");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[1].parent, Parent::Prop(1));

        // Spawning onto a fighter who already has prop #7 remaps IDs to 8 and 9 preserving parent link.
        let mut fighter = vec![PropInstance::new(7, "sunglasses", SocketId::Face)];
        let asm = Assembly { name, props: decoded, builtin: false };
        let first = spawn_assembly(&mut fighter, &asm).unwrap();
        assert_eq!(first, 1);
        assert_eq!(fighter.len(), 3);
        assert_eq!(fighter[1].id, 8);
        assert_eq!(fighter[2].id, 9);
        assert_eq!(fighter[2].parent, Parent::Prop(8));

        // File serialization skips builtins and keeps custom sets.
        let mut saved_set = vec![asm];
        saved_set.extend(builtin_assemblies());
        let txt = serialize_assemblies(&saved_set);
        let parsed = parse_assemblies(&txt).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Duck Stack");
        assert_eq!(parsed[0].props.len(), 2);
    }
}
