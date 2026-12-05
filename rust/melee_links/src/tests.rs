use super::*;

const H: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn sha() -> Sha256 {
    Sha256::parse(H).unwrap()
}

fn ok(s: &str) -> Link {
    match parse(s) {
        Ok(l) => {
            // every accepted link round-trips through its canonical form
            assert_eq!(parse(&l.to_uri()), Ok(l.clone()), "{s} -> {}", l.to_uri());
            l
        }
        Err(e) => panic!("{s}: {e}"),
    }
}

fn bad(s: &str) -> Reject {
    match parse(s) {
        Ok(l) => panic!("{s} accepted as {l:?}"),
        Err(e) => e,
    }
}

// ----- verbs

#[test]
fn replay_by_hash() {
    let l = ok(&format!("melee://v1/replay?sha256={H}"));
    assert_eq!(l, Link::Replay { sel: ReplaySel::Sha256(sha()), range: Range::default() });
    assert_eq!(l.safety(), Safety::View);
    assert!(!l.needs_confirmation());
    let l = ok(&format!("melee://v1/replay?sha256={}&start=600&end=1200", H.to_uppercase()));
    assert_eq!(l, Link::Replay { sel: ReplaySel::Sha256(sha()), range: Range { start: Some(600), end: Some(1200) } });
}

#[test]
fn replay_by_slippi_game() {
    let l = ok("melee://v1/replay?session=mode.ranked-2024-07-12T00:52:30.56-0&game=2&tb=1&t=1m");
    let Link::Replay { sel: ReplaySel::Game(g), range } = &l else { panic!() };
    assert_eq!((g.session(), g.game, g.tb), ("mode.ranked-2024-07-12T00:52:30.56-0", 2, 1));
    assert_eq!(range.start, Some(3600));
    // tb defaults to 0
    let Link::Replay { sel: ReplaySel::Game(g), .. } = ok("melee://v1/replay?session=abc&game=1") else { panic!() };
    assert_eq!(g.tb, 0);
    assert_eq!(bad("melee://v1/replay?session=abc"), Reject::Missing("game"));
    assert_eq!(bad("melee://v1/replay?game=1"), Reject::Missing("session"));
    assert!(matches!(bad("melee://v1/replay?session=abc&game=0"), Reject::Value(_)));
    assert!(matches!(bad("melee://v1/replay?session=a%20b&game=1"), Reject::Value(_)));
    assert!(matches!(bad("melee://v1/replay?session=a..b&game=1"), Reject::Value(_)));
    assert!(matches!(bad(&format!("melee://v1/replay?session=abc&game=1&sha256={H}")), Reject::Conflict(_)));
}

#[test]
fn replay_download() {
    let l = ok(&format!("melee://v1/replay?url=https%3A%2F%2Fmelee.rs%2Fr%2Fabc.slp&sha256={H}&t=1m23s"));
    let Link::ReplayDownload { url, sha256, range } = &l else { panic!() };
    assert_eq!(url.host(), "melee.rs");
    assert_eq!(url.path(), "/r/abc.slp");
    assert!(url.trusted());
    assert_eq!(*sha256, Some(sha()));
    assert_eq!(range.start, Some(83 * 60));
    assert_eq!(l.safety(), Safety::Download);
    assert!(!l.needs_confirmation(), "melee.rs is trusted");
    // a subdomain is trusted, a look-alike is not, a port is not
    for (u, t) in [
        ("https%3A%2F%2Fcdn.melee.rs%2Fx", true),
        ("https%3A%2F%2Fevilmelee.rs%2Fx", false),
        ("https%3A%2F%2Fmelee.rs.evil.com%2Fx", false),
        ("https%3A%2F%2Fmelee.rs%3A8443%2Fx", false),
        ("https%3A%2F%2Fmelee.rs%3A443%2Fx", true),
        ("https%3A%2F%2Fexample.com%2Fx.slp", false),
    ] {
        let l = ok(&format!("melee://v1/replay?url={u}"));
        assert_eq!(!l.needs_confirmation(), t, "{u}");
    }
    // the url as an unencoded value (its '/' and ':' are fine in a query)
    let Link::ReplayDownload { url, sha256: None, .. } = ok("melee://v1/replay?url=https://example.com/a/b.slp") else { panic!() };
    assert_eq!(url.as_string(), "https://example.com/a/b.slp");
}

