//! The engine (consolidation plan 1.1, step 6): boots the game's own libraries on the host and runs the scene
//! loop one `gm_801A4D34` iteration at a time. No game logic here: `main`'s order of calls (gmmain.c, TARGET_PC),
//! `gm_801A4BD4` / `gm_801A4D34_begin` / `gm_801A4D34_tick` from `melee_modes::tu::gmscene`, and the pad feed.

use crate::gcm::Gcm;
use crate::host::Host;
use core::ffi::c_void;
use melee_modes::tu::{gm_1A3F, gmmain, gmmain_lib, gmscene};
use melee_platform::PadSystem;
use melee_runtime::tu::{controller, initialize};
use melee_types::{GameSceneInfo, PADStatus};

/// The pad source `PADRead` reads (a hook is a plain `fn`, so the system is a global like the C's SI registers).
static mut PADS: Option<PadSystem> = None;

/// A scripted pad source (the golden harness's `pad_fixed.lua` cycles): `(tick, port) -> PADStatus`. It stands in for
/// the Lua pad of the C golden run, i.e. it replaces what `PADRead` returns, before the game's own `HSD_PadRenewStatus`.
type PadFeed = Box<dyn Fn(u32, usize) -> PADStatus>;
static mut PAD_FEED: Option<PadFeed> = None;
/// The tick the next `PADRead` belongs to (the engine's frame counter).
static mut FEED_TICK: u32 = 0;
/// Inputs for the next tick set by a rollback session (wins over the feed). A plain static: a load restores it.
static mut DIRECT_PADS: Option<[PADStatus; 4]> = None;

fn pad_read(st: *mut PADStatus) -> u32 {
    unsafe {
        let arr = &mut *(st as *mut [PADStatus; 4]);
        let r = match PADS.as_mut() {
            Some(p) => p.read(arr),
            None => 0,
        };
        if let Some(d) = DIRECT_PADS {
            *arr = d;
        } else if let Some(f) = PAD_FEED.as_ref() {
            for (port, slot) in arr.iter_mut().enumerate() {
                *slot = f(FEED_TICK, port);
            }
        }
        r
    }
}

/// `MELEE_RAND_TRACE=<file>`: one line per `HSD_Rand*` draw (`frame draw# stream callers...`), for finding where the
/// engine's draw sequence leaves the C build's (the golden `seed` column counts them).
static mut RAND_TRACE: Option<std::fs::File> = None;
static mut RAND_FRAME: i32 = -1;
static mut RAND_N: u32 = 0;

fn rand_trace(_seed: u32, stream: i32) {
    use std::io::Write;
    unsafe {
        RAND_N += 1;
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let mut names: Vec<&str> = Vec::new();
        for l in bt.lines() {
            let l = l.trim();
            if let Some((_, rest)) = l.split_once(": ") {
                if rest.starts_with("melee_") && !rest.contains("random::") && !rest.contains("rand_trace") && !rest.contains("ext::") {
                    names.push(rest.trim_start_matches("melee_"));
                }
            }
        }
        names.truncate(std::env::var("MELEE_RAND_TRACE_DEPTH").ok().and_then(|s| s.parse().ok()).unwrap_or(6));
        if let Some(f) = (&raw mut RAND_TRACE).as_mut().and_then(|f| f.as_mut()) {
            let _ = writeln!(f, "{} {} s{} {:08x} {}", RAND_FRAME, RAND_N, stream, _seed, names.join(" < "));
        }
    }
}

pub struct Engine {
    /// Frames ticked since `begin_scene`.
    pub frames: u32,
    /// The scene's `GameSceneInfo` (null: an empty scene, which is all step 6 runs).
    pub info: *mut GameSceneInfo,
    pub on_frame: Option<unsafe extern "C" fn()>,
    /// `gm_801A4D34_tick` returned false (the scene ended).
    pub ended: bool,
    /// The VS scene `boot_vs` / `next_vs` entered (`gm_801A4014_enter`), left again by `leave_scene`.
    run: Option<gm_1A3F::SceneRun>,
}

impl Engine {
    /// Host, link layer, host seams, the libraries `main` brings up (heap, pad, gmMainLib), then the scene
    /// setup `gm_801A4BD4` (which runs the real `HSD_GObjInit`) and the loop's pre-loop part.
    pub fn boot(disc: Gcm, mem_size: usize, pads: PadSystem) -> Result<Engine, String> {
        Self::boot_host(disc, mem_size, pads)?;
        unsafe {
            gmscene::gm_801A4BD4();
            gmscene::gm_801A4D34_begin(core::ptr::null_mut());
        }
        Ok(Engine { frames: 0, info: core::ptr::null_mut(), on_frame: None, ended: false, run: None })
    }

    /// Step 7: boot the host, then start the VS mode the way `main` -> `gm_801A4510` -> `runGameMode` -> `gm_801A4014` does
    /// (the VS mode's `on_load` seeds the match from `scn`, entry state 2 = the match), up to the first scene tick.
    pub fn boot_vs(disc: Gcm, mem_size: usize, pads: PadSystem, scn: crate::scenario::Scenario) -> Result<Engine, String> {
        let _scope = crate::arena::GameScope::enter();
        Self::boot_host(disc, mem_size, pads)?;
        // VS, or Geno's LAB (mode=lab: its own mode row, VS's machinery, gm_Mode_Lab_OnLoad seeds it from the scene)
        let boot_mode = if scn.game_mode >= 0 { scn.game_mode as u8 } else { melee_types::GM_VS as u8 };
        crate::scenario::install(scn);
        unsafe {
            // The C boot runs the memory-card scene on a fresh save before the menus: `gmMainLib_8015F600(1, 0)` draws one
            // `HSD_Randi` (`Toy_80305058(2, 0x63, 0, 100.0f)` picks the new trophy). The golden seed, and every later draw
            // (grLast's sway rates, the item spawner), depend on that one RNG step. The trophy tables (ty, `Toy_803124BC`)
            // are not loaded on the engine path yet, so only the draw is made (the selected id is unused for the hash).
            let _ = melee_runtime::tu::random::global::HSD_Rand();
            gm_1A3F::gm_801A4510_init(Some(boot_mode));
            let mode = gm_1A3F::runGameMode_load(boot_mode);
            eprintln!("vs mode {:p} kind {} states {:p} curr_state {}", mode, (*mode).kind, (*mode).states, gm_1A3F::state_machine.routing.curr_state_id);
            { let mut j = 0; while j < 12 { let st = (*mode).states.add(j); eprintln!("  state[{j}] id {}", (*st).id); if (*st).id == 0xFF { break; } j += 1; } }
            let run = gm_1A3F::gm_801A4014_enter(mode);
            gmscene::gm_801A4D34_begin(run.info);
            // Diagnostic: draws the C makes before frame 0 that belong to subsystems the engine has not taken over yet
            // (the memory-card scene's trophy pick, the stage init: grLast 4 + the BGM pick). Only their COUNT matters
            // to the particle system's draws, so the seed column can be checked before those steps land.
            if let Some(n) = std::env::var("MELEE_ENGINE_PRE_DRAWS").ok().and_then(|v| v.parse::<u32>().ok()) {
                for _ in 0..n {
                    melee_runtime::tu::random::global::state().rand();
                }
            }
            Ok(Engine { frames: 0, info: run.info, on_frame: run.frame_fn, ended: false, run: Some(run) })
        }
    }

    /// Leave the current scene the way `gm_801A4014` does after its loop: a scene still running is told to end
    /// (`gm_80479D58.unk_C`, what a scene sets itself), then the loop's teardown (`gm_801A4D34_end`) and the
    /// scene's and state's `on_exit`s (`gm_801A4014_leave`). Idempotent.
    pub fn leave_scene(&mut self) {
        let Some(run) = self.run.take() else { return };
        let _scope = crate::arena::GameScope::enter();
        unsafe {
            if gmscene::gm_80479D58.unk_C == 0 {
                gmscene::gm_80479D58.unk_C = 1;
            }
            gmscene::gm_801A4D34_end();
            gm_1A3F::gm_801A4014_leave(run);
        }
        self.ended = true;
    }

