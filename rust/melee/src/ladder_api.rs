//! The melee.rs ladder API: moved to the `melee_ladder` crate (`melee_ladder::api`, shared with the melee.rs plugin);
//! re-exported here at its old path. The melee:// screens' paths stay here: they are made from the link types.
pub use melee_ladder::api::*;

pub fn recap_path(id: &melee_links::ShareId) -> String {
    format!("/ladder/api/recaps/{}", id.as_str())
}

pub fn set_path(s: &melee_links::SetRef) -> String {
    format!("/ladder/api/sets/{}", s.id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_paths() {
        assert_eq!(recap_path(&melee_links::ShareId::parse("Ab_9-x").unwrap()), "/ladder/api/recaps/Ab_9-x");
        assert_eq!(set_path(&melee_links::SetRef::parse("mrs:x1_y").unwrap()), "/ladder/api/sets/x1_y");
    }

    /// melee_ladder carries copies of engine-side helpers (it may not depend on the engine): each must still be the
    /// game's own, byte for byte (inlimits, https) or in what it does (Json, quote, b64, the config dir, CODE_MAX).
    #[test]
    fn melee_ladder_copies_agree() {
        assert_eq!(include_str!("../../melee_ladder/src/inlimits.rs"), include_str!("../../melee_core/src/inlimits.rs"), "melee_ladder/src/inlimits.rs is a copy of melee_core's");
        assert_eq!(include_str!("../../melee_ladder/src/https.rs"), include_str!("../../melee_net/src/https.rs"), "melee_ladder/src/https.rs is a copy of melee_net's");
        use melee_ladder::json as lj;
        use melee_net::slippi_mm as mm;
        let docs = [
            r#"{"a":[1,-2.5e1,true,null,{}],"b":"x\"\u00e9\n\t\\","c":{"d":[[]]}}"#,
            "[1,]",
            "{\"a\":1} x",
            "  \"s\"  ",
            "[1 2]",
            "-0.0e+3",
            "\"\\ud83d\"",
            &format!("{}1{}", "[".repeat(63), "]".repeat(63)),
            &format!("{}1{}", "[".repeat(64), "]".repeat(64)),
        ];
        for d in docs {
            assert_eq!(format!("{:?}", lj::Json::parse(d)), format!("{:?}", mm::Json::parse(d)), "{d}");
        }
        for s in ["", "a\"b\\c\u{1}\u{1f}é", "\n"] {
            assert_eq!(lj::quote(s), mm::quote(s));
        }
        for d in [&b""[..], b"f", b"fo", b"foo", &[0xfb, 0xff, 0x00, 0x10]] {
            assert_eq!(lj::b64(d), melee_net::yougame_relay::b64(d));
        }
        assert_eq!(melee_ladder::home::dir(), crate::data_home::dir());
        assert_eq!(melee_ladder::home::config_base(), crate::data_home::config_base());
        assert_eq!(melee_ladder::queue::CODE_MAX, melee_modes::tu::slippi_online::CODE_MAX);
    }
}
