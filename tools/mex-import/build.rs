//! Two tables generated from this checkout's sources (never from disc data):
//!   aliases.rs: melee_types typedef aliases (`pub type Vec3 = Vec;`, `pub type Vec2Ptr = *mut
//!     Vec2;`), so a field typed `Vec3` resolves to the record GC_RECORDS names `Vec`.
//!   returns.rs: vanilla functions declared `T *name(` in the decomp headers (src/**/*.h), keyed
//!     by their GC address from config/GALE01/symbols.txt: a `bl` to one leaves r3 = T*; and
//!     NAMES, every symbols.txt function by address (bridge logs).
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// Scalar pointees typed in the native layouts (see remap.rs `SCALAR_POINTEES`, which must list the same names).
const SCALAR_POINTEES: [&str; 6] = ["u8", "i8", "s8", "c_char", "u32", "i32"];
/// Marks a pointer-table field's type (a ptr_table / ptr_table_arrays decode) for intern(): `Kind::PtrTo("T*")`.
const TABLE: &str = "@table ";

fn main() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let od = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(od.join("aliases.rs"), aliases(&here.join("../../rust/melee_types/src/gen.rs"))).unwrap();
    std::fs::write(od.join("returns.rs"), returns(&here.join("../.."))).unwrap();
    std::fs::write(od.join("native.rs"), native(&here.join("../../rust/melee_types/src/gen.rs"))).unwrap();
}

