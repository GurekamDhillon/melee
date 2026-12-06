//! `melee slpconform`: holds a `.slp` from any Slippi-compatible client (Slippi Dolphin, our build, Melee Unlocked)
//! to what the ladder relies on. The ladder sees a client only through its replay file, its broadcast (spectator)
//! stream and its online play; this checks the first two, and the pair options check two players' files of one game.
//!
//! ```text
//! melee slpconform [--iso DISC] [--no-play] [--stream CAPTURE.jsonl] [--tsv OUT.tsv]
//!                  [--pair A.slp B.slp] [--checksums A.csv B.csv] [--list FILES.txt] [--rules] FILE.slp...
//! ```
//! The pure rules are `melee_data::slp_conform` (each with its Slippi spec version and source); `playback.slpcheck`
//! runs this exe's `slpcheck` on the file (status `match` = every compared fighter-frame equals the file's Post-Frame
//! data); `--stream` takes a capture of the Slippi broadcast (`melee slp-spectate --capture`: one received JSON message
//! per line) and checks its cursors and that each game's `game_event` payloads, concatenated, are byte-identical to a
//! file's `raw` element. The report says PASS / FAIL / N/A per rule; exit 0 only when nothing FAILs.
//! Numbers only: nothing here renders or shows a frame.

use melee_data::slp_conform::{self as sc, Outcome, Verdict};
use melee_net::slippi_spectate::{json_u64, Seen, Watcher};
use std::process::ExitCode;

fn get(args: &[String], k: &str) -> Option<String> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned()
}

/// The games of a broadcast capture (each game's raw event bytes) and the cursor rule's verdict.
pub fn stream_games(capture: &str) -> (Vec<Vec<u8>>, Outcome) {
    let mut w = Watcher::default();
    let mut games = Vec::new();
    let mut bad = Vec::new();
    let mut expect: Option<u64> = None;
    let mut msgs = 0;
    for line in capture.lines().filter(|l| !l.trim().is_empty()) {
        msgs += 1;
        let kind = melee_net::slippi_spectate::json_str(line, "type").unwrap_or_default();
        if matches!(kind.as_str(), "start_game" | "game_event" | "end_game") {
            if let (Some(c), Some(e)) = (json_u64(line, "cursor"), expect) {
                if c != e && bad.len() < 3 {
                    bad.push(format!("message {msgs} ({kind}) has cursor {c}, expected {e}"));
                }
            }
            expect = json_u64(line, "next_cursor");
        } else if kind == "connect_reply" {
            expect = json_u64(line, "cursor");
        }
        match w.message(line.as_bytes()) {
            Seen::GameEnd { .. } => games.push(w.raw.clone()),
            Seen::Other if kind == "game_event" => bad.push(format!("message {msgs}: a game_event payload that does not decode")),
            _ => {}
        }
    }
    if w.in_game && !w.raw.is_empty() {
        bad.push("the capture ends inside a game (no end_game)".into());
    }
    let ok = bad.is_empty() && msgs > 0;
    let detail = if bad.is_empty() { format!("{msgs} messages, {} game(s)", games.len()) } else { bad.join("; ") };
    (games, Outcome { rule: "stream.cursor", verdict: if ok { Verdict::Pass } else { Verdict::Fail }, detail })
}

/// `stream.reassembly` for one file against the capture's games.
pub fn reassembly(file: &[u8], games: &[Vec<u8>]) -> Outcome {
    let (verdict, detail) = match sc::raw_of(file) {
        None => (Verdict::Fail, "the file has no finished raw element".to_string()),
        Some(raw) => match games.iter().position(|g| g.as_slice() == raw) {
            Some(i) => (Verdict::Pass, format!("game {} of the stream equals the file's {} raw bytes", i + 1, raw.len())),
            None => match games.first() {
                None => (Verdict::Fail, "the stream has no finished game".into()),
                Some(g) => {
                    let at = g.iter().zip(raw).position(|(a, b)| a != b).unwrap_or(g.len().min(raw.len()));
                    (Verdict::Fail, format!("no game equals the file: game 1 has {} bytes, the file {}, first difference at raw offset {at}", g.len(), raw.len()))
                }
            },
        },
    };
    Outcome { rule: "stream.reassembly", verdict, detail }
}