#[test]
fn download_url_rejections() {
    for u in [
        "http%3A%2F%2Fmelee.rs%2Fx",           // not https
        "ftp%3A%2F%2Fmelee.rs%2Fx",            // not https
        "file%3A%2F%2F%2Fetc%2Fpasswd",        // a file path
        "https%3A%2F%2Fuser%3Apw%40melee.rs%2F", // user info (a secret)
        "https%3A%2F%2Fmelee.rs%2Fx%3Ftoken%3Dabc", // a query (a signed URL is a secret)
        "https%3A%2F%2F127.0.0.1%2Fx",         // IPv4 literal
        "https%3A%2F%2F%5B%3A%3A1%5D%2Fx",     // IPv6 literal
        "https%3A%2F%2Flocalhost%2Fx",         // single label
        "https%3A%2F%2Fmelee.rs%3A0%2Fx",      // port 0
        "https%3A%2F%2Fmelee.rs%3A99999%2Fx",  // port too big
        "https%3A%2F%2Fmelee.rs%2F..%2Fx",     // dot-dot
        "https%3A%2F%2Fmelee.rs%2F%252e%252e%2Fx", // encoded dot-dot inside the url
        "https%3A%2F%2F-bad.rs%2Fx",           // label starts with '-'
        "https%3A%2F%2Fmelee.rs%2Fa%25zz",     // bad escape inside the url
        "https%3A%2F%2Fmelee.rs%5Cx",          // backslash
        "",
    ] {
        assert!(parse(&format!("melee://v1/replay?url={u}")).is_err(), "{u}");
    }
    assert!(matches!(bad(&format!("melee://v1/replay?url=https://a.com/x&session=s&game=1")), Reject::Conflict(_)));
}

#[test]
fn ladder_set() {
    let l = ok("melee://v1/ladder/set/mrs:12345");
    let Link::LadderSet(s) = &l else { panic!() };
    assert_eq!((s.provider, s.id()), (Provider::Mrs, "12345"));
    assert_eq!(l.safety(), Safety::Network);
    assert!(l.needs_confirmation());
    // the ':' may be encoded
    assert_eq!(ok("melee://v1/ladder/set/mrs%3Aab_c-9"), Link::LadderSet(SetRef::parse("mrs:ab_c-9").unwrap()));
    // other providers parse as set refs but the ladder takes mrs only
    for p in ["startgg:1", "parry:x", "challonge:y"] {
        assert!(SetRef::parse(p).is_ok());
        assert!(matches!(bad(&format!("melee://v1/ladder/set/{p}")), Reject::Value(_)));
    }
    assert!(matches!(bad("melee://v1/ladder/set/MRS:1"), Reject::Value(_)), "provider is lowercase");
    assert!(matches!(bad("melee://v1/ladder/set/mrs:"), Reject::Value(_)));
    assert!(matches!(bad("melee://v1/ladder/set/mrs:a.b"), Reject::Value(_)));
    assert!(matches!(bad(&format!("melee://v1/ladder/set/mrs:{}", "a".repeat(65))), Reject::Value(_)));
    assert_eq!(bad("melee://v1/ladder"), Reject::Verb);
    assert_eq!(bad("melee://v1/ladder/set"), Reject::Verb);
    assert_eq!(bad("melee://v1/ladder/set/mrs:1/extra"), Reject::Verb);
    assert_eq!(bad("melee://v1/ladder/board/mrs:1"), Reject::Verb);
}

