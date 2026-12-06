//! `Player::playback_seed`: the seed `play --replay` / `golden --slp` / `clip` force each frame. On the first frame of an
//! offline replay with a Frame Start event it is that event's seed (the RNG after the stage load), not the Game Start
//! seed `resync_seed` answers there (gw_Replay_ResyncSeed, pinned by the player oracle); every later frame it is
//! `resync_seed`'s. Forcing the Game Start seed on frame -123 wound the RNG back over the stage load's draws, and Dream
//! Land's Whispy (first wait drawn on that frame) then desynced our own CPU recordings.
use melee_data::player::{Env, Player};
use melee_data::replay::FIRST_FRAME;

fn player(file: &str) -> Player {
    let path = format!("{}/tests/data/slp/{file}", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(&path).unwrap();
    let mut p = Player::new(Env { resync: true, ..Default::default() });
    p.load_slp(&path, &data, false);
    assert!(p.active, "{file} loads");
    // the VS scene's match start (gw_Replay_ApplyMatch) arms playback, as the player oracle drives it
    let mut mbuf = vec![0u8; 0x138 + 16];
    p.apply_match(&mut mbuf, &mut |_| 0);
    p
}

#[test]
fn offline_first_frame_forces_the_frame_start_seed() {
    let mut p = player("ctl_ok.slp");
    assert!(!p.r.online && p.r.fs_has[0], "an offline replay with a Frame Start event");
    assert_ne!(p.r.seed, p.r.fs_seed[0], "the fixture's Game Start and first Frame Start seeds differ");
    assert_eq!(p.tick(), FIRST_FRAME);
    assert_eq!(p.resync_seed(), p.r.seed, "gw_Replay_ResyncSeed keeps the C's answer");
    assert_eq!(p.playback_seed(), p.r.fs_seed[0]);
    // later frames: unchanged
    for _ in 0..30 {
        let f = p.tick();
        if f > p.r.last {
            break;
        }
        assert_eq!(p.playback_seed(), p.resync_seed(), "frame {f}");
    }
}