/// `playback.slpcheck`: this exe's `slpcheck` on the file, in a child process (the engine's statics stay per file).
fn playback(path: &str, iso: Option<&str>) -> Outcome {
    let rule = "playback.slpcheck";
    let Some(iso) = iso else { return Outcome { rule, verdict: Verdict::NotApplicable, detail: "no disc (--iso or GW_ISO_VANILLA)".into() } };
    let Ok(exe) = std::env::current_exe() else { return Outcome { rule, verdict: Verdict::Fail, detail: "no exe path".into() } };
    let r = std::process::Command::new(exe).args(["slpcheck", "--slp", path, "--iso", iso]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
    let text = match r {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(e) => return Outcome { rule, verdict: Verdict::Fail, detail: format!("slpcheck did not start: {e}") },
    };
    let line = text.lines().find(|l| l.starts_with("SLPCHECK ")).unwrap_or("").to_string();
    // SLPCHECK <name> <status> ...: the name has no spaces in our runs; take the word after it
    let status = line.split_whitespace().nth(2).unwrap_or("none").to_string();
    let rest = line.split_whitespace().skip(3).collect::<Vec<_>>().join(" ");
    Outcome { rule, verdict: if status == "match" { Verdict::Pass } else { Verdict::Fail }, detail: format!("{status} {rest}").trim().to_string() }
}

fn word(v: &Verdict) -> &'static str {
    match v {
        Verdict::Pass => "PASS",
        Verdict::Fail => "FAIL",
        Verdict::NotApplicable => "N/A ",
    }
}

fn report(name: &str, o: &[Outcome], tsv: &mut Option<std::fs::File>) {
    use std::io::Write;
    for r in o {
        let (ver, src) = sc::rule_info(r.rule);
        let (ver, src) = if r.rule.starts_with("pair.") { ("n/a (match check)", "tools/rust-port/slippi/xclient/ours_ours.sh") } else { (ver, src) };
        println!("  {} {:<19} [{ver}; {src}] {}", word(&r.verdict), r.rule, r.detail);
        if let Some(f) = tsv.as_mut() {
            let _ = writeln!(f, "{name}\t{}\t{}\t{ver}\t{src}\t{}", r.rule, word(&r.verdict).trim(), r.detail.replace(['\t', '\n'], " "));
        }
    }
}