#[test]
fn recap() {
    let l = ok("melee://v1/recap/AbC_12-x");
    assert_eq!(l, Link::Recap(ShareId::parse("AbC_12-x").unwrap()));
    assert_eq!(l.safety(), Safety::View);
    assert!(!l.needs_confirmation());
    assert_eq!(bad("melee://v1/recap"), Reject::Missing("recap/<share_id>"));
    assert_eq!(bad("melee://v1/recap/a/b"), Reject::Missing("recap/<share_id>"));
    assert!(matches!(bad("melee://v1/recap/a%2Fb"), Reject::Value(_)), "an encoded '/' is not an id character");
}

#[test]
fn spectate_codes() {
    let l = ok("melee://v1/spectate?code=ABCD-123");
    let Link::Spectate(c) = &l else { panic!() };
    assert_eq!(c.display(), "ABCD#123");
    assert_eq!(l.safety(), Safety::Network);
    assert!(l.needs_confirmation());
    assert!(l.describe().contains("ABCD#123"));
    // lowercase is taken as uppercase
    assert_eq!(ok("melee://v1/spectate?code=abcd-1"), Link::Spectate(ConnectCode::parse("ABCD-1").unwrap()));
    for c in [
        "ABCD%23123",                    // '#' written as %23: links write it as '-'
        "ABCD",                          // no number
        "ABCDE-1",                       // tag too long
        "1BC-1",                         // tag starts with a digit
        "AB-12345",                      // number too long
        "AB-",                           // empty number
        "-12",                           // empty tag
        "AB-1a",                         // letter in number
        "AB--1",
        "AB%2D1%00",                     // NUL
        "aBcDeFgHiJkLmNoPqRsTuVwXyZ12",  // a uid (28 chars): never
        "",
    ] {
        assert!(parse(&format!("melee://v1/spectate?code={c}")).is_err(), "{c}");
    }
    assert_eq!(bad("melee://v1/spectate?code=AB-1#x"), Reject::Fragment);
    assert_eq!(bad("melee://v1/spectate?code=AB#1"), Reject::Fragment);
    assert_eq!(bad("melee://v1/spectate"), Reject::Missing("code"));
    assert_eq!(bad("melee://v1/spectate/x?code=AB-1"), Reject::Verb);
}

// ----- shape, version, verb

#[test]
fn scheme_version_verb() {
    assert!(parse(&format!("MELEE://v1/replay?sha256={H}")).is_ok(), "the scheme is case-insensitive");
    assert!(parse(&format!("Melee://v1/replay?sha256={H}")).is_ok());
    assert_eq!(bad("meleee://v1/recap/x"), Reject::Scheme);
    assert_eq!(bad("melee:v1/recap/x"), Reject::Scheme);
    assert_eq!(bad("https://v1/recap/x"), Reject::Scheme);
    assert_eq!(bad("melee://v2/recap/x"), Reject::Version);
    assert_eq!(bad("melee://V1/recap/x"), Reject::Version);
    assert_eq!(bad("melee:///v1/recap/x"), Reject::Version);
    assert_eq!(bad("melee://"), Reject::Version);
    assert_eq!(bad("melee://v1"), Reject::Verb);
    assert_eq!(bad("melee://v1/"), Reject::Verb);
    assert_eq!(bad("melee://v1/Recap/x"), Reject::Verb, "verbs are lowercase");
    assert_eq!(bad("melee://v1/REPLAY?sha256=x"), Reject::Verb);
    assert_eq!(bad("melee://v1/delete?sha256=x"), Reject::Verb);
    assert_eq!(bad("melee://v1/x-acme/thing?a=1"), Reject::Vendor);
    assert_eq!(bad("melee://v1/x-/thing"), Reject::Vendor);
    assert_eq!(bad("melee://v1/%72eplay?sha256=x"), Reject::Verb, "the verb is not decoded");
}