    /// Leave whatever scene is running and enter `mode` (the settings overlay's "Return to main menu"): the scene's and
    /// its state's exits run (`gm_801A4014_leave`), then the mode's unload (runGameMode's tail), then `mode`'s load and
    /// its first scene, as `tick_modes` enters one, with the routing forced (no `gmFrontend_Route`, no results screen).
    /// Not the retail soft reset (`gmMainLib_8046B0F0` resetting): that one checks the disc and reboots to GM_BOOT.
    /// Offline harness action only.
    pub fn goto_mode(&mut self, mode: u8) {
        let _scope = crate::arena::GameScope::enter();
        unsafe {
            let sm = &raw mut gm_1A3F::state_machine;
            // The movie player's disc reads complete a frame later ([`crate::dvd::run_deferred_completions`], once per
            // frame after the alarms); its stop (`lbMthp_8001F800`, the opening's exit) spins until the read in flight
            // completes. Called from inside a tick, that completion never came: the MELEE_BOOT_MENU relaunch ("Return
            // to main menu" from a Slippi match) hung at tick 4, the opening, with its window unpumped until Windows
            // killed it. The bytes are already copied; only the callbacks are owed. A completion may queue the next
            // read of the ring (its copy is immediate too), so run them until none are left (bounded).
            for _ in 0..64 {
                if !crate::dvd::has_deferred_completions() {
                    break;
                }
                crate::dvd::run_deferred_completions();
            }
            if let Some(run) = self.run.take() {
                gmscene::gm_801A4D34_end();
                gm_1A3F::gm_801A4014_leave(run);
            }
            if !LOOP_MODE.is_null() && !core::mem::take(&mut OVERRIDE_ACTIVE) {
                if let Some(f) = (*LOOP_MODE).on_unload {
                    f();
                }
            }
            (*sm).routing.prev_mode = (*sm).routing.curr_mode;
            (*sm).routing.curr_mode = mode;
            (*sm).routing.pending_mode = mode;
            LOOP_MODE = gm_1A3F::runGameMode_load(mode);
            let run = gm_1A3F::gm_801A4014_enter(LOOP_MODE);
            gmscene::gm_801A4D34_begin(run.info);
            self.frames = 0;
            self.info = run.info;
            self.on_frame = run.frame_fn;
            self.ended = false;
            self.run = Some(run);
        }
    }

    /// The next VS match in the same process, as the C mode loop starts one after the results (`runGameMode(GM_VS)`
    /// -> the mode's `on_load` -> `SceneLaunch_SeedVs`, entry state 2 = the match): the host, the link table and the
    /// libraries `main` brought up stay; the scene setup (`gm_801A4BD4`: GObj and heap init) runs again.
    pub fn next_vs(&mut self, scn: crate::scenario::Scenario) -> Result<(), String> {
        self.leave_scene();
        let _scope = crate::arena::GameScope::enter();
        unsafe { crate::archive::RECLAIM = std::env::var_os("MELEE_NO_RECLAIM").is_none() };
        crate::scenario::install(scn);
        unsafe {
            let mode = gm_1A3F::runGameMode_load(melee_types::GM_VS as u8);
            let run = gm_1A3F::gm_801A4014_enter(mode);
            gmscene::gm_801A4D34_begin(run.info);
            self.frames = 0;
            self.info = run.info;
            self.on_frame = run.frame_fn;
            self.ended = false;
            self.run = Some(run);
        }
        Ok(())
    }