pub fn slpconform(args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "--rules") {
        for (id, ver, src, what) in sc::RULES {
            println!("{id}\t{ver}\t{src}\t{what}");
        }
        return ExitCode::SUCCESS;
    }
    let iso = get(args, "--iso").or_else(|| std::env::var("GW_ISO_VANILLA").ok());
    let play = !args.iter().any(|a| a == "--no-play");
    let valued = ["--iso", "--stream", "--tsv", "--list"];
    let pairs = ["--pair", "--checksums"];
    let mut files = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = &args[i];
        if valued.contains(&a.as_str()) {
            i += 2;
        } else if pairs.contains(&a.as_str()) {
            i += 3;
        } else if a.starts_with("--") {
            i += 1;
        } else {
            files.push(a.clone());
            i += 1;
        }
    }
    // `--list FILE`: more replays, one path per line
    if let Some(l) = get(args, "--list") {
        match std::fs::read_to_string(&l) {
            Ok(t) => files.extend(t.lines().map(str::trim).filter(|x| !x.is_empty()).map(str::to_string)),
            Err(e) => {
                eprintln!("slpconform: {l}: {e}");
                return ExitCode::from(2);
            }
        }
    }
    let pair_of = |k: &str| args.iter().position(|a| a == k).and_then(|i| Some((args.get(i + 1)?.clone(), args.get(i + 2)?.clone())));
    let pair = pair_of("--pair");
    let csvs = pair_of("--checksums");
    if files.is_empty() && pair.is_none() && csvs.is_none() {
        eprintln!("usage: melee slpconform [--iso DISC] [--no-play] [--stream CAPTURE.jsonl] [--tsv OUT.tsv] [--pair A.slp B.slp] [--checksums A.csv B.csv] [--list FILES.txt] [--rules] FILE.slp...");
        return ExitCode::from(2);
    }
    let mut tsv = get(args, "--tsv").and_then(|p| {
        let fresh = std::fs::metadata(&p).map_or(true, |m| m.len() == 0);
        let f = std::fs::OpenOptions::new().create(true).append(true).open(&p).ok();
        if let (true, Some(mut f)) = (fresh, f.as_ref()) {
            use std::io::Write;
            let _ = writeln!(f, "file\trule\tverdict\tspec\tsource\tdetail");
        }
        f
    });
    let stream = match get(args, "--stream") {
        Some(p) => match std::fs::read_to_string(&p) {
            Ok(t) => Some(stream_games(&t)),
            Err(e) => {
                eprintln!("slpconform: {p}: {e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    let (mut fails, mut passed_files) = (0, 0);
    for f in &files {
        let name = std::path::Path::new(f).file_name().map_or(f.clone(), |n| n.to_string_lossy().to_string());
        let d = match melee_data::slp::read_replay(f) {
            Ok(d) => d,
            Err(e) => {
                println!("slpconform: {name}: unreadable: {e}");
                fails += 1;
                continue;
            }
        };
        let mut o = sc::check(&d);
        let version = sc::split(&d).map(|x| format!("{}.{}.{}", x.version[0], x.version[1], x.version[2])).unwrap_or_else(|_| "?".into());
        if play {
            o.push(playback(f, iso.as_deref()));
        }
        if let Some((games, cur)) = stream.as_ref() {
            o.push(cur.clone());
            o.push(reassembly(&d, games));
        }
        let n = o.iter().filter(|x| x.verdict == Verdict::Fail).count();
        println!("slpconform: {name} (Slippi {version}): {}", if n == 0 { "PASS".to_string() } else { format!("FAIL ({n} rules)") });
        report(&name, &o, &mut tsv);
        fails += n;
        if n == 0 {
            passed_files += 1;
        }
    }
    let mut extra = Vec::new();
    if let Some((a, b)) = pair {
        match (melee_data::slp::read_replay(&a), melee_data::slp::read_replay(&b)) {
            (Ok(x), Ok(y)) => extra.push(sc::agree(&x, &y)),
            _ => extra.push(Outcome { rule: "pair.agree", verdict: Verdict::Fail, detail: "a file is unreadable".into() }),
        }
    }
    if let Some((a, b)) = csvs {
        match (std::fs::read_to_string(&a), std::fs::read_to_string(&b)) {
            (Ok(x), Ok(y)) => extra.push(sc::checksums(&x, &y)),
            _ => extra.push(Outcome { rule: "pair.checksums", verdict: Verdict::Fail, detail: "a checksum file is unreadable".into() }),
        }
    }
    if !extra.is_empty() {
        println!("slpconform: pair");
        report("pair", &extra, &mut tsv);
        fails += extra.iter().filter(|x| x.verdict == Verdict::Fail).count();
    }
    println!("slpconform: {} file(s), {passed_files} pass; {fails} failing rule(s): {}", files.len(), if fails == 0 { "PASS" } else { "FAIL" });
    if fails == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_net::slippi_spectate::{Feed, Input};

    /// A feed's messages to one client, as `slp-spectate --capture` writes them.
    fn capture(raw_groups: &[Vec<u8>]) -> String {
        let mut f = Feed::new("t", "3.18.0");
        f.connect(0);
        let mut lines = Vec::new();
        if let Some(r) = f.message(0, melee_net::slippi_spectate::connect_request(0).as_bytes()) {
            lines.push(r);
        }
        f.push(Input::StartGame);
        for g in raw_groups {
            f.push(Input::Events(g.clone()));
        }
        f.push(Input::EndGame { closed: false });
        lines.extend(f.drain().into_iter().map(|(_, m)| m));
        lines.join("\n")
    }

    #[test]
    fn a_stream_reassembles_to_its_file() {
        let raw = vec![0x35u8, 4, 0x39, 0, 1, 0x39, 2];
        let mut file = b"{U\x03raw[$U#l".to_vec();
        file.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        file.extend_from_slice(&raw);
        file.extend_from_slice(b"U\x08metadata{}}");
        let cap = capture(&[raw[..5].to_vec(), raw[5..].to_vec()]);
        let (games, cur) = stream_games(&cap);
        assert_eq!(cur.verdict, Verdict::Pass, "{}", cur.detail);
        assert_eq!(reassembly(&file, &games).verdict, Verdict::Pass);
        let cap = capture(&[raw[..5].to_vec(), vec![0x39, 3]]);
        let (games, _) = stream_games(&cap);
        let r = reassembly(&file, &games);
        assert_eq!(r.verdict, Verdict::Fail);
        assert!(r.detail.contains("offset 6"), "{}", r.detail);
    }

    #[test]
    fn a_skipped_cursor_fails() {
        let raw = vec![0x35u8, 4, 0x39, 0, 1, 0x39, 2];
        let cap = capture(&[raw[..5].to_vec(), raw[5..].to_vec()]);
        let lines: Vec<&str> = cap.lines().collect();
        let cut: Vec<&str> = lines.iter().enumerate().filter(|(i, _)| *i != 2).map(|(_, l)| *l).collect();
        let (_, cur) = stream_games(&cut.join("\n"));
        assert_eq!(cur.verdict, Verdict::Fail, "{}", cur.detail);
    }
}