#[test]
fn trailing_slash_and_empty_segments() {
    assert!(parse(&format!("melee://v1/replay/?sha256={H}")).is_ok());
    assert!(parse("melee://v1/recap/abc/").is_ok());
    assert!(parse(&format!("melee://v1/replay//?sha256={H}")).is_err());
    assert!(matches!(bad("melee://v1/recap//abc"), Reject::Syntax(_)));
    assert!(matches!(bad("melee://v1/recap/./abc"), Reject::Syntax(_)));
    assert!(matches!(bad("melee://v1/recap/../abc"), Reject::Syntax(_)));
    assert!(matches!(bad("melee://v1/recap/%2E%2E"), Reject::Syntax(_)), "an encoded .. is still ..");
    assert!(matches!(bad("melee://v1/recap/%2e"), Reject::Syntax(_)));
    assert!(matches!(bad("melee://v1/ladder/set/..%2F..%2Fetc"), Reject::Value(_)));
}

#[test]
fn params() {
    // unknown parameters are ignored, even repeated
    assert!(parse(&format!("melee://v1/replay?utm=1&sha256={H}&utm=2&x-acme=3")).is_ok());
    // uppercase names are unknown, so the required one is missing
    assert_eq!(bad(&format!("melee://v1/replay?SHA256={H}")), Reject::Missing("sha256, url or session"));
    assert_eq!(bad(&format!("melee://v1/replay?Sha256={H}")), Reject::Missing("sha256, url or session"));
    // a known parameter twice is a conflict
    assert!(matches!(bad(&format!("melee://v1/replay?sha256={H}&sha256={H}")), Reject::Conflict(_)));
    assert!(matches!(bad(&format!("melee://v1/replay?sha256={H}&start=1&start=2")), Reject::Conflict(_)));
    // empty pieces are skipped, a name without '=' is an empty value
    assert!(parse(&format!("melee://v1/replay?&&sha256={H}&&")).is_ok());
    assert!(matches!(bad("melee://v1/replay?sha256"), Reject::Value(_)));
    // a value with '=' in it is the whole remainder
    assert!(matches!(bad(&format!("melee://v1/replay?sha256={H}=")), Reject::Value(_)));
    // '+' is not a space
    assert!(matches!(bad("melee://v1/spectate?code=AB+-1"), Reject::Value(_)));
    // params on a verb that has none are ignored
    assert!(parse("melee://v1/recap/x?sha256=zz&code=1").is_ok());
}

#[test]
fn sha256_shape() {
    assert!(Sha256::parse(H).is_ok());
    assert!(Sha256::parse(&H.to_uppercase()).is_ok());
    assert!(Sha256::parse(&H[..63]).is_err());
    assert!(Sha256::parse(&format!("{H}0")).is_err());
    assert!(Sha256::parse(&format!("{}g", &H[..63])).is_err());
    assert!(Sha256::parse(&format!(" {}", &H[..63])).is_err());
    assert_eq!(Sha256::parse(&H.to_uppercase()).unwrap().hex(), H);
    // a hash written percent-encoded is the same hash
    assert_eq!(ok(&format!("melee://v1/replay?sha256=%30{}", &H[1..])), ok(&format!("melee://v1/replay?sha256={H}")));
}

// ----- time

#[test]
fn time_to_frames() {
    assert_eq!(parse_time("1m23s"), Ok(83 * 60));
    assert_eq!(parse_time("83"), Ok(83 * 60));
    assert_eq!(parse_time("0"), Ok(0));
    assert_eq!(parse_time("90s"), Ok(5400));
    assert_eq!(parse_time("2m"), Ok(7200));
    assert_eq!(parse_time("1h"), Ok(216000));
    assert_eq!(parse_time("1h2m3s"), Ok((3600 + 120 + 3) * 60));
    assert_eq!(parse_time("1h3s"), Ok(3603 * 60));
    assert_eq!(parse_time("24h"), Ok(MAX_FRAME));
    assert_eq!(parse_time("86400"), Ok(MAX_FRAME));
    for t in ["", "m", "1x", "1m1h", "1s1m", "1m1m", "1.5s", "-1s", "+1s", "1 m", "1M", "24h1s", "86401", "1234567", "1234567s", "1m23", "h1"] {
        assert!(parse_time(t).is_err(), "{t:?}");
    }
    let Link::Replay { range, .. } = ok(&format!("melee://v1/replay?sha256={H}&t=1m23s&end=6000")) else { panic!() };
    assert_eq!(range, Range { start: Some(4980), end: Some(6000) });
    assert!(matches!(bad(&format!("melee://v1/replay?sha256={H}&t=1m&start=5")), Reject::Conflict(_)));
}