/// native.rs: for every melee_types record, each field's GameCube offset next to its NATIVE
/// offset (`offset_of!`) and a descriptor of its native type (GC/native sizes from
/// `GcDecode::GC_BYTES` / `size_of`, and whether it is a scalar, a pointer, a nested record or an
/// array). Read from the generated `GcDecode` impls (`v.f = <T as GcDecode>::gc_decode(d, at +
/// 0xOFF);`), which name the native field and type for each GC offset. A union contributes its
/// first decoded member. This is what `remap` rewrites guest field accesses with.
fn native(gen: &Path) -> String {
    let src = std::fs::read_to_string(gen).expect("melee_types/src/gen.rs");
    let mut gc_name: HashMap<String, String> = HashMap::new();
    let mut recs: Vec<(String, Vec<(String, String, u32)>)> = vec![];
    let mut cur: Option<usize> = None;
    let mut layout_for: Option<String> = None;
    for l in src.lines() {
        if let Some(r) = l.strip_prefix("impl GcDecode for ") {
            let id = r.trim_end_matches(" {").trim();
            cur = if ident(id) { recs.push((id.to_string(), vec![])); Some(recs.len() - 1) } else { None };
            continue;
        }
        // a record whose GcDecode is hand-written (melee_types/src/decode.rs: HSD_Joint, HSD_RObjDesc, HSD_PObjDesc,
        // FtPartsDesc, HSD_CObjDesc) decodes its plain fields in gen.rs's `impl X { fn gc_decode_fields }`: those
        // fields, the tag-selected union left out. Without them `*mut HSD_Joint` had no pointee record and every
        // guest load of one faulted (UnkStageDat_x8_t.joint in grDatFiles_801C6330).
        if let Some(r) = l.strip_prefix("impl ").and_then(|r| r.split_once(" { #[allow(unused_variables")) {
            let id = r.0.trim();
            cur = if ident(id) && !recs.iter().any(|x| x.0 == id) { recs.push((id.to_string(), vec![])); Some(recs.len() - 1) } else { None };
            continue;
        }
        if let Some(r) = l.strip_prefix("impl GcLayout for ") {
            layout_for = Some(r.trim_end_matches(" {").trim().to_string());
            continue;
        }
        if let (Some(id), Some(r)) = (&layout_for, l.trim().strip_prefix("const GC_NAME: &'static str = \"")) {
            gc_name.insert(id.clone(), r.trim_end_matches("\";").to_string());
            layout_for = None;
            continue;
        }
        if l.starts_with('}') {
            cur = None;
        }
        let Some(ci) = cur else { continue };
        // A union with a pointer member decodes it only when the word is relocated; the rewrite
        // uses the pointer-free member (`else { v.f = ... }`), as an unrelocated decode does.
        if l.trim_start().starts_with("if d.is_reloc(") {
            continue;
        }
        let Some(vi) = l.find("v.") else { continue };
        let rest = &l[vi + 2..];
        // an untyped pointer decode (`v.f = d.ptr::<c_void>(at + 0xN) as *mut T;`: Fighter_804D653C_t.unk, the colour
        // animation script; HSD_PObj.vertex): the field, typed by its cast. Without it the field was missing from the
        // layout, a guest load there read the padding's zero (retail lb_800144C8 started every overlay with a null
        // script under the DOL referee) and a store faulted.
        if let Some((field, r)) = rest.split_once(" = d.ptr::<") {
            let Some((_, r)) = r.split_once(">(at + 0x") else { continue };
            let Some((off, r)) = r.split_once(") as ") else { continue };
            let (Ok(off), ty) = (u32::from_str_radix(off, 16), r.trim_end_matches(';').trim()) else { continue };
            let fields = &mut recs[ci].1;
            if !fields.iter().any(|f| f.0 == field) && ty.starts_with('*') {
                fields.push((field.to_string(), ty.to_string(), off));
            }
            continue;
        }
        // a counted pointer decode (`{ let n = ..; v.f = d.ptr_array::<T>(at + 0xN, n) as *mut T; }`: UnkStageDat's
        // unk0..unk28 tables, HSD_Spline.cv, _HSD_TexAnim.imagetbl, ...; 27 fields): the field, typed by its cast.
        // Without it the field was missing from the layout and a guest load there read the padding's zero: retail
        // grDatFiles_801C6330 read map_head's unk8 table as NULL and faulted at +0x9C (Slippi code 19 under
        // grLast_8021AAB0, Pokemon Stadium's stageGObj3/4_GObjProc through Ground_UpdateMapColl).
        if let Some((field, r)) = rest.split_once(" = d.ptr_array::<") {
            let Some((_, r)) = r.split_once(">(at + 0x") else { continue };
            let Some((off, r)) = r.split_once(", n) as ") else { continue };
            let (Ok(off), ty) = (u32::from_str_radix(off, 16), r.trim().trim_end_matches('}').trim().trim_end_matches(';').trim()) else { continue };
            let fields = &mut recs[ci].1;
            if !fields.iter().any(|f| f.0 == field) && ty.starts_with('*') {
                fields.push((field.to_string(), ty.to_string(), off));
            }
            continue;
        }
        // a pointer table (`v.f = d.ptr_table::<T>(at + 0xN) as *mut *mut T;`, `d.ptr_table_arrays::<T>`: the
        // null-terminated native table of T* the decoder builds; UnkStageDat_x8_t.anims / matanims / shapeanims / x18,
        // DynamicModelDesc's anim tables, SceneDesc.models / lights, ftData.x1C; 12 fields): the field, typed
        // `*mut *mut T`, which intern() makes `Kind::PtrTo("T*")`. Without it the field was missing from the layout and a
        // guest load there read the padding's zero: retail grAnime_801C7C1C / 801C8138 read UnkStageDat_x8_t[map].anims
        // as NULL while the native table was set, so retail added no animation (the stage inits, code 19's backdrop).
        // remap maps such a field only for a host that opts in (Layouts::ptr_tables); for the others it stays padding.
        for form in [" = d.ptr_table::<", " = d.ptr_table_arrays::<"] {
            let Some((field, r)) = rest.split_once(form) else { continue };
            let Some((elem, r)) = r.split_once(">(at + 0x") else { continue };
            let Some((off, r)) = r.split_once(") as ") else { continue };
            let (Ok(off), ty) = (u32::from_str_radix(off, 16), r.trim_end_matches(';').trim()) else { continue };
            let fields = &mut recs[ci].1;
            if ty == format!("*mut *mut {elem}") && !fields.iter().any(|f| f.0 == field) {
                fields.push((field.to_string(), format!("{TABLE}{ty}"), off));
            }
        }
        let Some((field, rest)) = rest.split_once(" = <") else { continue };
        let Some((ty, rest)) = rest.split_once(" as GcDecode>::gc_decode(d, at + 0x") else { continue };
        let Some(off) = rest.split(')').next().and_then(|h| u32::from_str_radix(h, 16).ok()) else { continue };
        let fields = &mut recs[ci].1;
        if !fields.iter().any(|f| f.0 == field) {
            fields.push((field.to_string(), ty.to_string(), off));
        }
    }
    // A code-pointer field typed inline (`pub x10: Option<unsafe extern "C" fn(*mut Item_GObj)>`, itLinkHookshot_ItemVars
    // and itSamusGrapple_ItemVars' state callback) has no GcDecode line, so it was missing from the native layout and a
    // guest load or store there fell on the word mapping (retail stored a code address, Rust a native fn pointer:
    // every itLinkhookshot / itSamusgrapple Phys check mismatched). Its GcField entry gives the GC offset; it maps as a
    // pointer (Kind::Ptr, fn_guest / fn_native) like the typedef'd callbacks.
    {
        let mut fnf: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
        let mut cur_s: Option<String> = None;
        let mut lay: Option<String> = None;
        for l in src.lines() {
            if let Some(r) = l.strip_prefix("pub struct ") {
                cur_s = Some(r.trim_end_matches(" {").trim().to_string());
                continue;
            }
            if l.starts_with('}') {
                cur_s = None;
            }
            if let Some(sn) = &cur_s {
                if let Some((f, t)) = l.trim().strip_prefix("pub ").and_then(|r| r.split_once(": ")) {
                    if t.starts_with("Option<unsafe extern \"C\" fn(") {
                        fnf.entry(sn.clone()).or_default().insert(f.trim().to_string());
                    }
                }
            }
            if let Some(r) = l.strip_prefix("impl GcLayout for ") {
                lay = Some(r.trim_end_matches(" {").trim().to_string());
                continue;
            }
            let (Some(id), Some(r)) = (&lay, l.trim().strip_prefix("GcField::new(\"")) else { continue };
            let Some((f, r)) = r.split_once("\", 0x") else { continue };
            let Some(off) = r.split(',').next().and_then(|h| u32::from_str_radix(h, 16).ok()) else { continue };
            if !fnf.get(id).is_some_and(|s| s.contains(f)) {
                continue;
            }
            if let Some(rec) = recs.iter_mut().find(|r| r.0 == *id) {
                if !rec.1.iter().any(|x| x.0 == f) {
                    rec.1.push((f.to_string(), "HSD_GObjEvent".to_string(), off));
                }
            }
        }
    }
    // A union's other members follow its decoded one, at GC offset 0 (`remap::Layouts::locate` takes the first that
    // covers an offset, so the default is unchanged; `locate_at` picks another by its record name when the host or
    // a tag names one: Ground.u by stage, ECBSource.x4 by its kind).
    {
        let mut members: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut cur_u: Option<String> = None;
        for l in src.lines() {
            if let Some(r) = l.strip_prefix("pub union ") {
                cur_u = Some(r.trim_end_matches(" {").trim().to_string());
                continue;
            }
            if l.starts_with('}') {
                cur_u = None;
                continue;
            }
            let Some(u) = &cur_u else { continue };
            if let Some((f, t)) = l.trim().strip_prefix("pub ").and_then(|r| r.trim_end_matches(',').split_once(": ")) {
                members.entry(u.clone()).or_default().push((f.trim().to_string(), t.trim().to_string()));
            }
        }
        for (id, fields) in recs.iter_mut() {
            let (Some(ms), Some(first)) = (members.get(id.as_str()), fields.first().cloned()) else { continue };
            if fields.len() != 1 || first.2 != 0 {
                continue;
            }
            for (f, t) in ms {
                if *f != first.0 {
                    fields.push((f.clone(), t.clone(), 0));
                }
            }
        }
    }
    let names: std::collections::HashSet<String> = recs.iter().map(|r| r.0.clone()).collect();
    // `pub type Mtx = [[f32; 4]; 3];`: a field typed by an alias is classified by what the alias
    // names (else an array alias would read as one big scalar and be byte-reversed whole).
    let mut alias: HashMap<String, String> = HashMap::new();
    for l in src.lines() {
        if let Some((n, t)) = l.strip_prefix("pub type ").and_then(|r| r.trim_end_matches(';').split_once(" = ")) {
            alias.insert(n.trim().to_string(), t.trim().to_string());
        }
    }
    let mut tys: Vec<String> = vec![];
    let mut ty_ix: HashMap<String, usize> = HashMap::new();
    fn intern(t: &str, tys: &mut Vec<String>, ix: &mut HashMap<String, usize>, names: &std::collections::HashSet<String>, gcn: &HashMap<String, String>, al: &HashMap<String, String>, out: &mut String) -> usize {
        if let Some(&i) = ix.get(t) {
            return i;
        }
        let key = t;
        let (table, t) = match t.strip_prefix(TABLE) {
            Some(r) => (true, r),
            None => (false, t),
        };
        let mut rt = t;
        for _ in 0..8 {
            match al.get(rt) {
                Some(n) if !names.contains(rt) => rt = n,
                _ => break,
            }
        }
        let t_decl = t;
        let t = rt;
        // a pointer to a type alias points to the record it names (`*mut Fighter_GObj` is an HSD_GObj*: untyped, a
        // guest load of fp->x1A5C faulted unless that gobj was already registered, Akaneia's Diddy 232612)
        let pointee = t.strip_prefix("*mut ").or_else(|| t.strip_prefix("*const ")).map(|mut p| {
            for _ in 0..8 {
                match al.get(p) {
                    Some(n) if !names.contains(p) => p = n.as_str(),
                    _ => break,
                }
            }
            p
        });
        // a pointer table (a ptr_table decode above, its type marked TABLE): `Kind::PtrTo("T*")`. Other `*mut *mut T`
        // fields (counted arrays of pointers) stay Kind::Ptr
        let table_of = table.then(|| pointee.and_then(|p| p.strip_prefix("*mut ")).filter(|p| names.contains(*p))).flatten();
        let kind = if let Some(p) = table_of {
            format!("Kind::PtrTo({:?})", format!("{}*", gcn.get(p).cloned().unwrap_or_else(|| p.to_string())))
        } else if let Some(p) = pointee.filter(|p| names.contains(*p)) {
            format!("Kind::PtrTo({:?})", gcn.get(p).cloned().unwrap_or_else(|| p.to_string()))
        } else if let Some(p) = pointee.filter(|p| SCALAR_POINTEES.contains(p)) {
            // a byte / word pointer (u8* anim_loops, i8* FigaTree.nodes, u32* CommandInfo.x8.ptr): typed by its scalar,
            // so a host can tell it from a pointer table (T**) that has no layout either (remap SCALAR_POINTEES)
            format!("Kind::PtrTo({p:?})")
        } else if t.starts_with('*') || t.starts_with("Option<") {
            "Kind::Ptr".to_string()
        } else if t == "bool" {
            "Kind::Bool".to_string()
        } else if let Some(inner) = t.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            let (e, n) = inner.rsplit_once("; ").unwrap();
            let ei = intern(e.trim(), tys, ix, names, gcn, al, out);
            format!("Kind::Arr(&T{ei}, {n})")
        } else if names.contains(t) {
            format!("Kind::Rec({:?})", gcn.get(t).cloned().unwrap_or_else(|| t.to_string()))
        } else {
            "Kind::Scalar".to_string()
        };
        let i = tys.len();
        tys.push(key.to_string());
        ix.insert(key.to_string(), i);
        writeln!(out, "static T{i}: Ty = Ty {{ gc: <{t_decl} as GcDecode>::GC_BYTES, nat: size_of::<{t_decl}>(), kind: {kind} }};").unwrap();
        i
    }
    let mut o = String::from("#[allow(unused_imports)] use melee_types::*;
#[allow(unused_imports)] use core::ffi::c_void;
use melee_core::gcdecode::GcDecode;
use core::mem::{offset_of, size_of};
");
    let mut table = String::from("pub static NATIVE: &[(&str, usize, &[NField])] = &[
");
    for (id, fields) in &recs {
        let mut fl = String::new();
        for (f, t, off) in fields {
            let ti = intern(t, &mut tys, &mut ty_ix, &names, &gc_name, &alias, &mut o);
            write!(fl, "NField {{ gc: {off:#x}, nat: offset_of!({id}, {f}), ty: &T{ti} }}, ").unwrap();
        }
        let gn = gc_name.get(id).cloned().unwrap_or_else(|| id.clone());
        writeln!(table, "    ({gn:?}, size_of::<{id}>(), &[{fl}]),").unwrap();
    }
    table.push_str("];
");
    o.push_str(&table);
    o
}

fn aliases(gen: &Path) -> String {
    println!("cargo:rerun-if-changed={}", gen.display());
    let src = std::fs::read_to_string(gen).expect("melee_types/src/gen.rs");
    let mut out = String::from("pub static ALIASES: &[(&str, &str, bool)] = &[\n");
    for l in src.lines() {
        let Some(rest) = l.strip_prefix("pub type ") else { continue };
        let Some((name, target)) = rest.trim_end_matches(';').split_once(" = ") else { continue };
        let (target, ptr) = match target.strip_prefix("*mut ").or_else(|| target.strip_prefix("*const ")) {
            Some(t) => (t, true),
            None => (target, false),
        };
        if target.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            writeln!(out, "    ({name:?}, {target:?}, {ptr}),").unwrap();
        }
    }
    out.push_str("];\n");
    out
}

fn ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit())
}

