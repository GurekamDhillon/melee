//! One costume out of several: the disc's with pieces of our outfits, by the wardrobe's table. Its bones, names and animations are the
//! disc's, and what an outfit left alone is the disc's again.
use crate::cosmetics::{self, Archive, RENDER_FLAGS};
use crate::dat_copy::{Copier, Kind, Kind::*};
use melee_modes::tu::wardrobe::{Fighter, Outfit, Slot};
use melee_runtime::dat::DatBuilder;

/// The game has room for this many parts on a fighter.
const MOST_PARTS: usize = 124;
pub const TOO_MANY: &str = "Too many parts together.";

/// What a part looks like: where in its block, and what is there.
const LOOK: [(u32, Kind); 2] = [(8, Material), (0xC, Polygons)];

/// A costume's file, its joints in the game's order, and its parts: the joint's number and the mesh.
struct Costume<'a> {
    copier: Copier<'a>,
    joints: Vec<u32>,
    parts: Vec<(usize, u32)>,
}

impl<'a> Costume<'a> {
    fn new(file: &'a Archive<'a>) -> Result<Self, String> {
        let mut copier = Copier::new(file);
        // what the game makes of the finished file is `skin_guard`'s to count
        copier.most = u32::MAX;
        let joints = copier.set_model(share(file)?.1)?;
        let mut parts = Vec::new();
        for (i, &joint) in joints.iter().enumerate() {
            parts.extend(copier.list(file.ptr(joint + 0x10)?, 4)?.into_iter().map(|mesh| (i, mesh)));
        }
        Ok(Costume { copier, joints, parts })
    }
}

/// The costume's model: its name and place.
fn share<'a>(file: &'a Archive) -> Result<&'a (String, u32), String> {
    file.roots.iter().find(|r| r.0.ends_with("_Share_joint")).ok_or("not a costume".into())
}

/// Nothing was put here yet. A pointer to the start of the file would look the same, but that is where the first part is.
fn empty(to: &DatBuilder, at: u32) -> bool {
    to.data[at as usize..][..4] == [0; 4]
}