#[test]
fn frames() {
    assert_eq!(parse_frame("0"), Ok(0));
    assert_eq!(parse_frame("007"), Ok(7));
    assert_eq!(parse_frame(&MAX_FRAME.to_string()), Ok(MAX_FRAME));
    for f in ["", "-1", "+1", "1.0", "0x10", &(MAX_FRAME + 1).to_string(), "4294967296", "99999999999", " 1", "1e3"] {
        assert!(parse_frame(f).is_err(), "{f:?}");
    }
    assert!(matches!(bad(&format!("melee://v1/replay?sha256={H}&start=10&end=10")), Reject::Value(_)));
    assert!(matches!(bad(&format!("melee://v1/replay?sha256={H}&start=10&end=9")), Reject::Value(_)));
    let Link::Replay { range, .. } = ok(&format!("melee://v1/replay?sha256={H}&end=9")) else { panic!() };
    assert_eq!(range, Range { start: None, end: Some(9) });
}

// ----- percent-decoding

#[test]
fn percent_decoding() {
    assert_eq!(pct_decode("a%2Fb%2fc").unwrap(), "a/b/c", "hex digits of either case");
    assert_eq!(pct_decode("%C3%A9").unwrap(), "\u{e9}");
    assert_eq!(pct_decode("%2541").unwrap(), "%41", "decoded once, never twice");
    assert_eq!(pct_decode("a+b").unwrap(), "a+b");
    for (s, why) in [
        ("%", "truncated"),
        ("%2", "truncated"),
        ("%zz", "not hex"),
        ("%g0", "not hex"),
        ("%00", "NUL"),
        ("a%0Ab", "LF"),
        ("%0D", "CR"),
        ("%7F", "DEL"),
        ("%C2%85", "C1 control (NEL)"),
        ("%FF", "not UTF-8"),
        ("%C3", "truncated UTF-8"),
        ("%C0%AF", "overlong '/'"),
        ("%E0%80%AF", "overlong '/' (3 bytes)"),
        ("%F0%80%80%AF", "overlong '/' (4 bytes)"),
        ("%ED%A0%80", "a UTF-16 surrogate"),
        ("%F4%90%80%80", "above U+10FFFF"),
        ("%80", "a lone continuation byte"),
    ] {
        assert!(pct_decode(s).is_err(), "{s}: {why}");
    }
    assert!(pct_decode(&"a".repeat(MAX_VALUE)).is_ok());
    assert!(pct_decode(&"a".repeat(MAX_VALUE + 1)).is_err());
    assert!(pct_decode(&"%41".repeat(MAX_VALUE)).is_ok(), "the cap is on decoded bytes");
    assert!(pct_decode(&"%41".repeat(MAX_VALUE + 1)).is_err());
    // the same rules through a link
    assert!(matches!(bad("melee://v1/recap/a%00"), Reject::Syntax(_)));
    assert!(matches!(bad("melee://v1/recap/%C0%AF"), Reject::Syntax(_)));
    assert!(matches!(bad("melee://v1/spectate?code=%zz"), Reject::Syntax(_)));
    // valid UTF-8 that is not an id character is a bad value, not a crash
    assert!(matches!(bad("melee://v1/recap/%C3%A9"), Reject::Value(_)));
    // pct_encode round-trips
    for s in ["https://a.b/c d", "x:y", "\u{e9}%&=?#"] {
        assert_eq!(pct_decode(&pct_encode(s)).unwrap(), s);
    }
}

