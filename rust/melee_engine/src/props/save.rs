//! Persistence and compact recipe encoding for fighter prop loadouts.
//!
//! Stored separately from `falco-mixes.txt` in `<toybox>/props.txt` so existing Toy Box saves remain untouched.
//! Also provides a single-line shareable recipe format (`PROP1;...`) for future assemblies and online sync.

use super::model::{Behaviour, Parent, PropInstance, SocketId, MAX_PROPS_PER_FIGHTER};
use super::profile;
use std::collections::BTreeMap;
use std::path::Path;

const FILE_HEADER: &str = "ToyBoxProps1";

/// Encode a single fighter's prop list into a compact, deterministic recipe string.
pub fn encode_recipe(props: &[PropInstance]) -> String {
    let mut parts = Vec::with_capacity(props.len() + 1);
    parts.push("PROP1".to_string());
    for p in props.iter().take(MAX_PROPS_PER_FIGHTER) {
        let parent = match p.parent {
            Parent::Socket(s) => format!("s:{}", s.key()),
            Parent::Prop(pid) => format!("p:{pid}"),
        };
        let vis = if p.visible { 1 } else { 0 };
        let beh = if p.behaviour == Behaviour::Rigid {
            String::new()
        } else {
            format!("|{}", p.behaviour.key())
        };
        parts.push(format!(
            "{}|{}|{}|{:.3},{:.3},{:.3}|{:.2},{:.2},{:.2}|{:.3},{:.3},{:.3}|{:02x}{:02x}{:02x}{:02x}|{}{}",
            p.id,
            p.prop,
            parent,
            p.position[0], p.position[1], p.position[2],
            p.rotation_deg[0], p.rotation_deg[1], p.rotation_deg[2],
            p.scale[0], p.scale[1], p.scale[2],
            p.tint[0], p.tint[1], p.tint[2], p.tint[3],
            vis,
            beh,
        ));
    }
    parts.join(";")
}

/// Decode a `PROP1;...` recipe string back into clamped [`PropInstance`]s.
pub fn decode_recipe(text: &str) -> Option<Vec<PropInstance>> {
    let mut parts = text.split(';');
    if parts.next()? != "PROP1" {
        return None;
    }
    let mut out = Vec::new();
    for entry in parts {
        if entry.is_empty() {
            continue;
        }
        if out.len() >= MAX_PROPS_PER_FIGHTER {
            break;
        }
        let cols: Vec<&str> = entry.split('|').collect();
        if cols.len() != 8 && cols.len() != 9 {
            return None;
        }
        let id: u32 = cols[0].parse().ok()?;
        let prop = cols[1].to_string();
        let parent = if let Some(sk) = cols[2].strip_prefix("s:") {
            Parent::Socket(SocketId::from_key(sk)?)
        } else if let Some(pk) = cols[2].strip_prefix("p:") {
            Parent::Prop(pk.parse().ok()?)
        } else {
            return None;
        };
        let position = parse3(cols[3])?;
        let rotation_deg = parse3(cols[4])?;
        let scale = parse3(cols[5])?;
        let tint = parse_rgba(cols[6])?;
        let visible = cols[7] != "0";
        let behaviour = cols
            .get(8)
            .and_then(|k| Behaviour::from_key(k))
            .unwrap_or(Behaviour::Rigid);
        out.push(
            PropInstance {
                id,
                prop,
                parent,
                position,
                rotation_deg,
                scale,
                tint,
                visible,
                behaviour,
            }
            .clamped(),
        );
    }
    Some(out)
}

fn parse3(s: &str) -> Option<[f32; 3]> {
    let mut it = s.split(',');
    let out = [it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?];
    it.next().is_none().then_some(out)
}

fn parse_rgba(hex: &str) -> Option<[u8; 4]> {
    if hex.len() != 8 {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
        u8::from_str_radix(&hex[6..8], 16).ok()?,
    ])
}

/// Serialize all fighters' prop loadouts (keyed by internal `fk`) to file text.
pub fn serialize_store(loadouts: &BTreeMap<usize, Vec<PropInstance>>) -> String {
    let mut out = format!("{FILE_HEADER}\n");
    for (&fk, props) in loadouts {
        if props.is_empty() {
            continue;
        }
        let Some(prof) = profile::by_fk(fk) else { continue };
        out.push_str(&format!("{}\t{}\n", prof.pl, encode_recipe(props)));
    }
    out
}

/// Parse a `props.txt` file into a map of `fk -> Vec<PropInstance>`.
pub fn parse_store(text: &str) -> Result<BTreeMap<usize, Vec<PropInstance>>, String> {
    let mut lines = text.lines();
    let Some(first) = lines.next() else { return Ok(BTreeMap::new()) };
    if first.trim() != FILE_HEADER {
        return Err("Unrecognized Toy Box props save".into());
    }
    let mut map = BTreeMap::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let Some((pl, recipe)) = line.split_once('\t') else { continue };
        let Some(prof) = profile::by_pl(pl) else { continue };
        if let Some(props) = decode_recipe(recipe) {
            if !props.is_empty() {
                map.insert(prof.fk, props);
            }
        }
    }
    Ok(map)
}

pub fn read_file(path: &Path) -> Result<BTreeMap<usize, Vec<PropInstance>>, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => parse_store(&s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn write_file(path: &Path, loadouts: &BTreeMap<usize, Vec<PropInstance>>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serialize_store(loadouts);
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).or_else(|_| std::fs::write(path, text.as_bytes())).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipe_and_store_round_trip() {
        let mut p1 = PropInstance::new(1, "traffic_cone", SocketId::Head);
        p1.position = [0.25, -0.5, 0.125];
        p1.rotation_deg = [10.0, -45.0, 5.0];
        p1.scale = [1.2, 0.8, 1.2];
        p1.tint = [255, 180, 90, 255];

        let mut p2 = PropInstance::new(2, "prim_torus", SocketId::Head);
        p2.parent = Parent::Prop(1);
        p2.position = [0.0, 1.25, 0.0];
        p2.visible = false;
        p2.behaviour = Behaviour::Orbit;

        let encoded = encode_recipe(&[p1.clone(), p2.clone()]);
        let decoded = decode_recipe(&encoded).unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].id, 1);
        assert_eq!(decoded[0].prop, "traffic_cone");
        assert_eq!(decoded[0].parent, Parent::Socket(SocketId::Head));
        assert_eq!(decoded[0].tint, [255, 180, 90, 255]);
        assert_eq!(decoded[0].behaviour, Behaviour::Rigid);
        assert_eq!(decoded[1].parent, Parent::Prop(1));
        assert!(!decoded[1].visible);
        assert_eq!(decoded[1].behaviour, Behaviour::Orbit);

        let mut store = BTreeMap::new();
        store.insert(22, vec![p1, p2]);
        let txt = serialize_store(&store);
        let parsed = parse_store(&txt).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[&22].len(), 2);
    }
}