fn returns(root: &Path) -> String {
    let syms = root.join("config/GALE01/symbols.txt");
    println!("cargo:rerun-if-changed={}", syms.display());
    println!("cargo:rerun-if-changed={}", root.join("src").display());
    let mut addr = HashMap::new();
    for l in std::fs::read_to_string(&syms).unwrap_or_default().lines() {
        if !l.contains("type:function") {
            continue;
        }
        let Some((name, rest)) = l.split_once(" = ") else { continue };
        let Some(hex) = rest.split(':').nth(1).and_then(|h| h.split(';').next()) else { continue };
        if let Ok(a) = u32::from_str_radix(hex.trim().trim_start_matches("0x"), 16) {
            addr.insert(name.trim().to_string(), a);
        }
    }
    let mut found = BTreeMap::new();
    let mut stack = vec![root.join("src")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().map(|x| x != "h").unwrap_or(true) {
                continue;
            }
            for l in std::fs::read_to_string(&p).unwrap_or_default().lines() {
                let mut l = l.trim();
                if let Some(r) = l.strip_prefix("/*") {
                    match r.find("*/") {
                        Some(i) => l = r[i + 2..].trim(),
                        None => continue,
                    }
                }
                for pre in ["extern ", "struct ", "union "] {
                    l = l.strip_prefix(pre).unwrap_or(l).trim_start();
                }
                let Some(star) = l.find('*') else { continue };
                let ty = l[..star].trim();
                let rest = l[star + 1..].trim_start();
                let Some(paren) = rest.find('(') else { continue };
                let name = rest[..paren].trim();
                if !ident(ty) || !ident(name) || matches!(ty, "void" | "char" | "return" | "const") {
                    continue;
                }
                if let Some(a) = addr.get(name) {
                    found.insert(*a, (name.to_string(), ty.to_string()));
                }
            }
        }
    }
    let mut o = String::from("pub static RETURNS: &[(u32, &str, &str)] = &[\n");
    for (a, (n, t)) in found {
        writeln!(o, "    ({a:#x}, {n:?}, {t:?}),").unwrap();
    }
    o.push_str("];\n");
    // Every vanilla function's name by address (symbols.txt), for bridge logs.
    let mut by_addr: Vec<(u32, &String)> = addr.iter().map(|(n, a)| (*a, n)).collect();
    by_addr.sort();
    by_addr.dedup_by_key(|e| e.0);
    o.push_str("pub static NAMES: &[(u32, &str)] = &[\n");
    for (a, n) in by_addr {
        writeln!(o, "    ({a:#x}, {n:?}),").unwrap();
    }
    o.push_str("];\n");
    o
}