#[test]
fn raw_characters() {
    for s in [
        "melee://v1/recap/a b",
        "melee://v1/recap/a\tb",
        "melee://v1/recap/a\0b",
        "melee://v1/recap/a\nb",
        "melee://v1/recap/\u{e9}",
        "melee://v1/recap/a\"b",
        "melee://v1/recap/a<b",
        "melee://v1/recap/a\\b",
        "melee://v1/recap/a`b",
        "melee://v1/recap/a|b",
        "melee://v1/recap/a{b}",
        "melee://v1/recap/a^b",
        " melee://v1/recap/ab",
        "melee://v1/recap/ab\r\n",
    ] {
        assert_eq!(bad(s), Reject::BadChar, "{s:?}");
    }
}

// ----- caps

#[test]
fn length_caps() {
    // a value at the cap passes, one byte over fails
    let at = format!("melee://v1/replay?sha256={H}&pad={}", "a".repeat(MAX_VALUE));
    assert!(parse(&at).is_ok(), "unknown params are ignored, not decoded");
    let over = format!("melee://v1/recap/{}", "a".repeat(MAX_VALUE + 1));
    assert!(matches!(bad(&over), Reject::Syntax(_)));
    let session_over = format!("melee://v1/replay?session={}&game=1", "a".repeat(MAX_VALUE + 1));
    assert!(matches!(bad(&session_over), Reject::Syntax(_)));
    // the whole link: 2048 passes, 2049 fails (padded with an ignored parameter)
    let base = format!("melee://v1/replay?sha256={H}&pad=");
    let fill = |n: usize| format!("{base}{}", "a".repeat(n - base.len()));
    assert_eq!(fill(MAX_LINK).len(), MAX_LINK);
    assert!(parse(&fill(MAX_LINK)).is_ok());
    assert_eq!(bad(&fill(MAX_LINK + 1)), Reject::TooLong);
    assert_eq!(bad(&"x".repeat(1 << 20)), Reject::TooLong);
    // an encoded url over the value cap
    let long_url = format!("melee://v1/replay?url=https://a.com/{}", "b".repeat(MAX_VALUE));
    assert!(matches!(bad(&long_url), Reject::Syntax(_)));
}

// ----- flags

fn flags(s: &str) -> Result<Link, Reject> {
    from_flags(&s.split(' ').map(str::to_string).collect::<Vec<_>>())
}

#[test]
fn flags_build_the_same_links() {
    assert_eq!(flags(&format!("replay --sha256 {H} --start 600")), parse(&format!("melee://v1/replay?sha256={H}&start=600")));
    assert_eq!(flags(&format!("replay --sha256 {H} --t 1m23s --end 9000")), parse(&format!("melee://v1/replay?sha256={H}&t=1m23s&end=9000")));
    assert_eq!(flags("replay --url https://melee.rs/x.slp"), parse("melee://v1/replay?url=https%3A%2F%2Fmelee.rs%2Fx.slp"));
    assert_eq!(flags("replay --session abc --game 2 --tb 1"), parse("melee://v1/replay?session=abc&game=2&tb=1"));
    assert_eq!(flags("ladder --set mrs:42"), parse("melee://v1/ladder/set/mrs:42"));
    assert_eq!(flags("recap --share xyz"), parse("melee://v1/recap/xyz"));
    assert_eq!(flags("spectate --code AB-12"), parse("melee://v1/spectate?code=AB-12"));
    // the same rejections
    assert!(flags("spectate --code AB#12").is_err());
    assert!(flags("ladder --set startgg:1").is_err());
    assert!(flags("recap --share ../x").is_err());
    assert!(flags("replay --url file:///etc/passwd").is_err());
    // flags-only errors
    assert_eq!(flags("replay --bogus 1"), Err(Reject::Flag("--bogus".into())));
    assert_eq!(flags(&format!("replay {H}")), Err(Reject::Flag(H.into())));
    assert_eq!(flags("replay --sha256"), Err(Reject::Missing("a flag's value")));
    assert!(matches!(flags("recap --share a --share b"), Err(Reject::Conflict(_))));
    assert_eq!(flags("eject --x 1"), Err(Reject::Verb));
    assert_eq!(from_flags(&[]), Err(Reject::Verb));
    assert!(from_flags(&["recap".into(), "--share".into(), "a\nb".into()]).is_err());
    assert!(from_flags(&["recap".into(), "--share".into(), "a".repeat(300)]).is_err());
}