/// The fighter's costume with what is `worn` in each slot: an outfit and its file. `disc`: the normal costume. `mark` goes where nothing
/// reads it: the port that wears the costume, so that two ports with the same choice have two files.
pub fn build(fighter: &Fighter, disc: &[u8], worn: &[Option<(&Outfit, &[u8])>; 5], mark: u8) -> Result<Vec<u8>, String> {
    let claims = fighter.claims(&worn.map(|w| w.map(|w| w.0)));
    let d = Archive::parse(disc)?;
    let mut base = Costume::new(&d)?;
    if base.parts.len() != fighter.parts.len() {
        return Err(format!("the disc's costume has {} parts, not {}", base.parts.len(), fighter.parts.len()));
    }
    // the disc's bones and animations, and its parts without their looks
    let parts: Vec<u32> = base.parts.iter().map(|_| base.copier.to.alloc(0x10, 4)).collect();
    for (i, &(joint, mesh)) in base.parts.iter().enumerate() {
        base.copier.done.insert((Mesh, mesh), (parts[i], 0));
        if base.parts.get(i + 1).is_some_and(|next| next.0 == joint) {
            base.copier.to.put_ptr(parts[i] + 4, parts[i + 1]);
        }
    }
    for (name, at) in &d.roots {
        let new = base.copier.copy(if name.ends_with("_Share_joint") { Joint } else { MatAnimJoint }, *at)?;
        base.copier.to.public(name, new);
    }
    let joints: Vec<u32> = base.joints.iter().map(|j| base.copier.done[&(Joint, *j)].0).collect();

    let mut count = parts.len();
    let mut last = (base.parts[count - 1].0, parts[count - 1]);
    for (i, &(outfit, file)) in worn.iter().enumerate().filter_map(|(i, w)| Some((i, w.as_ref()?))) {
        // once for all its slots, so that what its pieces share is in the file once
        let here = |slot: usize| worn[slot].is_some_and(|w| std::ptr::eq(w.0, outfit));
        if (0..i).any(here) {
            continue;
        }
        let taken = |slot: Slot| here(slot as usize) && !claims.covered.contains(&slot);
        let f = Archive::parse(file)?;
        let mut from = Costume::new(&f)?;
        std::mem::swap(&mut from.copier.to, &mut base.copier.to);
        for ((&theirs, &ours), &new) in from.joints.iter().zip(&base.joints).zip(&joints) {
            from.copier.twins.insert(theirs, ours);
            from.copier.done.insert((Joint, theirs), (new, 0));
            // the game stops at a mesh on a bone that has no such matrix
            if let Some(bind) = f.ptr(theirs + 0x38)?.filter(|_| empty(&from.copier.to, new + 0x38)) {
                let bind = from.copier.copy(Bytes(0x30), bind)?;
                from.copier.to.put_ptr(new + 0x38, bind);
            }
        }
        // where a pointer belongs, and what it leads to in the outfit's file
        let mut takes = Vec::new();
        for (p, _) in claims.parts.iter().enumerate().filter(|(_, slot)| slot.is_some_and(taken)) {
            for (o, kind) in LOOK {
                if let (Some(ours), Some(theirs)) = (d.ptr(base.parts[p].1 + o)?, f.ptr(from.parts[p].1 + o)?) {
                    if !from.copier.same_look(&base.copier, kind, theirs, ours) {
                        takes.push((parts[p] + o, kind, theirs));
                    }
                }
            }
        }
        for (_, &(joint, mesh)) in outfit.new.iter().zip(&from.parts[parts.len()..]).filter(|(slot, _)| taken(**slot)) {
            count += 1;
            if count > MOST_PARTS {
                return Err(TOO_MANY.into());
            }
            // behind the others: the game numbers the parts from joint to joint
            let new = from.copier.to.alloc(0x10, 4);
            let link = match last {
                (at, part) if at == joint => part + 4,
                (at, _) if at < joint => joints[joint] + 0x10,
                _ => return Err("a new part in front of the others".into()),
            };
            from.copier.to.put_ptr(link, new);
            last = (joint, new);
            let flags = (f.word(from.joints[joint] + 4)? & RENDER_FLAGS).to_be_bytes();
            from.copier.to.data[joints[joint] as usize + 4..].iter_mut().zip(flags).for_each(|(ours, theirs)| *ours |= theirs);
            for (o, kind) in LOOK {
                takes.extend(f.ptr(mesh + o)?.map(|theirs| (new + o, kind, theirs)));
            }
        }
        let mut meshes = Vec::new();
        for take in takes.iter().filter(|t| t.1 == Polygons) {
            meshes.extend(from.copier.list(Some(take.2), 4)?);
        }
        from.copier.trim(&meshes)?;
        for (at, kind, theirs) in takes {
            let new = from.copier.copy(kind, theirs)?;
            from.copier.to.put_ptr(at, new);
        }
        std::mem::swap(&mut from.copier.to, &mut base.copier.to);
    }

    for (&(_, mesh), &part) in base.parts.iter().zip(&parts) {
        for (o, kind) in LOOK {
            if let Some(ours) = d.ptr(mesh + o)?.filter(|_| empty(&base.copier.to, part + o)) {
                let new = base.copier.copy(kind, ours)?;
                base.copier.to.put_ptr(part + o, new);
            }
        }
    }
    let mut made = base.copier.to.finish();
    made[0x1F] = mark; // the last byte of the header
    cosmetics::check(disc, &made)?;
    crate::skin_guard::check(&made, &share(&d)?.0, None)?;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::skins_host::hex32;
    use melee_modes::tu::wardrobe::TABLE;
    use std::time::{Duration, Instant};
    use Slot::*;

    /// A costume of a root with head, body and foot, and these parts: whose matrix moves it, and its picture's shade; 0: hidden, a
    /// triangle without an area. The first hangs on the head, two on the body, the rest on the foot. From the fifth on they are an
    /// outfit's and share a table of forty vertices.
    fn costume(parts: &[(u32, u8)]) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let lead = |b: &mut DatBuilder, from: u32, n: usize| {
            let to = b.alloc(n, 32);
            b.put_ptr(from, to);
            to
        };
        let ours = parts.len() > 4;
        let (joints, anims) = (b.alloc(4 * 0x40, 4), b.alloc(4 * 0xC, 4));
        b.public("PlyTest5K_Share_joint", joints);
        b.public("PlyTest5K_Share_matanim_joint", anims);
        b.put_u32(joints + 4, 2); // a skeleton's root
        if ours {
            b.put_u32(joints + 0xC0 + 4, 0x80); // lit
        }
        b.put_ptr(joints + 8, joints + 0x40);
        b.put_ptr(anims, anims + 0xC);
        let mut link = [0, 0x40, 0x80, 0xC0].map(|joint| joints + joint + 0x10);
        for (i, joint) in (0..4).map(|i| (i, joints + 0x40 * i)) {
            (0..3).for_each(|k| b.put_f32(joint + 0x20 + 4 * k, 1.0));
            if (1..3).contains(&i) {
                b.put_ptr(joint + 0xC, joint + 0x40);
                b.put_ptr(anims + 0xC * i + 4, anims + 0xC * (i + 1));
            }
            // a matrix for each bone that moves something
            if parts.iter().any(|p| p.0 == i) {
                let bind = lead(&mut b, joint + 0x38, 0x30);
                b.put_f32(bind, 1.0 + i as f32);
            }
        }
        let tables = [(4, 12), (0, if ours { 40 } else { 0 })].map(|(first, n)| {
            let table = b.alloc(n * 12, 32);
            (0..n as u32).for_each(|k| b.put_f32(table + 12 * k, (first + k) as f32));
            table
        });
        for (i, &(bone, shade)) in parts.iter().enumerate() {
            let on = [1, 2, 2].get(i).copied().unwrap_or(3);
            let mesh = lead(&mut b, link[on], 0x10);
            link[on] = mesh + 4;
            let material = lead(&mut b, mesh + 8, 0x18);
            lead(&mut b, material + 0xC, 0x14);
            let texture = lead(&mut b, material + 8, 0x5C);
            b.put_u16(texture + 0x3C, 0x0101);
            let image = lead(&mut b, texture + 0x4C, 0x18);
            b.put_u32(image + 4, 0x0008_0008);
            let picture = lead(&mut b, image, 32);
            b.data[picture as usize..].fill(shade);
            let polygons = lead(&mut b, mesh + 0xC, 0x18);
            b.put_u32(polygons + 0xC, 0x2000_0001);
            let weights = lead(&mut b, polygons + 0x14, 8);
            let weight = lead(&mut b, weights, 16);
            b.put_ptr(weight, joints + 0x40 * bone);
            b.put_f32(weight + 4, 1.0);
            // a matrix' number, then a position's in two bytes
            let values = lead(&mut b, polygons + 8, 3 * 0x18);
            for (o, v) in [(4, 1), (0x18, 9), (0x1C, 3), (0x20, 1), (0x24, 4), (0x28, 12), (0x30, 0xFF)] {
                b.put_u32(values + o, v);
            }
            b.put_ptr(values + 0x2C, tables[(i > 3) as usize]);
            let list = lead(&mut b, polygons + 0x10, 32);
            b.data[list as usize..][..3].copy_from_slice(&[0x90, 0, 3]);
            for k in 0..3 {
                b.put_u16(list + 4 + 3 * k, if shade == 0 { 0 } else { i as u16 % 28 + 4 * k as u16 });
            }
        }
        b.finish()
    }

    /// Bone by bone and part by part all that can be seen or moves: two files that draw the same give the same.
    fn looks(dat: &[u8]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let file = Archive::parse(dat).unwrap();
        let c = Costume::new(&file).unwrap();
        let all = |at: &[(Kind, u32)]| {
            let mut out = Vec::new();
            for &(kind, at) in at {
                if let Some(at) = file.ptr(at).unwrap() {
                    flat(&c, kind, at, &mut out);
                }
            }
            out
        };
        let mut bones: Vec<_> = c.joints.iter().map(|&j| [file.bytes(j + 4, 4).unwrap(), &all(&[(Bytes(0x30), j + 0x38)])].concat()).collect();
        let mut anims = Vec::new();
        for root in file.roots.iter().filter(|r| r.0.ends_with("_matanim_joint")) {
            flat(&c, MatAnimJoint, root.1, &mut anims);
        }
        bones.push(anims);
        (c.parts.iter().map(|p| [vec![p.0 as u8], all(&LOOK.map(|(o, kind)| (kind, p.1 + o)))].concat()).collect(), bones)
    }

    fn flat(c: &Costume, k: Kind, at: u32, out: &mut Vec<u8>) {
        if k == Joint {
            return out.push(c.joints.iter().position(|&j| j == at).unwrap() as u8);
        }
        let (len, pointers) = c.copier.shape(k, at).unwrap();
        let f = c.copier.from;
        let mut bytes = f.bytes(at, len).unwrap().to_vec();
        pointers.iter().for_each(|p| bytes[p.0 as usize..][..4].fill(0));
        // padding behind a picture
        bytes.truncate(bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1));
        out.extend(bytes);
        for (o, kind) in pointers {
            match f.ptr(at + o).unwrap() {
                // the numbers in a drawing list differ: what they lead to counts
                Some(_) if k == Polygons && o == 8 => drawn(f, at, out),
                Some(_) if k == Polygons && o == 0x10 => {}
                Some(to) => flat(c, kind, to, out),
                None => {}
            }
        }
    }

    /// What this mesh draws, each vertex number replaced by the vertex.
    fn drawn(f: &Archive, mesh: u32, out: &mut Vec<u8>) {
        let word = |at: u32| f.word(at).unwrap();
        let (mut values, mut at) = (Vec::new(), word(mesh + 8));
        while word(at) != 0xFF {
            out.extend(f.bytes(at, 0x14).unwrap());
            let long = match word(at + 4) {
                1 if word(at) < 9 => 1,
                1 => 2, // a colour written out
                n => n - 1,
            };
            values.push((long, f.ptr(at + 0x14).unwrap(), word(at + 0x10) & 0xFFFF));
            at += 0x18;
        }
        let (mut at, end) = (word(mesh + 0x10), word(mesh + 0x10) + (word(mesh + 0xC) & 0xFFFF) * 32);
        while at < end && f.data[at as usize] != 0 {
            let head = f.bytes(at, 3).unwrap();
            out.extend(head);
            at += 3;
            for _ in 0..u16::from_be_bytes([head[1], head[2]]) {
                for &(long, table, entry) in &values {
                    let n = f.bytes(at, long).unwrap();
                    at += long;
                    let number = n.iter().fold(0, |n, &b| n << 8 | b as u32);
                    out.extend(table.map_or(n, |t| f.bytes(t + number * entry, entry).unwrap()));
                }
            }
        }
    }

    const DISC: [(u32, u8); 4] = [(1, 10), (2, 20), (2, 30), (2, 40)];
    /// Its hat hides the first part; its boots have another last one, and need the foot's matrix, which the disc's file lacks.
    const OUTFIT: [(u32, u8); 7] = [(1, 0), (2, 20), (2, 30), (2, 45), (1, 50), (2, 60), (3, 70)];
    const OTHER: [(u32, u8); 6] = [(1, 15), (2, 25), (2, 30), (2, 40), (2, 80), (2, 90)];

    fn fighter() -> Fighter {
        Fighter { slots: vec![Head, Body, Shoes], parts: vec![(Head, true), (Body, true), (Body, true), (Shoes, true)], shots: vec![] }
    }
    fn outfit(new: &[Slot]) -> Outfit {
        Outfit { sha256: [0; 32], file: 0, line: 0, fighter: 0, slots: vec![], new: new.to_vec(), with: vec![] }
    }

    #[test]
    fn the_same_outfit_everywhere_is_that_outfit() {
        let (own, file) = (outfit(&[Head, Body, Shoes]), costume(&OUTFIT));
        let made = build(&fighter(), &costume(&DISC), &[Some((&own, &file[..])); 5], 0).unwrap();
        assert_eq!(looks(&made), looks(&file));
    }

    #[test]
    fn each_part_comes_from_the_outfit_in_its_slot() {
        let (a, b) = (outfit(&[Head, Body, Shoes]), outfit(&[Head, Body]));
        let (disc, of_a, of_b) = (costume(&DISC), costume(&OUTFIT), costume(&OTHER));
        let made = |worn, mark| build(&fighter(), &disc, &worn, mark).unwrap();
        let worn = [Some((&a, &of_a[..])), None, Some((&b, &of_b[..])), None, None];
        let (d, x, y) = (looks(&disc).0, looks(&of_a).0, looks(&of_b).0);
        assert_eq!(looks(&made(worn, 0)).0, [&x[0], &y[1], &d[2], &d[3], &x[4], &y[5]].map(Vec::clone));
        assert_ne!(made(worn, 1), made(worn, 2), "a file for each port");
        // of the forty vertices a hat brings the three it draws
        let hat = made([worn[0], None, None, None, None], 0);
        let hat = Archive::parse(&hat).unwrap();
        let word = |at: u32| hat.word(at).unwrap();
        let polygons = word(Costume::new(&hat).unwrap().parts[4].1 + 0xC);
        assert!(hat.bounds().extent(word(word(polygons + 8) + 0x2C)) <= 64);
        assert_eq!(looks(&made([None; 5], 0)), looks(&disc));
    }

    #[test]
    fn what_does_not_fit_is_an_error() {
        let much: Vec<_> = DISC.into_iter().chain([(2, 9); 121]).collect();
        let (own, file) = (outfit(&[Body; 121]), costume(&much));
        let worn = [None, None, Some((&own, &file[..])), None, None];
        assert_eq!(build(&fighter(), &costume(&DISC), &worn, 0), Err(TOO_MANY.into()));
        // a skin in the place of the disc's costume
        assert!(build(&fighter(), &costume(&OTHER), &[None; 5], 0).is_err());
    }

    /// `MELEE_WARDROBE_DATA` is a folder with the disc's costumes as `disc/Pl??Nr.dat` and our outfits as `out/<SHA-256>.dat`.
    fn each_fighter(test: impl Fn(&Fighter, &[u8], &[(&Outfit, Vec<u8>)]) + Sync) {
        let dir = std::env::var("MELEE_WARDROBE_DATA").expect("MELEE_WARDROBE_DATA");
        let read = |name: String| std::fs::read(format!("{dir}/{name}")).expect("a costume");
        std::thread::scope(|threads| {
            for (i, fighter) in TABLE.fighters.iter().enumerate() {
                let (test, read) = (&test, &read);
                threads.spawn(move || {
                    let outfits = TABLE.outfits.iter().filter(|o| o.fighter == i);
                    let outfits: Vec<_> = outfits.map(|o| (o, read(format!("out/{}.dat", hex32(&o.sha256))))).collect();
                    test(fighter, &read(format!("disc/Pl{}Nr.dat", crate::nucleus::catalog::FIGHTERS[i].pl)), &outfits);
                });
            }
        });
    }

    #[test]
    #[ignore = "needs MELEE_WARDROBE_DATA"]
    fn every_outfit_comes_back() {
        each_fighter(|fighter, disc, outfits| {
            for (outfit, file) in outfits {
                let made = build(fighter, disc, &[Some((*outfit, &file[..])); 5], 0).unwrap();
                assert!(looks(&made) == looks(file), "{}", hex32(&outfit.sha256));
            }
        });
    }

    #[test]
    #[ignore = "needs MELEE_WARDROBE_DATA"]
    fn mixes_of_the_real_outfits_pass_the_checks() {
        each_fighter(|fighter, disc, outfits| {
            let (mut slowest, mut largest, mut refused) = (Duration::ZERO, 0, 0);
            let mut wear = |worn: [Option<(&Outfit, &[u8])>; 5]| {
                let start = Instant::now();
                let made = build(fighter, disc, &worn, 0);
                slowest = slowest.max(start.elapsed());
                if made.as_ref().is_err_and(|e| e == TOO_MANY) {
                    refused += 1;
                    return 0;
                }
                let size = made.unwrap().len();
                largest = largest.max(size);
                size
            };
            let has = move |slot: Slot| outfits.iter().filter(move |o| o.0.slots.contains(&slot)).map(|(o, file)| (*o, &file[..]));
            // each slot of each outfit alone, the heaviest of them together, and 75 by chance
            let mut heaviest = [None; 5];
            for slot in Slot::ALL {
                let alone = |piece| Slot::ALL.map(|s| (s == slot).then_some(piece));
                heaviest[slot as usize] = has(slot).max_by_key(|&piece| wear(alone(piece)));
            }
            wear(heaviest);
            let mut seed = 1u32;
            for _ in 0..75 {
                wear(Slot::ALL.map(|slot| {
                    seed = seed.wrapping_mul(69069).wrapping_add(1);
                    has(slot).nth(seed as usize >> 16 & 15)
                }));
            }
            println!("{} parts: the slowest {slowest:?}, the largest {largest} bytes, {refused} with too many parts", fighter.parts.len());
        });
    }
}