    fn boot_host(mut disc: Gcm, mem_size: usize, pads: PadSystem) -> Result<(), String> {
        crate::crash::install();
        crate::hwwatch::install();
        // The SIS text renderer's default glyph atlas (`HSD_SisLib_FontAtlas`, main.dol 0x8040CD40, 287 glyphs of 0x200
        // bytes): dynamic text (the Pokemon Stadium screen's names and time, ...) draws its glyphs from it. Render data
        // only; a disc without it leaves the pointer null (those glyphs then draw untextured).
        if let Ok(atlas) = disc.dol_bytes(0x8040_CD40, 0x23E00) {
            unsafe {
                let leaked: &'static [u8] = Box::leak(atlas.into_boxed_slice());
                melee_runtime::tu::sislib_font::HSD_SisLib_FontAtlas = leaked.as_ptr() as *const _;
                crate::gxbridge::register_host_range(leaked.as_ptr(), leaked.len());
            }
        }
        Host::boot(disc, mem_size)?;
        crate::heap24::install(); // MELEE_HEAP24: the 24 MB GameCube capacity check (off: nothing)
        // tag pairs (rust/mods/tag_fighter): MELEE_TAG_PARTNER="marth" (port 1) or "marth,sheik,,falco" (ports 1-4)
        if let Ok(v) = std::env::var("MELEE_TAG_PARTNER") {
            for (i, name) in v.split(',').take(4).enumerate() {
                let n = name.trim().to_ascii_lowercase();
                if n.is_empty() || n == "none" { continue; }
                match crate::scenario::ckind_by_name(&n) {
                    Some(ck) => unsafe { melee_fighter::tu::player::TAG_PARTNER_CK[i] = ck as i8 },
                    None => eprintln!("tag: MELEE_TAG_PARTNER: unknown character {n:?} for port {}", i + 1),
                }
            }
        }
        unsafe {
            melee_runtime::tu::gobj_native::HEADLESS_RENDER = std::env::var_os("MELEE_ENGINE_HEADLESS").is_some();
            // The C golden recordings ran in the default 1920x1080 window with widescreen on in the match scenes:
            // `gw_view_projection_scale(16/9, wide)` = aspect * (60/73) scales every perspective camera's aspect, which
            // reaches the simulation through Camera_LogicToScreen (offscreen flags) and the stage Display procs
            // (Stadium's nametag placement). A window that is actually drawn keeps 4:3 (the seam default).
            // A run with a session sim view (every play run; slpcheck / golden --slp of a recording that names one)
            // takes the view hooks (view.rs): the session's aspect, never the window's.
            if (!RENDER || melee_runtime::tu::gobj_native::HEADLESS_RENDER) && !PLAY_VIEW && crate::view::sim_view().is_none() {
                if std::env::var_os("MELEE_ENGINE_NO_WIDE").is_none() {
                    // `MELEE_ENGINE_WIDE_ASPECT=W:H` (or a float): another window shape for this fixed scale, for the
                    // window-shape audit's A/B runs (logic must not read it; notes/regress-set.md "aspect audit").
                    let aspect: f32 = std::env::var("MELEE_ENGINE_WIDE_ASPECT")
                        .ok()
                        .and_then(|v| match v.split_once(':') {
                            Some((w, h)) => Some(w.trim().parse::<f32>().ok()? / h.trim().parse::<f32>().ok()?),
                            None => v.trim().parse::<f32>().ok(),
                        })
                        .filter(|a| a.is_finite() && *a > 0.0)
                        .unwrap_or(1920.0f32 / 1080.0f32);
                    let scale: f32 = aspect * (60.0f32 / 73.0f32);
                    melee_runtime::tu::cobj::ext::hook::View_ProjectionScaleBits = Some(WIDE_SCALE_BITS_FN);
                    WIDE_SCALE_BITS = scale.to_bits() as i32;
                }
            } else {
                // the session's sim view (view.rs; 4:3 unless the camera widescreen mode or a recording says otherwise)
                if crate::view::sim_view().is_none() {
                    crate::view::set_sim_view(crate::view::local_sim_view());
                }
                crate::view::install();
            }
            // render draws (particle generators created while drawing) use the private render seed, not the logic stream
            melee_runtime::tu::gobj_native::HSD_RandRenderBegin = Some(melee_runtime::tu::random::global::HSD_RandRenderBegin);
            melee_runtime::tu::gobj_native::HSD_RandRenderEnd = Some(melee_runtime::tu::random::global::HSD_RandRenderEnd);
            // GXProject is pure math whose result reaches the simulation (Camera_LogicToScreen -> the fighters' offscreen flag):
            // the SDK function, owned by the gx shim.
            melee_runtime::tu::lbvector::ext::hook::GXProject = Some(|x, y, z, mtx, pm, vp, sx, sy, sz| unsafe {
                let (a, b, c) = melee_gx::shim::gx_project(x, y, z, &*(mtx as *const [[f32; 4]; 3]), &*(pm as *const [f32; 7]), &*(vp as *const [f32; 6]));
                *sx = a;
                *sy = b;
                *sz = c;
            });
            melee_modes::tu::gmscene::ext::FRAME_POST = Some(|| unsafe {
                FRAME_ROW = Some(Engine::compute_row());
                if CAPTURE_FRAME == RAND_FRAME as i64 { CAPTURED = Some(Engine::capture_now()); }
                if let Some(f) = FRAME_POST_HOOK { f(); }
            });
            // the retail draw callbacks always run (headless too: they have simulation-visible effects, gobj_native::HEADLESS_RENDER);
            // whatever they reach that draws answers zero
            melee_core::ct::RENDER_STUB.store(true, core::sync::atomic::Ordering::Relaxed);
            melee_runtime::tu::particle::CMD_STREAM_BIG_ENDIAN = true;
            melee_items::tu::itmaterial::it_mobj_static_init(); // the C data initialiser of the item material class
            
        }
        crate::workers::warm(); // the asset replay's pool threads, made before any timed frame
        melee_link::install();
        melee_link::install_retail();
        unsafe { melee_runtime::tu::generator::GEN_TRACE = std::env::var_os("MELEE_PS_TRACE").is_some(); }
        // wasm code mods (MELEE_WASM_MODS, off by default; notes/modhost.md). Inside the GameScope: the host lives in
        // the arena, so the snapshots roll its state back with the game's.
        melee_modhost::install_from_env().map_err(|e| format!("modhost: {e}"))?;
        if let Some(path) = std::env::var_os("MELEE_RAND_TRACE") {
            unsafe {
                RAND_TRACE = std::fs::File::create(path).ok();
                melee_runtime::tu::random::global::state().trace = Some(rand_trace);
            }
        }
        crate::cdata::install_cdata();
        crate::install();
        // every archive goes through the bounds-checked host parser; the raw C-style parse is never the fallback
        if unsafe { melee_runtime::tu::archive::host_parse.is_none() } {
            eprintln!("engine: the archive host parser is not installed; stopping");
            std::process::abort();
        }
        unsafe {
            PADS = Some(pads);
            controller::ext::hook::PADRead = Some(pad_read);
            controller::ext::hook::PADInit = Some(|| 1);
            controller::ext::hook::PADReset = Some(|_| 1);
            controller::ext::hook::PADRecalibrate = Some(|_| 1);
            controller::ext::hook::OSGetResetSwitchState = Some(|| 0);
            controller::ext::hook::OSDisableInterrupts = Some(crate::dvd::OSDisableInterrupts);
            controller::ext::hook::OSRestoreInterrupts = Some(crate::dvd::OSRestoreInterrupts);

            // rumble (baselib/rumble.c) is host output: the motor command goes nowhere, the interrupt calls are the flat ones
            // the motor command goes to the pad that port is read from (PadSystem::control_motor): output only, silent in a
            // rollback re-simulation and in the Lab's silent frames
            melee_runtime::tu::rumble::ext::hook::PADControlMotor = Some(|chan, cmd| {
                let resim = crate::geno_host::net_resimulating() || crate::snap_host::resimulating();
                if let Some(p) = (*std::ptr::addr_of_mut!(PADS)).as_mut() {
                    p.control_motor(chan as usize, cmd, resim);
                }
            });
            melee_runtime::tu::rumble::ext::hook::OSDisableInterrupts = Some(crate::dvd::OSDisableInterrupts);
            melee_runtime::tu::rumble::ext::hook::OSRestoreInterrupts = Some(crate::dvd::OSRestoreInterrupts);
            crate::seams::install();
            // the render pass draws into melee_gx unless the run is headless (MELEE_ENGINE_HEADLESS): then the GX hooks answer nothing
            // no GX bridge, no presented frame: the display walk may drop the work whose output nobody sees
            // (melee_runtime::tu::pobj::DISCARD_HEADLESS; MELEE_DISPLAY_FULL=1 keeps all of it, for A/B checks)
            melee_runtime::tu::pobj::DISCARD_HEADLESS = !(RENDER && !melee_runtime::tu::gobj_native::HEADLESS_RENDER);
            melee_runtime::tu::pobj::DISCARD_OFF = std::env::var_os("MELEE_DISPLAY_FULL").is_some();
            if RENDER && !melee_runtime::tu::gobj_native::HEADLESS_RENDER {
                crate::gxbridge_gen::install_gx();
                // the body-group tint appends its stage after however many the material really set (not just HSD's committed count),
                // with a konst register none of them selects
                unsafe { melee_runtime::tu::dobj::hsd::GX_NUM_TEV = Some(|| { let s = crate::gxbridge::shim(); (s.ind.num_tev, s.gx.tev_kregs_used(s.ind.num_tev)) }) };
                // render-only pose tags for frame interpolation (melee_runtime pose_capture; off unless the presenter asks)
                melee_runtime::pose_capture::TAG = Some(|s, t| crate::gxbridge::shim().gx.pose_tag(s, t));
                melee_runtime::pose_capture::CAMERA = Some(|c| crate::gxbridge::shim().gx.pose_cam(c));
                // silhouette mode (MELEE_SILHOUETTE=1, render-only): the fighter callbacks mark their model draws by port
                if melee_gx::silhouette::Silhouette::on() {
                    melee_fighter::tu::ftdrawcommon::SILHOUETTE_CLASS = Some(|c| crate::gxbridge::shim().gx.draw_class(c));
                    melee_runtime::tu::gobj::RENDER_GOBJ_CLASS = Some(|k| crate::gxbridge::shim().gx.draw_class(melee_gx::silhouette::gobj_class(k)));
                }
                // the PC matrix palette (pobj.c geno_pal_pobj_v1, a mod's `engine.pobj_palette`): Aurora's LOAD_PALETTE
                melee_runtime::tu::pobj::native::ext::hook::GXAuroraLoadPalette = Some(|n, k, d| unsafe { crate::gxbridge::GXAuroraLoadPalette(n, k, d) });
                melee_runtime::tu::pobj::native::ext::hook::GXAuroraEndPalette = Some(crate::gxbridge::GXAuroraEndPalette);
            }
            crate::geno_host::install();
            crate::fighter_controls::install();
            crate::geno_host::install_define();
            crate::geno_host::install_callees();
            crate::mex_host::install(); // an m-ex disc's MxDt.dat (ACE): fighter slots, sound banks, effects, stage tables
            crate::geno_host::rebind_kinds();
            melee_modes::tu::geno_game::ext::hook::Geno_ScriptAddressValid = Some(|a, b| (a != 0 && b != 0 && a.checked_add(b).is_some() && a & 3 == 0) as i32);
            crate::seams_gen::install_gen();
            // the THP decoder's locked cache (the movies): the C build's shim_misc.c gw_LCStoreData / gw_LCQueueWait
            {
                use melee_runtime::tu::THPDec::ext as thp;
                if thp::LCStoreData_HOOK.is_none() {
                    thp::LCStoreData_HOOK = Some(|d, s, n| { core::ptr::copy(s as *const u8, d as *mut u8, n as usize); 0 });
                }
                // DCZeroRange (dcbz) zeroes the lines: THPVideoDecode clears its work prefix with it, and the generated
                // no-op left last movie's / last frame's tables there (MvHowto crashed in __THPHuffDecodePC on them)
                thp::DCZeroRange_HOOK = Some(|p, n| core::ptr::write_bytes(p as *mut u8, 0, n as usize));
                if thp::LCQueueWait_HOOK.is_none() {
                    thp::LCQueueWait_HOOK = Some(|_| ());
                }
            }
            // the gmtou_ext! stubs (the title, the tournament screens) call by name: the same table as EXT_FALLBACK
            if melee_modes::tu::gmtoulib::hook::HOOK.is_none() {
                melee_modes::tu::gmtoulib::hook::HOOK = Some(crate::seams_gen::ext_fallback);
            }
            if let Some(f) = POST_LINK { f(); }
            gmmain_lib::gmMainLib_init_statics();
            melee_runtime::tu::perf::__OSBusClock = 162_000_000; // OS_BUS_CLOCK (low memory 0xF8 on a GameCube)
            initialize::HSD_OSInit();
            // *HSD_RandSeedPtr = InitialSeed() (MELEE_TEST_SEED=12345 for the goldens)
            melee_runtime::tu::random::global::state().set_logic_seed(
                std::env::var("MELEE_TEST_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(12345),
            );
            // lb_80019AAC(&gmMain_8015FD24): pad library setup and the sampling period
            melee_modes::tu::lb_0195::lb_80019AAC(Some(gmmain_pad_setup));
            // the rest of `main` after the pad setup (gm/gmmain.c)
            melee_items::tu::dbitem::db_ItemAndPokemonMenu.ItemSpawnsEnabled = 1; // db_EnableItemSpawns() in `main`
            melee_runtime::tu::lbmemory::lbMemory_8001564C();
            melee_runtime::tu::lbheap::lbHeap_80015F3C();
            melee_runtime::tu::lbdvd::lbDvd_80018F68();
            melee_runtime::tu::lbarq::lbArq_80014D2C();
            melee_runtime::tu::lbcardnew::lbCardNew_Init();
            melee_runtime::tu::lbcardgame::lbCardGame_Init();
            melee_runtime::tu::lbsnap::lbSnap_8001E290();
            gmmain_lib::gmMainLib_8015FCC0();
            melee_runtime::tu::lbmthp::lbMthp_8001F87C();
            melee_runtime::tu::sislib::HSD_SisLib_803A6048(0xC000);
            gmmain_lib::gmMainLib_8015FBA4();
        }
        // the skin registry, built now when skin mods are mounted: its file hashing and the skeleton judge's disc reads
        // happen at boot, never on a first costume query inside a fight (skins everywhere: zero lag in fights)
        // and when old skins are to be converted, which waits for the registry
        if crate::skins_host::has_mods() || unsafe { melee_modes::tu::skins_view::PICKS }.is_some() {
            crate::skins_host::Ensure();
        }
        Ok(())
    }

    /// The NHV1 golden row of the current state: `[hash, seed, items, itemsum, s0..s11]` (docs/rust-port/neutral-hash.md),
    /// from the real Fighter / Item records through the ported `RB_NeutralHash`.
    pub fn neutral_row(&self) -> [u32; 16] {
        // the C build hashes in Script_FramePost (after the logic procs, before the render pass)
        unsafe { if let Some(r) = FRAME_ROW { return r; } }
        Self::compute_row()
    }

    fn compute_row() -> [u32; 16] {
        unsafe {
            melee_fighter::tu::fighter::RB_NeutralHash();
            let mut r = [0u32; 16];
            for (i, w) in r.iter_mut().enumerate() { *w = melee_fighter::tu::fighter::RB_NeutralHashWord(i as i32); }
            r
        }
    }

    /// Debug: a slot's fighter JObj tree in preorder, "jN rot x y z w trans x y z" (bit patterns), like the legacy `--dump-state` tree lines.
    pub fn debug_tree(&self, slot: i32) -> String {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            if g.is_null() {
                return String::new();
            }
            let mut out = String::new();
            let mut stack = vec![(*g).hsd_obj as *mut melee_types::HSD_JObj];
            let mut n = 0;
            while let Some(j) = stack.pop() {
                if j.is_null() {
                    continue;
                }
                let r = &(*j).rotate;
                let t = &(*j).translate;
                out += &format!("j{n} rot {:08x} {:08x} {:08x} {:08x} trans {:08x} {:08x} {:08x}
", r.x.to_bits(), r.y.to_bits(), r.z.to_bits(), r.w.to_bits(), t.x.to_bits(), t.y.to_bits(), t.z.to_bits());
                n += 1;
                stack.push((*j).next);
                stack.push((*j).child);
            }
            out
        }
    }

    /// Debug: the live items (p_link 9): "itemN kind K msid M pos x y z vel x y z" (bit patterns), the fields the neutral hash sums.
    pub fn debug_items(&self) -> String {
        unsafe {
            let mut out = String::new();
            let ci = &melee_world::tu::ground::stage_info.cam_info;
            out += &format!("cam top {:08x} bottom {:08x} left {:08x} right {:08x} xoff {:08x} yoff {:08x}
", ci.cam_bounds.top.to_bits(), ci.cam_bounds.bottom.to_bits(),
                ci.cam_bounds.left.to_bits(), ci.cam_bounds.right.to_bits(), ci.cam_x_offset.to_bits(), ci.cam_y_offset.to_bits());
            let mut g = *melee_runtime::tu::gobj_native::HSD_GObjPLinkHead.add(melee_types::HSD_GOBJ_PLINK_ITEM as usize);
            let mut n = 0;
            while !g.is_null() {
                let ip = (*g).user_data as *mut melee_types::Item;
                if ip.is_null() { out += &format!("gobj {:p} no user data
", g); }
                if !ip.is_null() {
                    let (p, v) = (&(*ip).pos, &(*ip).x40_vel);
                    out += &format!("item{n} kind {} msid {} pos {:08x} {:08x} {:08x} vel {:08x} {:08x} {:08x}
", (*ip).kind as i32, (*ip).msid as i32,
                        p.x.to_bits(), p.y.to_bits(), p.z.to_bits(), v.x.to_bits(), v.y.to_bits(), v.z.to_bits());
                    n += 1;
                }
                g = (*g).next;
            }
            out
        }
    }

    /// The raw native `Item` records of the live items (p_link 9, list order) for the field-level diff.
    pub fn item_bytes(&self) -> Vec<Vec<u8>> {
        unsafe {
            let mut out = Vec::new();
            let n = core::mem::size_of::<melee_types::Item>();
            let mut g = *melee_runtime::tu::gobj_native::HSD_GObjPLinkHead.add(melee_types::HSD_GOBJ_PLINK_ITEM as usize);
            while !g.is_null() {
                let ip = (*g).user_data as *const u8;
                if !ip.is_null() {
                    out.push(core::slice::from_raw_parts(ip, n).to_vec());
                }
                g = (*g).next;
            }
            out
        }
    }

    /// The live items (p_link 9, list order) as `(kind, msid, pos, vel)` for `melee diff --engine tu`.
    pub fn item_rows(&self) -> Vec<(i32, i32, [f32; 3], [f32; 3])> {
        unsafe {
            let mut out = Vec::new();
            let mut g = *melee_runtime::tu::gobj_native::HSD_GObjPLinkHead.add(melee_types::HSD_GOBJ_PLINK_ITEM as usize);
            while !g.is_null() {
                let ip = (*g).user_data as *mut melee_types::Item;
                if !ip.is_null() {
                    let (p, v) = (&(*ip).pos, &(*ip).x40_vel);
                    out.push(((*ip).kind as i32, (*ip).msid as i32, [p.x, p.y, p.z], [v.x, v.y, v.z]));
                }
                g = (*g).next;
            }
            out
        }
    }

    /// Debug: the stage map gobjs (p_link 5): "map_id N [c4..e0 as f32 bits]" per gobj (compare with the legacy `last_bg`).
    pub fn debug_map_gobjs(&self) -> String {
        unsafe {
            let mut out = String::new();
            let mut g = *melee_runtime::tu::gobj_native::HSD_GObjPLinkHead.add(5);
            while !g.is_null() {
                let gp = (*g).user_data as *const melee_types::Ground;
                if !gp.is_null() {
                    let l = &(*gp).u.last;
                    out += &format!("map_id {}: {:08x} {:08x} {:08x} {:08x} {:08x} {:08x} {:08x}
", (*gp).map_id as i32, l.xC4.to_bits(), l.xC8.to_bits(), l.xCC.to_bits(), l.xD0.to_bits(), l.xD4.to_bits(), l.xD8.to_bits(), l.xDC.to_bits());
                }
                g = (*g).next;
            }
            out
        }
    }

    /// The raw bytes of a slot's native `Fighter` record (debug dumps).
    pub fn fighter_bytes(&self, slot: i32) -> Option<Vec<u8>> {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            if g.is_null() || (*g).user_data.is_null() {
                return None;
            }
            let n = core::mem::size_of::<melee_types::Fighter>();
            Some(core::slice::from_raw_parts((*g).user_data as *const u8, n).to_vec())
        }
    }

    /// The second pose joint of every part (`parts[i].x4_jobj2`, the blend source tree) as the same 26-word records (zeros when absent).
    pub fn alt_joint_words(&self, slot: i32) -> Vec<[u32; 26]> {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            let mut out = Vec::new();
            if g.is_null() || (*g).user_data.is_null() {
                return out;
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            let n = (**melee_fighter::hooks::ft_parts_table().add(fp.kind as usize)).parts_num as usize;
            for i in 0..n.min(128) {
                let j = (*fp.parts.add(i)).x4_jobj2;
                let mut w = [0u32; 26];
                if !j.is_null() {
                    let j = &*j;
                    w[0] = j.flags;
                    let r = &j.rotate;
                    for (k, v) in [r.x, r.y, r.z, r.w].iter().enumerate() { w[1 + k] = v.to_bits(); }
                    for (k, v) in [j.scale.x, j.scale.y, j.scale.z].iter().enumerate() { w[5 + k] = v.to_bits(); }
                    for (k, v) in [j.translate.x, j.translate.y, j.translate.z].iter().enumerate() { w[8 + k] = v.to_bits(); }
                    // words 11..: the AObj (curr_frame, rewind_frame, end_frame, framerate, flags) and its first three FObjs
                    // (time, p0, p1, d0, d1, flags | op_intrp << 8 | fterm << 16): the animation state of the blend tree
                    if !j.aobj.is_null() {
                        let a = &*j.aobj;
                        w[11] = a.curr_frame.to_bits(); w[12] = a.rewind_frame.to_bits(); w[13] = a.end_frame.to_bits(); w[14] = a.framerate.to_bits(); w[15] = a.flags;
                        let mut fo = a.fobj;
                        let mut k = 16;
                        while !fo.is_null() && k + 5 < 26 {
                            let f = &*fo;
                            w[k] = f.time.to_bits(); w[k + 1] = f.p0.to_bits(); w[k + 2] = f.p1.to_bits(); w[k + 3] = f.d0.to_bits(); w[k + 4] = f.d1.to_bits();
                            w[k + 5] = f.flags as u32 | (f.op_intrp as u32) << 8 | (f.fterm as u32) << 16;
                            k += 6;
                            fo = f.next;
                        }
                    }
                }
                out.push(w);
            }
            out
        }
    }

    /// A slot's fighter JObj tree in preorder as `[flags, rot x4, scale x3, translate x3, mtx 3x4]` bit patterns (`melee diff --engine tu`).
    pub fn joint_words(&self, slot: i32) -> Vec<[u32; 26]> {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            let mut out = Vec::new();
            if g.is_null() {
                return out;
            }
            let mut stack = vec![(*g).hsd_obj as *mut melee_types::HSD_JObj];
            while let Some(j) = stack.pop() {
                if j.is_null() || out.len() > 512 {
                    continue;
                }
                let j = &*j;
                let mut w = [0u32; 26];
                w[0] = j.flags;
                let r = &j.rotate;
                for (k, v) in [r.x, r.y, r.z, r.w].iter().enumerate() { w[1 + k] = v.to_bits(); }
                for (k, v) in [j.scale.x, j.scale.y, j.scale.z].iter().enumerate() { w[5 + k] = v.to_bits(); }
                for (k, v) in [j.translate.x, j.translate.y, j.translate.z].iter().enumerate() { w[8 + k] = v.to_bits(); }
                for row in 0..3 { for col in 0..4 { w[11 + row * 4 + col] = j.mtx[row][col].to_bits(); } }
                out.push(w);
                stack.push(j.next);
                stack.push(j.child);
            }
            out
        }
    }

    /// A slot's dynamic bone chains for `melee diff --engine tu`: per bone set, per node, the node's 35 words after its joint pointer
    /// (`lb_00F9_UnkDesc0` GC offsets 0x04..0x90; natively the record is 4 bytes longer because of the 8-byte pointer).
    pub fn dyn_words(&self, slot: i32) -> Vec<Vec<Vec<u32>>> {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            let mut out = Vec::new();
            if g.is_null() || (*g).user_data.is_null() {
                return out;
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            for i in 0..(fp.dynamics_num.max(0) as usize).min(10) {
                let mut nodes = Vec::new();
                let mut n = fp.dynamic_bone_sets[i].dyn_desc.data;
                while !n.is_null() && nodes.len() < 64 {
                    let base = n as *const u8;
                    nodes.push((1..36usize).map(|k| core::ptr::read_unaligned(base.add(4 * k + 4) as *const u32)).collect());
                    n = (*n).next;
                }
                out.push(nodes);
            }
            out
        }
    }

    /// Debug (`MELEE_ENGINE_HURT=1`): a slot's hurt capsules: bone joint index (preorder), joint flags, state, skip flag, a/b positions.
    pub fn debug_hurt(&self, slot: i32) -> String {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            if g.is_null() || (*g).user_data.is_null() {
                return String::new();
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            let mut order: Vec<*mut melee_types::HSD_JObj> = Vec::new();
            let mut stack = vec![(*g).hsd_obj as *mut melee_types::HSD_JObj];
            while let Some(j) = stack.pop() {
                if j.is_null() { continue; }
                order.push(j);
                stack.push((*j).next);
                stack.push((*j).child);
            }
            let mut out = String::new();
            for i in 0..fp.hurt_capsules_len as usize {
                let c = &fp.hurt_capsules[i].capsule;
                let idx = order.iter().position(|&j| j as *mut _ == c.bone as *mut _).map_or(-1, |x| x as i32);
                let fl = if c.bone.is_null() { 0 } else { (*c.bone).flags };
                out += &format!("hurt{i} bone j{idx} flags {fl:08x} state {} skip {} a ({:.4},{:.4},{:.4}) b ({:.4},{:.4},{:.4})
", c.state as i32, c.skip_update_pos(), c.a_pos.x, c.a_pos.y, c.a_pos.z, c.b_pos.x, c.b_pos.y, c.b_pos.z);
            }
            out
        }
    }

    /// Debug aid (`MELEE_ENGINE_FT=1` in `melee golden --engine tu`): motion id, position, velocity and ground/air of a slot's fighter.
    pub fn debug_fighter(&self, slot: i32) -> String {
        unsafe {
            let g = melee_fighter::player::get_entity(slot);
            if g.is_null() || (*g).user_data.is_null() {
                return format!("slot {slot}: none");
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            let mut js = String::new();
            for i in 0..6 {
                let j = fp.coll_data.ecb_source.x4.x0.x10C_joint[i];
                let mut v: melee_types::Vec = core::mem::zeroed();
                if !j.is_null() {
                    melee_runtime::tu::lb_00B0::lb_8000B1CC(j, core::ptr::null_mut(), &mut v);
                }
                js += &format!(" j{i}({:.3},{:.3})", v.x, v.y);
            }
            format!(
                "{js} slot {slot}: msid {} pos ({:.4},{:.4}) vel ({:.4},{:.4}) goa {} env {:08X} x{} cmd {:?} frame {:.2}",
                fp.motion_id as i32, fp.cur_pos.x, fp.cur_pos.y, fp.self_vel.x, fp.self_vel.y,
                fp.ground_or_air as i32, fp.coll_data.env_flags, 0, fp.cmd_vars, fp.cur_anim_frame
            )
        }
    }

    /// Drive the pads from a script instead of `PadSystem` (`feed(tick, port)`; tick 0 is the first `tick()`).
    pub fn set_pad_feed(&mut self, feed: impl Fn(u32, usize) -> PADStatus + 'static) {
        unsafe { PAD_FEED = Some(Box::new(feed)) };
    }

    /// The pads of the next tick (a rollback session's inputs); `None` goes back to the feed / `PadSystem`.
    pub fn set_pads(&mut self, p: Option<[PADStatus; 4]>) {
        unsafe { DIRECT_PADS = p };
    }

    /// [`Engine::set_pads`] from a [`FRAME_POST_HOOK`] (the next logic frame's pads, inside a tick).
    pub fn set_next_pads(p: Option<[PADStatus; 4]>) {
        unsafe { DIRECT_PADS = p };
    }

    /// The hash row of the logic frame that just ran (for a [`FRAME_POST_HOOK`]).
    pub fn frame_row() -> [u32; 16] {
        unsafe { FRAME_ROW.unwrap_or_else(Self::compute_row) }
    }

    /// Exactly one iteration of the scene loop (pad queue, logic frame(s), `HSD_GObj_RunProcs`, render).
    /// Returns false once the scene has ended.
    pub fn tick(&mut self) -> bool {
        if self.ended {
            return false;
        }
        let _scope = crate::arena::GameScope::enter();
        unsafe { RAND_FRAME = self.frames as i32; }
        melee_core::ct::DBG_FRAME.store(self.frames as i32, core::sync::atomic::Ordering::Relaxed);
        unsafe { FEED_TICK = self.frames };
        crate::seams::fire_alarm(); // the periodic pad-sampling alarm (lb_80019628) fires once per frame
        crate::card::pump(); // gw_frame_tick pumps gw_defer: the card completions
        let t0 = std::time::Instant::now();
        melee_core::effprof::tick_begin();
        let more = unsafe { gmscene::gm_801A4D34_tick(self.on_frame, self.info) };
        melee_core::effprof::tick_end();
        if let Some(ms) = spike_ms() {
            let el = t0.elapsed();
            let pn = crate::archive::PARSE_NS.swap(0, core::sync::atomic::Ordering::Relaxed);
            let n = crate::archive::PARSE_N.swap(0, core::sync::atomic::Ordering::Relaxed);
            if el.as_secs_f64() * 1e3 >= ms && !speculative() {
                eprintln!("engine: slow tick {} : {:.1} ms, {n} file parse(s) {:.1} ms", self.frames, el.as_secs_f64() * 1e3, pn as f64 / 1e6);
            }
        }
        // gm_801A4D34's loop copies to the XFB only on a frame it rendered (HSD_VICopyXFBAsync after the draw); the tick on
        // which the scene ends draws nothing, and the screen keeps showing the last copied frame (no empty frame here)
        if more && unsafe { RENDER } && !unsafe { melee_runtime::tu::gobj_native::HEADLESS_RENDER } {
            crate::gxbridge::finish_frame();
        } else {
            melee_runtime::pose_capture::discard();
        }
        self.frames += 1;
        crate::seams::SIM_FRAMES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if !more {
            self.ended = true;
        }
        more
    }
}

/// Lab lookahead (melee/src/lab.rs): set while speculative ticks run (save, tick, load). Host-side observers that the
/// snapshot does not restore (define audio, logs) check it and stay silent. It is a static, so a snapshot load restores it:
/// the lab sets it after every load it does inside a lookahead and clears it after the final one.
static SPECULATIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// True while a lab lookahead tick runs.
pub fn speculative() -> bool {
    SPECULATIVE.load(core::sync::atomic::Ordering::Relaxed)
}

pub fn set_speculative(on: bool) {
    SPECULATIVE.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// `MELEE_TICK_SPIKE=<ms>`: log each engine tick at least that long, with its file-parse time.
fn spike_ms() -> Option<f64> {
    static V: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_TICK_SPIKE").ok().and_then(|v| v.parse().ok()))
}

/// Called after the link table, the GX bridge and the fallback seams are installed: a viewer / audio driver overrides hooks here.
pub static mut POST_LINK: Option<fn()> = None;
/// Draw into melee_gx (`gxbridge`): set before `boot_vs` by the viewers and `--shots`; goldens leave the GX hooks silent (faster).
pub static mut RENDER: bool = false;
/// A `play` run (rendered or `--headless`): the view hooks follow the windowed policy ([`crate::view`]) whether or not
/// a window is drawn. The aspect reaches the simulation (Camera_LogicToScreen, Stadium's display procs), so a headless
/// peer or a headless replay of a rendered session must see what the rendered peer saw: with the golden policy (the C
/// recordings' 16:9 camera scale) a Pokemon Stadium replay diverged from its recording (CPU-struct words of the
/// fighters, from ~tick 900-2700). Golden / gate / slpcheck runs leave it off.
pub static mut PLAY_VIEW: bool = false;
static mut WIDE_SCALE_BITS: i32 = 0x3f800000;
const WIDE_SCALE_BITS_FN: fn() -> i32 = || unsafe { WIDE_SCALE_BITS };
static mut FRAME_ROW: Option<[u32; 16]> = None;
/// Called at every logic frame's `Script_FramePost`, after its hash row (`neutral_row`): a harness's per-frame step (the
/// 1P coverage runs' pad script and row log, melee/src/cov1p.rs).
pub static mut FRAME_POST_HOOK: Option<fn()> = None;
/// `melee diff --engine tu`: capture the state at `Script_FramePost` of this frame (the C snapshot point: after the logic
/// procs, before the render pass; joints are still matrix-dirty there).
pub static mut CAPTURE_FRAME: i64 = -1;
pub static mut CAPTURED: Option<Captured> = None;

/// The engine state read at the post-logic point.
pub struct Captured {
    pub row: [u32; 16],
    pub fighters: Vec<(i32, Vec<u8>)>,
    pub joints: Vec<(i32, Vec<[u32; 26]>)>,
    pub alt: Vec<(i32, Vec<[u32; 26]>)>,
    pub dyns: Vec<(i32, Vec<Vec<Vec<u32>>>)>,
    pub items: Vec<(i32, i32, [f32; 3], [f32; 3])>,
    pub item_bytes: Vec<Vec<u8>>,
}

impl Engine {
    pub fn capture_now() -> Captured {
        let e = Engine { frames: 0, info: core::ptr::null_mut(), on_frame: None, ended: false, run: None };
        let mut fighters = Vec::new();
        for slot in 0..2 {
            if let Some(b) = e.fighter_bytes(slot) { fighters.push((slot, b)); }
        }
        Captured {
            row: unsafe { FRAME_ROW.unwrap_or([0; 16]) },
            fighters,
            joints: (0..2).map(|slot| (slot, e.joint_words(slot))).collect(),
            alt: (0..2).map(|slot| (slot, e.alt_joint_words(slot))).collect(),
            dyns: (0..2).map(|slot| (slot, e.dyn_words(slot))).collect(),
            items: e.item_rows(),
            item_bytes: e.item_bytes(),
        }
    }
}

unsafe extern "C" fn gmmain_pad_setup() {
    gmmain::gmMain_8015FD24();
}

#[allow(dead_code)]
fn _unused(_: *mut c_void) {}

/// The mode `boot_modes` runs (`runGameMode`'s `mode`), null outside the mode loop.
static mut LOOP_MODE: *mut melee_types::GameMode = core::ptr::null_mut();

/// The whole retail mode loop, one scene-loop iteration per tick: `main` -> `gm_801A4510` (init) -> `runGameMode`
/// (`runGameMode_load`, then `gm_801A4014` per scene until a mode change is pending, then the mode's `on_unload`) ->
/// the next mode. The C runs it as nested loops; here each `tick_modes` steps the innermost one and, when a scene
/// ends, does what the C does after `gm_801A4D34` returns.
impl Engine {
    /// Boot the host and start the mode loop at `first` (`GM_BOOT` as the C's `gm_801A4510` picks it, or e.g.
    /// `GM_TITLE`), up to the first scene tick. A scenario installed before (`scenario::install`) seeds the VS mode the
    /// way `SceneLaunch_SeedVs` does in the C build.
    pub fn boot_modes(disc: Gcm, mem_size: usize, pads: PadSystem, first: u8) -> Result<Engine, String> {
        let _scope = crate::arena::GameScope::enter();
        // The memory card (pc/platform/shim_card.c): only when the caller asked for it (the retail flow), never for
        // the golden / synctest runs. gw_CARDInit runs before the game's init, so lbCardGame_Init's first probe sees it.
        let card = unsafe { CARD_ON } && crate::card::install();
        Self::boot_host(disc, mem_size, pads)?;
        unsafe {
            crate::archive::RECLAIM = std::env::var_os("MELEE_NO_RECLAIM").is_none();
            melee_modes::tu::ext_hook::AUDIO_LIB_OFF = true;
            // PcUnlockAll (pc/platform/gw_runtime.c gw_PcUnlockAll): MELEE_UNLOCK_ALL wins, else ON (the C default) unless
            // the settings overlay's Unlock everything is off for this offline run (pc_unlock_all).
            melee_modes::tu::gmmain_lib::ext::PCUNLOCKALL = Some(pc_unlock_all);
            // ifprize.rs carries its own HSD_SisLib_803A6B98 default (formats the C string into Some(&str)); the link table's
            // install of the raw function casts *const u8 -> Option<&str> and panics, so the retail path keeps the local one.
            melee_world::tu::ifprize::ext::hook::HSD_SisLib_803A6B98 = None;
            // The SIS text draw (sislib.c HSD_SisLib_803A84BC) is a seam on the VS-only path (no text); the retail menus draw it,
            // with its GX calls on the bridge.
            melee_runtime::tu::sislib::ext::hook::HSD_SisLib_803A84BC = None;
            melee_modes::tu::lb_0192::ext::hook::HSD_SisLib_803A84BC = None;
            // gm_1601.c (the 1P stage-intro name plates): the link table casts the C string to Option<&str> and stops; the
            // TU's own defaults format it (as ifprize's).
            melee_modes::tu::gm_1601::ext::hook::HSD_SisLib_803A6B98 = None;
            melee_modes::tu::gm_1601::ext::hook::HSD_SisLib_803A70A0 = None;
            // gm_1A9B.c (the Classic ending's congratulations movie): the link table casts the file name &str -> *const i8
            // and stops; the TU's own default passes the C string.
            melee_modes::tu::gm_1A9B::ext::LBMTHP_8001FAA0 = None;
            melee_modes::tu::gmvsmode::RETAIL_NO_LOADING_SCREEN = true;
            // gw_wait_idle (shim_vi.c) pumps the port's deferred queue; the engine is synchronous (as lbarq / synth).
            if !card {
                melee_runtime::tu::lbcardgame::ext::hook::wait_idle = Some(|| {});
                melee_runtime::tu::lbcardnew::ext::hook::wait_idle = Some(|| {});
            }
            // ft/ftdemo.c (results-screen fighters): its callees, and the demo motion-state table melee_link fills.
            // ft/ftlib.c ftLib_LoadFighterCostume / 80087574 (the 1P modes preload the next stage's fighters): the table reads gen_link
            // leaves unlinked
            {
                use melee_fighter::tu::{fighter, ftdata, ftlib::ext as l};
                l::FTDATA_UNK_BYTE = Some(|k| fighter::ext::ftData_UnkBytePerCharacter(k));
                l::COSTUME_COUNT = Some(|k| unsafe { ftdata::CostumeListsForeachCharacter[k as usize].numCostumes });
            }
            melee_fighter::tu::ftdemo::install_defaults(&raw mut melee_link::retail_ms::ftmotionstates::ftData_803C52A0 as *mut melee_types::MotionState);
            // gmvsmelee.c's PC callees with no MELEE_SCENE launch and no netplay session (the C defaults): their ext
            // defaults are todo!s, and the VS-only path never reaches them.
            {
                use melee_modes::tu::gmvsmelee::ext::hook as h;
                if h::SceneLaunch_Active.is_none() { h::SceneLaunch_Active = Some(|| 0); }
                if h::SceneLaunch_EntryStateId.is_none() { h::SceneLaunch_EntryStateId = Some(|| -1); }
                if h::SceneLaunch_PlayerStocks.is_none() { h::SceneLaunch_PlayerStocks = Some(|_| -1); } // gw_sl_cfg.p[n].stocks: -1 unset
                if h::Netplay_RunActive.is_none() { h::Netplay_RunActive = Some(|| 0); }
                if h::Netplay_RematchPending.is_none() { h::Netplay_RematchPending = Some(|| 0); }
                if h::Netplay_StageEnd.is_none() { h::Netplay_StageEnd = Some(|_, _, _| ()); }
                if h::Netplay_GameResult.is_none() { h::Netplay_GameResult = Some(|_| ()); }
                if h::Netplay_NoteTie.is_none() { h::Netplay_NoteTie = Some(|| ()); }
            }
            // gmclassic.c's PC callees with no MELEE_SCENE 1P launch (gw_runtime.c gw_SceneLaunch_OneP*: not configured):
            // the mode runs its own character select. A 1P scenario (scenario::install) sets them first.
            {
                use melee_modes::tu::gmclassic::ext::hook as h;
                if h::SceneLaunch_OnePDirect.is_none() { h::SceneLaunch_OnePDirect = Some(|_| 0); }
                if h::SceneLaunch_OnePStep.is_none() { h::SceneLaunch_OnePStep = Some(|| 0); }
                if h::SceneLaunch_OnePLevel.is_none() { h::SceneLaunch_OnePLevel = Some(|| 2); }
                if h::SceneLaunch_PlayerCKind.is_none() { h::SceneLaunch_PlayerCKind = Some(|_| -1); }
                if h::SceneLaunch_PlayerColor.is_none() { h::SceneLaunch_PlayerColor = Some(|_| -1); }
                if h::SceneLaunch_PlayerStocks.is_none() { h::SceneLaunch_PlayerStocks = Some(|_| -1); }
                if h::Script_OnePScripted.is_none() { h::Script_OnePScripted = Some(|| 0); }
            }
            // OSTicksToCalendarTime (aurora OSTime.cpp): the prize / save dates; a seam ("no calendar") on the VS-only path.
            melee_runtime::tu::lbtime::ext::hook::OSTicksToCalendarTime = Some(|t, td| crate::seams::os_ticks_to_calendar_time(t, td as _));
            melee_runtime::tu::lbcardgame::ext::hook::OSTicksToCalendarTime = Some(|t, td| crate::seams::os_ticks_to_calendar_time(t, td as _));
            melee_runtime::tu::lbsnap::ext::hook::OSTicksToCalendarTime = Some(|t, td| crate::seams::os_ticks_to_calendar_time(t, td as _));
            // gm_1BFA.c gm_Mode_ChallengerApproach_States: the static table, built from the addresses of the other TUs.
            melee_modes::tu::gmscdata::ext::gm_Mode_ChallengerApproach_States = melee_modes::tu::gm_1BFA::gm_Mode_ChallengerApproach_States();
            // the memory-card scene's callees: with a card, or when a scene launch runs the boot scene save-less
            if card || (BOOT_GAME_MODE >= 0 && first == melee_types::GM_BOOT as u8) {
                crate::card::install_scene_hooks();
            }
            // gmboot.c's state tables and its PC callees (the boot mode is the memory-card scene)
            {
                use melee_modes::tu::{gmboot, gmscdata};
                gmscdata::ext::gm_Mode_Boot_States = gmboot::gm_Mode_Boot_States();
                gmscdata::ext::gm_Mode_MemCard_States = gmboot::gm_Mode_MemCard_States();
                gmboot::ext::GM_MAIN_LIB_SKIP_INTRO = Some(|| BOOT_SKIP_INTRO);
                gmboot::ext::SCENELAUNCH_BOOTGAMEMODE = Some(|| BOOT_GAME_MODE);
                gmboot::ext::CONTENTPROBENAME = Some(|| None);
                gmboot::ext::GM_SETGAMEMODEOVERRIDE = Some(|f| {
                    // the only override the game sets is lbCardGame_DecideGameMode
                    let _ = f;
                    melee_modes::tu::gm_1A3F::gm_SetGameModeOverride(Some(decide_game_mode));
                });
                gmboot::ext::LB_8001C2D8 = Some(|chan, company, game, name| {
                    let c = |s: &str| std::ffi::CString::new(s).unwrap();
                    let (a, b, n) = (c(company), c(game), c(name));
                    unsafe { melee_runtime::tu::lbcardnew::lb_8001C2D8(chan, a.as_ptr(), b.as_ptr(), n.as_ptr()) }
                });
            }
            // MELEE_SKIP_MEMCARD=1 takes the prompt's "continue without saving" exit (SceneLaunch_SkipMemcard)
            melee_modes::tu::gmscmemcard::ext::SCENELAUNCH_SKIPMEMCARD =
                Some(|| match SKIP_MEMCARD {
                    // gw_SceneLaunch_SkipMemcard: the scene's skipmemcard= wins, else a configured scene skips it
                    v if v >= 0 => v,
                    _ => (BOOT_GAME_MODE >= 0 || std::env::var("MELEE_SKIP_MEMCARD").map(|v| v.starts_with('1')).unwrap_or(false)) as i32,
                });
            // the memory-card scene's one trophy draw on a fresh save (see boot_vs), when the scene itself is skipped
            // (a scene launch through the boot scene runs the memory-card scene save-less: its own Toy_80305058 makes the draw)
            if !((card || BOOT_GAME_MODE >= 0) && first == melee_types::GM_BOOT as u8) {
                let _ = melee_runtime::tu::random::global::HSD_Rand();
            }
            gm_1A3F::gm_801A4510_init(Some(first));
            let mode = gm_1A3F::runGameMode_load(first);
            LOOP_MODE = mode;
            let run = gm_1A3F::gm_801A4014_enter(mode);
            gmscene::gm_801A4D34_begin(run.info);
            Ok(Engine { frames: 0, info: run.info, on_frame: run.frame_fn, ended: false, run: Some(run) })
        }
    }

    /// The current mode and the scene kind of its current state (`GameModeKind`, `GameSceneKind`).
    pub fn mode_scene(&self) -> (u8, u8) {
        unsafe {
            let m = if LOOP_MODE.is_null() { 0xFF } else { (*LOOP_MODE).kind };
            let k = if self.info.is_null() { 0xFF } else { (*self.info).scene_kind };
            (m, k)
        }
    }

    /// One iteration of the mode loop: the scene's tick, or, when the scene has ended, the rest of `gm_801A4014`, the
    /// mode change of `runGameMode` / `gm_801A4510` when one is pending, and the next scene's entry.
    /// Returns true when a new scene was entered this tick (its first frame has then run too).
    pub fn tick_modes(&mut self) -> bool {
        if !self.ended {
            self.tick();
            return false;
        }
        let _scope = crate::arena::GameScope::enter();
        unsafe {
            let Some(run) = self.run.take() else { return false };
            // zero-hitch spans of a scene change (frameprof, logged when slow; no behaviour change)
            { let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "scene change: previous scene end"); gmscene::gm_801A4D34_end(); }
            { let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "scene change: previous scene leave (OnLeave, heap reset)"); gm_1A3F::gm_801A4014_leave(run); }
            let sm = &raw mut gm_1A3F::state_machine;
            // runGameMode: an override scene (lbCardGame_DecideGameMode -> GM_MEMCARD) restores the routing after it
            if core::mem::take(&mut OVERRIDE_ACTIVE) && !gm_1A3F::ext::gmMainLib_8046B0F0_resetting() {
                (*sm).routing = (*sm).backup_routing;
            }
            if (*sm).pending_mode_change != 0 {
                // runGameMode's tail
                if !gm_1A3F::ext::gmMainLib_8046B0F0_resetting() {
                    if let Some(f) = (*LOOP_MODE).on_unload {
                        f();
                    }
                }
                let mut next = (*sm).routing.pending_mode;
                // gm_801A4510's loop body
                if gm_1A3F::ext::gmMainLib_8046B0F0_resetting() {
                    gm_1A3F::ext::set_gmMainLib_8046B0F0_resetting(false);
                } else {
                    next = gm_1A3F::ext::gmFrontend_Route((*sm).routing.curr_mode, next);
                }
                (*sm).routing.prev_mode = (*sm).routing.curr_mode;
                if (*sm).routing.curr_mode == gm_1A3F::GM_FRONTEND {
                    (*sm).routing.prev_mode = gm_1A3F::ext::gmFrontend_ReportedMode();
                }
                (*sm).routing.curr_mode = next;
                LOOP_MODE = gm_1A3F::runGameMode_load(next);
            }
            // runGameMode's scene loop: `get_override` (bootOnLeave sets lbCardGame_DecideGameMode) may run another
            // mode's scene first, e.g. the memory-card scene when the card changed
            let over = match (*sm).get_override { Some(f) => f(), None => melee_types::GM_COUNT as u8 };
            let _zh_enter = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "scene change: next scene enter (OnEnter)");
            let run = if over != melee_types::GM_COUNT as u8 {
                (*sm).backup_routing = (*sm).routing;
                (*sm).pending_mode_change = 0;
                (*sm).routing.curr_state_id = 0;
                (*sm).routing.prev_state_id = 0;
                (*sm).routing.next_state_id = 0;
                OVERRIDE_ACTIVE = true;
                gm_1A3F::gm_801A4014_enter(gm_1A3F::findMode(over))
            } else {
                gm_1A3F::gm_801A4014_enter(LOOP_MODE)
            };
            gmscene::gm_801A4D34_begin(run.info);
            drop(_zh_enter);
            self.frames = 0;
            self.info = run.info;
            self.on_frame = run.frame_fn;
            self.ended = false;
            self.run = Some(run);
        }
        // gm_801A4510 enters the next scene and runs its loop at once: the new scene's first frame belongs to this tick
        // (an entry-only tick put every scene one frame behind the C build: the SSS, the title's exit, measured against
        // the C lane's shots on 2026-11-03)
        // (the retail flow's timing, ENTRY_RUNS_FRAME; the 1P coverage runs keep the entry-only tick they were matched with)
        drop(_scope);
        if unsafe { ENTRY_RUNS_FRAME } {
            let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "scene change: next scene first frame");
            self.tick();
        }
        true
    }
}

/// `tick_modes` runs the new scene's first frame in the tick that enters it (set by `melee play`'s retail flow).
pub static mut ENTRY_RUNS_FRAME: bool = false;

/// `gmMainLib_8046B0F0.skip_intro` as the boot scene reads it (the retail flow's --skip-intro).
pub static mut BOOT_SKIP_INTRO: bool = false;

unsafe extern "C" fn decide_game_mode() -> u8 {
    melee_runtime::tu::lbcardgame::lbCardGame_DecideGameMode()
}

/// A scene launch's mode (gw_runtime.c gw_SceneLaunch_BootGameMode: `MELEE_SCENE="mode=classic;..."`), -1 = none: the boot
/// scene hands over to it and the memory-card prompt is skipped (gw_SceneLaunch_SkipMemcard: a configured scene skips it).
pub static mut BOOT_GAME_MODE: i32 = -1;

/// Set by the retail flow before `boot_modes`: install the memory card (`crate::card`).
pub static mut CARD_ON: bool = false;

/// A scene launch's `skipmemcard=` (gw_sl_cfg.skip_memcard): -1 auto (skip whenever a scene is configured), 0 / 1.
pub static mut SKIP_MEMCARD: i32 = -1;

/// The routing saved while an override mode's scene runs (runGameMode's `backup_routing` restore).
static mut OVERRIDE_ACTIVE: bool = false;

/// The settings overlay's "Unlock everything" (`unlock_all`, default on), for this run: `play` turns it off only for a
/// plain offline run (play.rs `offline_rules_allowed`), before the boot, and for the playback of a recording made
/// with it off (meta `unlock_all`).
static UNLOCK_ALL_SETTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_unlock_all_setting(on: bool) {
    UNLOCK_ALL_SETTING.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn unlock_all_setting() -> bool {
    UNLOCK_ALL_SETTING.load(std::sync::atomic::Ordering::Relaxed)
}

/// What an offline run of this process plays with (MELEE_UNLOCK_ALL, else the setting): a recording keeps it.
pub fn offline_unlock_all() -> bool {
    unlock_all_of(std::env::var("MELEE_UNLOCK_ALL").ok().as_deref(), unlock_all_setting(), || false)
}

/// `gw_PcUnlockAll` (pc/platform/gw_runtime.c): the environment wins, else the settings default ON. With the setting
/// off, the online select (and its stage select) and a Slippi online match still have everything (as Slippi's and Melee Unlocked's online
/// play always does): both players must be able to pick any fighter and stage.
fn pc_unlock_all() -> i32 {
    let online = || melee_modes::tu::slippi_css::active() || melee_modes::tu::slippi_css::on_sss() || melee_core::slippi_online::is_on();
    unlock_all_of(std::env::var("MELEE_UNLOCK_ALL").ok().as_deref(), UNLOCK_ALL_SETTING.load(std::sync::atomic::Ordering::Relaxed), online) as i32
}

fn unlock_all_of(env: Option<&str>, setting: bool, online: impl Fn() -> bool) -> bool {
    match env {
        Some(v) if !v.is_empty() => !v.starts_with('0'),
        _ => setting || online(),
    }
}

#[cfg(test)]
mod unlock_all_tests {
    #[test]
    fn env_then_setting_then_online() {
        use super::unlock_all_of as u;
        assert!(u(None, true, || false));
        assert!(!u(None, false, || false));
        assert!(u(None, false, || true));
        assert!(u(Some(""), false, || true));
        assert!(!u(Some("0"), true, || true));
        assert!(u(Some("1"), false, || false));
    }
}