#[test]
fn describe_names_who_and_what() {
    let l = parse("melee://v1/replay?url=https%3A%2F%2Fexample.com%2Fa.slp").unwrap();
    assert!(l.describe().contains("example.com"));
    let l = parse("melee://v1/ladder/set/mrs:77").unwrap();
    assert!(l.describe().contains("melee.rs") && l.describe().contains("77"));
}

#[test]
fn rate_limit_one_per_second() {
    let t0 = std::time::Instant::now();
    let mut r = RateLimit::default();
    assert!(r.allow(t0));
    assert!(!r.allow(t0));
    assert!(!r.allow(t0 + std::time::Duration::from_millis(999)));
    assert!(r.allow(t0 + std::time::Duration::from_millis(1000)));
    assert!(!r.allow(t0 + std::time::Duration::from_millis(1500)));
    assert!(r.allow(t0 + std::time::Duration::from_millis(2001)));
}

// ----- fuzz

/// xorshift64*: a fixed-seed generator (no dependency), so a failure reproduces from its seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const SEEDS: &[&str] = &[
    "melee://v1/replay?sha256=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef&start=600&end=1200",
    "melee://v1/replay?session=mode.ranked-2024-07-12T00:52:30.56-0&game=2&tb=1&t=1m23s",
    "melee://v1/replay?url=https%3A%2F%2Fmelee.rs%2Fr%2Fabc.slp&sha256=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "melee://v1/ladder/set/mrs:12345",
    "melee://v1/recap/AbC_12-x",
    "melee://v1/spectate?code=ABCD-123",
    "melee://v1/x-acme/foo?bar=1",
];

/// Pieces a mutation splices in: the characters and tokens the parser branches on.
const TOKENS: &[&str] = &[
    "%", "%0", "%00", "%2F", "%2f", "%2E%2E", "%C0%AF", "%FF", "%E9", "%C3%A9", "%23", "#", "/", "//", "?", "&", "=", ":", "-", "..", ".", "+",
    " ", "\0", "\u{e9}", "v1", "v2", "x-", "replay", "ladder", "set", "recap", "spectate", "sha256=", "url=", "code=", "start=", "end=", "t=",
    "session=", "game=", "tb=", "mrs:", "startgg:", "https://", "http://", "@", "melee.rs", "127.0.0.1", "1m23s", "4294967296", "\\",
];

fn mutate(r: &mut Rng, s: &str) -> String {
    let mut b: Vec<u8> = s.as_bytes().to_vec();
    for _ in 0..1 + r.below(4) {
        let at = if b.is_empty() { 0 } else { r.below(b.len() + 1) };
        match r.below(6) {
            0 if !b.is_empty() => {
                let k = r.below(b.len());
                b.remove(k);
            }
            1 if !b.is_empty() => {
                let k = r.below(b.len());
                b[k] = r.next() as u8;
            }
            2 => {
                let t = TOKENS[r.below(TOKENS.len())];
                b.splice(at..at, t.bytes());
            }
            3 if !b.is_empty() => {
                // duplicate a slice (repeated params, long values)
                let a = r.below(b.len());
                let e = (a + 1 + r.below(64)).min(b.len());
                let dup: Vec<u8> = b[a..e].repeat(1 + r.below(40));
                b.splice(at..at, dup);
            }
            4 => b.insert(at, r.below(128) as u8),
            _ => {
                let k = r.below(b.len() + 1);
                b.truncate(k);
            }
        }
    }
    // the parser takes &str: invalid UTF-8 from a mutation is replaced, as an OS argument would be
    String::from_utf8_lossy(&b).into_owned()
}

/// What every accepted link must satisfy, whatever input made it.
fn check_invariants(input: &str, l: &Link) {
    assert!(input.len() <= MAX_LINK);
    let uri = l.to_uri();
    assert!(uri.len() <= MAX_LINK * 2, "{uri}");
    assert_eq!(parse(&uri).as_ref(), Ok(l), "round trip of {input:?} via {uri}");
    assert!(uri.bytes().all(|c| c.is_ascii_graphic()));
    let field_ok = |s: &str| !s.is_empty() && s.len() <= MAX_VALUE && !s.chars().any(char::is_control) && !s.contains("..") && !s.contains('/') && !s.contains('\\');
    match l {
        Link::Replay { sel: ReplaySel::Game(g), range } => {
            assert!(field_ok(g.session()));
            assert!(g.game >= 1);
            assert!(range.start.unwrap_or(0) <= MAX_FRAME && range.end.unwrap_or(0) <= MAX_FRAME);
        }
        Link::Replay { range, .. } => assert!(range.start.unwrap_or(0) <= MAX_FRAME && range.end.unwrap_or(0) <= MAX_FRAME),
        Link::ReplayDownload { url, .. } => {
            assert!(url.as_string().starts_with("https://"));
            assert!(!url.host().contains(['@', '/', ':', '?', '#']));
            assert!(url.host().contains('.'));
            assert!(!url.path().contains(['?', '#', '\\']));
            assert!(!url.path().split('/').any(|s| s == ".."));
        }
        Link::LadderSet(s) => {
            assert_eq!(s.provider, Provider::Mrs);
            assert!(field_ok(s.id()));
        }
        Link::Recap(s) => assert!(field_ok(s.as_str())),
        Link::Spectate(c) => {
            let d = c.display();
            assert!(d.len() <= 9 && d.contains('#'));
        }
    }
}

/// The bounded fuzz run of `cargo test`: MELEE_LINKS_FUZZ_ITERS (default 100,000) mutated links from fixed seeds,
/// plus random bytes. No input may panic; every accepted one keeps the invariants. MELEE_LINKS_FUZZ_SEED picks the seed.
#[test]
fn fuzz_parser() {
    let iters: u64 = std::env::var("MELEE_LINKS_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    let seed: u64 = std::env::var("MELEE_LINKS_FUZZ_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0x6d65_6c65_652d_6c6b);
    let mut r = Rng(seed | 1);
    let (mut accepted, mut rejected) = (0u64, 0u64);
    let mut corpus: Vec<String> = SEEDS.iter().map(|s| s.to_string()).collect();
    for i in 0..iters {
        let input = if i % 16 == 15 {
            let n = r.below(80);
            String::from_utf8_lossy(&(0..n).map(|_| r.next() as u8).collect::<Vec<u8>>()).into_owned()
        } else {
            let base = corpus[r.below(corpus.len())].clone();
            mutate(&mut r, &base)
        };
        match std::panic::catch_unwind(|| parse(&input)) {
            Ok(Ok(l)) => {
                check_invariants(&input, &l);
                accepted += 1;
                // accepted inputs seed later mutations (a cheap coverage feedback), the corpus stays bounded
                if corpus.len() < 512 {
                    corpus.push(input.clone());
                }
            }
            Ok(Err(_)) => rejected += 1,
            Err(_) => panic!("parse panicked on {input:?} (seed {seed}, iteration {i})"),
        }
        // the flags path over the same pieces
        let words: Vec<String> = input.split(['?', '&', '=']).take(8).map(str::to_string).collect();
        let _ = from_flags(&words);
    }
    eprintln!("fuzz_parser: {iters} inputs, {accepted} accepted, {rejected} rejected (seed {seed:#x})");
    assert!(accepted > 0 && rejected > 0);
}
