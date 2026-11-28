use super::*;
use std::vec::Vec;

#[test]
fn reticle_follows_the_laser_path_and_chase_camera_without_mutating_game() {
    let mut game = Game::new();
    game.mode = Mode::Playing;
    game.stage_ticks = 100.0;
    for x in [-100.0f32, 0.0, 100.0] {
        for y in (-65..=65).map(|y| y as f32) {
            game.player.x = x;
            game.player.y = y;
            let expected = crate::projection::project(Vec3 {
                x,
                y: y - (40.0 + y / 4.0),
                z: 512.0,
            });
            let before = game.hud();
            let center = game.reticle_position().unwrap();
            assert_eq!(center, expected);
            assert_eq!(
                game.hud(),
                before,
                "presentation must not advance simulation"
            );
            // Unrounded now: 80 +/- 15.6 across the lane, 97.7..123.1 down it.
            assert!((64.0..=96.0).contains(&center.0));
            assert!((97.0..=123.5).contains(&center.1));
            let (_, vic_y) = crate::reticle::vic_position((
                center.0.round() as i16,
                center.1.round() as i16,
            ));
            // Include every bomb/hit fine-scroll Y offset (-3..+4). The
            // reticle's entire DMA height remains between both HUD rows.
            assert!(vic_y - 3 > 62 + 4 + 20);
            assert!(vic_y + 4 + 20 < 225 - 3);
        }
    }
    game.player = Vec3 {
        x: 37.0,
        y: -21.0,
        z: PLAYER_Z,
    };
    game.fire_player(0);
    let shot = game.shots.iter().find(|shot| shot.kind == 1).unwrap();
    assert_eq!(
        game.reticle_position(),
        Some(crate::projection::project(Vec3 {
            x: shot.pos.x,
            y: shot.pos.y - scene_camera_y(game.mode, game.player.y, game.ticks),
            z: crate::reticle::DISTANCE,
        }))
    );
    let center = game.reticle_position();
    game.flight.bank = flight::BANK_MAX;
    game.flight.pitch = -flight::PITCH_MAX;
    game.roll_ticks = 12.0;
    game.missile_targets.fill(0xff);
    assert_eq!(game.reticle_position(), center);
}

#[test]
fn reticle_is_visible_only_in_modes_with_live_player_controls() {
    let mut game = Game::new();
    game.stage_ticks = 100.0;
    for mode in [
        Mode::Title,
        Mode::Playing,
        Mode::Respawning,
        Mode::Victory,
        Mode::GameOver,
        Mode::Attract,
        Mode::Transition,
    ] {
        game.mode = mode;
        assert_eq!(
            game.reticle_position().is_some(),
            matches!(mode, Mode::Playing | Mode::Transition)
        );
    }
}

#[test]
fn reticle_returns_exactly_when_the_level_name_splash_clears() {
    let mut game = Game::new();
    game.mode = Mode::Playing;
    let mut hud = game.hud();
    hud.distance = 799;
    assert!(crate::hud::sector_banner_visible(&hud));
    hud.distance = 800;
    assert!(!crate::hud::sector_banner_visible(&hud));
    for ticks in [0.0, 99.0, 100.0, 101.0] {
        game.stage_ticks = ticks;
        assert_eq!(game.reticle_position().is_some(), ticks >= 100.0);
        assert_eq!(
            game.reticle_position().is_none(),
            crate::hud::sector_banner_visible(&game.hud())
        );
    }
    game.mode = Mode::Transition;
    game.stage_ticks = 0.0;
    assert!(!crate::hud::sector_banner_visible(&game.hud()));
    assert!(game.reticle_position().is_some());
}

#[test]
fn orbital_debris_is_bomb_destructible_but_cannot_farm_enemy_rewards() {
    for stage in 12..18 {
        let mut game = Game::preview_at_for_test(stage);
        let bank = test_bank(stage);
        game.spawn_actor(
            Spawn {
                distance: 0,
                kind: assets::ROCK,
                x: 0,
                y: -10,
                flags: 2,
            },
            0.0,
            &bank,
        );
        game.spawn_actor(
            Spawn {
                distance: 0,
                kind: assets::ROCK,
                x: 70,
                y: -20,
                flags: 0,
            },
            0.0,
            &bank,
        );
        assert_eq!((game.actors[0].hp, game.actors[1].hp), (2, 255));
        assert_eq!(actor_center_sim(&game.actors[0], &bank).y, 0.0);
        assert_eq!(
            game.missile_target(Vec3 { x: 0.0, y: 0.0, z: 180.0 }, &mut 0, &bank)
                .unwrap()
                .0
                .x,
            0.0
        );
        game.kills = 7;
        game.bomb_kills = 4;
        game.actors[0].pos.z = 900.0;
        game.actors[1].pos.z = 900.0;
        game.bomb(&bank);
        assert_eq!(game.actors[0].kind, 0);
        assert_eq!(game.actors[1].kind, 0);
        assert_eq!(
            (game.score, game.kills, game.bomb_kills, game.bombs),
            (units(50), 7, 4, 2)
        );
        assert!(game.pickups.iter().all(|pickup| pickup.kind == 0));
    }
}

#[test]
fn debris_shot_bounds_follow_its_half_size_mesh() {
    let bank = test_bank(12);
    for (x, hit) in [(18.0, true), (19.0, false)] {
        let mut game = Game::preview_at_for_test(12);
        game.spawn_actor(
            Spawn {
                distance: 0,
                kind: assets::ROCK,
                x: 0,
                y: -10,
                flags: 2,
            },
            0.0,
            &bank,
        );
        game.actors[0].pos.z = 520.0;
        game.shots[0] = Shot {
            pos: Vec3 { x, y: 0.0, z: 480.0 },
            damage: 2,
            kind: 1,
            ..Shot::EMPTY
        };
        game.update_shots(&bank);
        assert_eq!(game.actors[0].kind == 0, hit);
        assert_eq!(game.score, if hit { units(25) } else { 0 });
    }
}

#[test]
fn large_orbital_rocks_still_absorb_lasers_and_missiles_without_damage() {
    for stage in 12..18 {
        for shot_kind in [1, 3] {
            let mut game = Game::preview_at_for_test(stage);
            let bank = test_bank(stage);
            game.actors[0] = Actor {
                kind: assets::ROCK,
                hp: 255,
                pos: Vec3 {
                    x: 0.0,
                    y: -20.0,
                    z: 520.0,
                },
                ..Actor::EMPTY
            };
            game.shots[0] = Shot {
                pos: Vec3 { x: 0.0, y: 0.0, z: 500.0 },
                damage: 4,
                kind: shot_kind,
                ..Shot::EMPTY
            };
            game.update_shots(&bank);
            assert_eq!(
                (game.actors[0].kind, game.actors[0].hp),
                (assets::ROCK, 255)
            );
            assert_eq!((game.shots[0].kind, game.score, game.kills), (0, 0, 0));
            assert_eq!(game.pop_audio().unwrap().effect,
                       if shot_kind == 3 { Effect::MissileImpact } else { Effect::EnemyHit });
            assert!(game.pop_audio().is_none());
        }
    }
}

#[test]
fn bombs_preserve_terrestrial_obstacles_and_orbital_buildings() {
    for (stage, kind) in [
        (0, assets::ROCK),
        (0, assets::BUILDING),
        (12, assets::BUILDING),
    ] {
        let mut game = Game::preview_at_for_test(stage);
        game.actors[0] = Actor {
            kind,
            hp: 255,
            ..Actor::EMPTY
        };
        game.bomb(&test_bank(stage));
        assert_eq!((game.actors[0].kind, game.actors[0].hp), (kind, 255));
        assert_eq!((game.bombs, game.score, game.kills), (2, 0, 0));
    }
}

#[test]
fn ascent_pitch_levels_out_without_changing_the_controls() {
    let mut game = running();
    game.mode = Mode::Transition;
    set_rail(&mut game, 12 * SECTION_TICKS as u32);
    // Nose-up 256ths of a turn; the descent's last beat keeps a fifth of one
    // now that the ramp is continuous.
    for (tick, expected) in [(0.0, 0.0), (100.0, -20.0), (300.0, -20.0), (350.0, -10.0), (399.0, -0.2)] {
        game.transition_ticks = tick;
        crate::assert_near!(game.player_pitch(), crate::math::turns256(expected), 1e-5);
    }
    game.controls.bits = RIGHT | UP;
    game.transition_ticks = 200.0;
    for _ in 0..10 {
        game.move_player();
    }
    assert!(game.player.x > 0.0 && game.player.y > 0.0);
    // The climb's nose-up pitch adds to the authored ascent.
    assert!(game.flight.pitch < 0.0);
    crate::assert_near!(
        game.player_pitch(),
        game.flight.pitch - crate::math::turns256(20.0),
        1e-5
    );
}

impl Game {
    fn preview_at_for_test(stage: u8) -> Self {
        let mut game = running();
        set_rail(&mut game, stage as u32 * SECTION_TICKS as u32);
        game
    }
}

#[test]
fn planar_effects_preserve_ordered_vertices_colors_and_flags() {
    #[derive(Default)]
    struct Capture(std::vec::Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }
    for x in [-32000.0f32, -300.0, 0.0, 299.0, 32000.0] {
        for y in [-32000.0f32, -120.0, 0.0, 140.0, 32000.0] {
            for z in [79.0f32, 80.0, 599.0, 600.0, 601.0, 32767.0] {
                let p = Vec3 { x, y, z };
                for r in [-58.0f32, -1.0, 0.0, 1.0, 3.0, 5.0, 13.0, 22.0, 44.0, 58.0] {
                    for color in [0, 2, 7, 15] {
                        let left = Vec3 { x: x - r, y, z };
                        let top = Vec3 { x, y: y + r, z };
                        let right = Vec3 { x: x + r, y, z };
                        let bottom = Vec3 { x, y: y - r, z };
                        let mut actual = Capture::default();
                        diamond(&mut actual, p, r, color);
                        assert_eq!(
                            actual.0,
                            [
                                ([left, top, right], color, 0),
                                ([left, right, bottom], color, 0),
                            ]
                        );
                    }
                }
                let mut expected = std::vec::Vec::new();
                for (r, color) in [(13.0, if z > 600.0 { 5 } else { 15 }), (10.0, 5)] {
                    let left = Vec3 { x: x - r, y, z };
                    let right = Vec3 { x: x + r, y, z };
                    let upper_left = Vec3 { y: y + r, ..left };
                    let upper_right = Vec3 { y: y + r, ..right };
                    let bottom = Vec3 { x, y: y - r, z };
                    expected.extend_from_slice(&[
                        ([upper_left, upper_right, right], color, 0),
                        ([upper_left, right, left], color, 0),
                        ([left, right, bottom], color, 0),
                    ]);
                }
                let mut actual = Capture::default();
                shield_pickup(&mut actual, p);
                assert_eq!(actual.0, expected);
                // The bomb pickup is the HUD icon's 4:3 rectangle with the
                // pale rim at every distance, wound like the diamond and split
                // along the top-left/bottom-right diagonal. Its outer margin
                // grows with depth so the rim survives projection.
                let mut expected = std::vec::Vec::new();
                for ((rx, ry), color) in [
                    ((13.0 + (z / 64.0 + 1.0).max(3.0), 9.0 + (z / 128.0 + 1.0).max(3.0)), 15),
                    ((13.0, 9.0), 4),
                ] {
                    let upper_left = Vec3 {
                        x: x - rx,
                        y: y + ry,
                        z,
                    };
                    let upper_right = Vec3 {
                        x: x + rx,
                        y: y + ry,
                        z,
                    };
                    let lower_right = Vec3 {
                        x: x + rx,
                        y: y - ry,
                        z,
                    };
                    let lower_left = Vec3 {
                        x: x - rx,
                        y: y - ry,
                        z,
                    };
                    expected.extend_from_slice(&[
                        ([upper_left, upper_right, lower_right], color, 0),
                        ([upper_left, lower_right, lower_left], color, 0),
                    ]);
                }
                let mut actual = Capture::default();
                bomb_pickup(&mut actual, p);
                assert_eq!(actual.0, expected);
            }
        }
    }
}

#[test]
fn purple_bomb_pickups_keep_visible_pale_rims_after_projection_and_packing() {
    use crate::render::{pack_band, Renderer, BAND_PIXELS};

    // Include depth-shift boundaries and distances where the old fixed-width
    // rim vanished at some subpixel alignments against the purple sky.
    for z in [
        180, 181, 255, 256, 399, 400, 511, 512, 598, 599, 600, 601, 639, 640,
        767, 768, 799, 800, 895, 896, 899, 900, 1023, 1024, 1199, 1200,
        1279, 1280, 1499, 1500, 1799, 1800,
    ] {
        for x in -20..=20 {
            for camera_y in [24, 40, 56] {
                let mut renderer = Renderer::new();
                renderer.begin(4);
                bomb_pickup(&mut renderer, Vec3::new(x as f32, -(camera_y as f32), z as f32));
                renderer.finish();
                assert_eq!(renderer.dropped, 0);
                let mut visible_rim = 0;
                for band in 0..25 {
                    let mut pixels = [0; BAND_PIXELS];
                    renderer.render_band(band, &mut pixels);
                    let rim_pixels = pixels.iter().filter(|&&color| color == 15).count();
                    if rim_pixels == 0 {
                        continue;
                    }
                    let (mut bitmap, mut screen, mut color) = ([0; 320], [0; 40], [0; 40]);
                    pack_band(
                        &pixels,
                        &[0x27; 40],
                        &[6; 40],
                        4,
                        &mut bitmap,
                        &mut screen,
                        &mut color,
                    );
                    let packed = crate::cells::unpack_band(&bitmap, &screen, &color, 4);
                    assert_eq!(packed, pixels, "x {x}, z {z}, camera {camera_y}");
                    visible_rim += packed.iter().filter(|&&color| color == 15).count();
                }
                assert!(visible_rim > 0, "invisible bomb at x {x}, z {z}, camera {camera_y}");
            }
        }
    }
}

#[test]
fn hostile_shots_are_yellow_and_player_shots_keep_their_weapon_colors() {
    #[derive(Default)]
    struct Colors(Vec<u8>);
    impl GeometrySink for Colors {
        fn triangle(&mut self, _a: Vec3, _b: Vec3, _c: Vec3, color: u8, _flags: u8) {
            self.0.push(color);
        }
    }
    for (kind, damage, expected) in [(1, 1, 3), (1, 4, 7), (2, 1, 7), (2, 6, 7), (3, 6, 7)] {
        let mut game = running();
        game.shots[0] = Shot {
            kind,
            damage,
            pos: Vec3 { x: 0.0, y: 0.0, z: 400.0 },
            ..Shot::EMPTY
        };
        let mut colors = Colors::default();
        let mut budget = SceneBudget {
            sink: &mut colors,
            count: 0,
            limit: 174,
            camera_y: 0.0,
            color_override: 0,
            extra_flags: 0,
        };
        game.render_effects(&mut budget);
        assert_eq!(colors.0, [expected; 2], "kind {kind}, damage {damage}");
    }
}

// Valid, immutable descriptor fixtures also keep no-default-feature tests
// independent of the std-only authoring tools.
const fn test_bank_bytes(level: u8) -> [u8; assets::COMMON_SIZE] {
    let mut data = [0; assets::COMMON_SIZE];
    data[0] = b'S';
    data[1] = b'M';
    data[2] = b'A';
    data[3] = b'6';
    data[4] = assets::MODEL_COUNT;
    data[5] = level;
    let info = assets::STAGE_INFOS[level as usize];
    let profile = info.enemy_profile;
    data[6] = if info.boss_kind != 0 { 2 } else { 3 };
    data[7] = info.boss_kind;
    let health = [[3, 2, 6], [2, 3, 4], [4, 2, 6], [3, 2, 6]];
    let speeds = [[8, 12, 8], [10, 8, 8], [6, 8, 8], [8, 14, 8]];
    let mut kind = 0;
    while kind < 3 {
        let at = assets::ENEMY_SPECS_OFFSET + kind * 8;
        data[at] = health[profile as usize][kind];
        // Slot three is a boss side unit in boss stages and keeps that scale.
        let boss_part = kind == 2 && info.boss_kind != 0;
        data[at + 1] = if kind == 2 && info.boss_kind == 0 && profile != 1 {
            (assets::enemy_scaled(18) - 8) as u8
        } else {
            0
        };
        data[at + 2] = if boss_part {
            (19 * assets::BOSS_SCALE) as u8
        } else {
            assets::enemy_scaled(19) as u8
        };
        data[at + 3] = if boss_part {
            (18 * assets::BOSS_SCALE) as u8
        } else {
            assets::enemy_scaled(18) as u8
        };
        data[at + 4] = if kind == 2 { 250 } else { 100 };
        data[at + 6] = speeds[profile as usize][kind];
        data[at + 7] = if kind == 1 && profile != 2 { 1 } else { 0 };
        kind += 1;
    }
    let mut mesh = 0;
    while mesh < assets::MODEL_COUNT as usize {
        let at = 16 + mesh * 8;
        data[at] = assets::MODEL_DATA_OFFSET as u8;
        data[at + 2] = 3;
        data[at + 3] = 1;
        // Three vertices at the origin (all-zero f32 bytes), then one face.
        data[at + 4] = (assets::MODEL_DATA_OFFSET + 3 * assets::VERTEX_BYTES) as u8;
        mesh += 1;
    }
    let face = assets::MODEL_DATA_OFFSET + 3 * assets::VERTEX_BYTES;
    data[face + 1] = 1;
    data[face + 2] = 2;
    data[face + 3] = 15;
    data
}
pub(super) fn test_bank(level: u8) -> AssetBank<'static> {
    #[cfg(feature = "host-tools")]
    {
        static BANKS: std::sync::OnceLock<
            [[u8; assets::MODEL_SIZE]; assets::SEGMENT_COUNT as usize],
        > = std::sync::OnceLock::new();
        let banks = BANKS.get_or_init(|| {
            core::array::from_fn(|level| enemies::authored::model_bank(level as u8))
        });
        AssetBank::new(&banks[level as usize]).unwrap()
    }
    #[cfg(not(feature = "host-tools"))]
    {
        static BANKS: [[u8; assets::COMMON_SIZE]; assets::SEGMENT_COUNT as usize] = [
            test_bank_bytes(0),
            test_bank_bytes(1),
            test_bank_bytes(2),
            test_bank_bytes(3),
            test_bank_bytes(4),
            test_bank_bytes(5),
            test_bank_bytes(6),
            test_bank_bytes(7),
            test_bank_bytes(8),
            test_bank_bytes(9),
            test_bank_bytes(10),
            test_bank_bytes(11),
            test_bank_bytes(12),
            test_bank_bytes(13),
            test_bank_bytes(14),
            test_bank_bytes(15),
            test_bank_bytes(16),
            test_bank_bytes(17),
        ];
        AssetBank::new(&BANKS[level as usize]).unwrap()
    }
}
use crate::scenery::{
    backdrop_face, terrain_height, BACKDROP_CAMERA_Y, CLOUD_CENTERS, CLOUD_COLORS, CLOUD_OUTLINES,
    HORIZONS, HORIZON_COLORS, SKY_COLORS,
};
#[test]
fn music_follows_stage_boss_crossing_and_result_identity() {
    let mut game = Game::new();
    assert_eq!(game.music_state(), MusicState::Title);
    for index in 0..assets::SEGMENT_COUNT {
        game.mode = Mode::Playing;
        set_rail(&mut game, index as u32 * SECTION_TICKS as u32);
        let cue = MusicState::from_cue(game.stage_info.music_cue).unwrap();
        for boss_started in [false, true] {
            game.mode = Mode::Attract;
            game.boss_started = boss_started;
            assert_eq!(game.music_state(), MusicState::Title);
        }
        for mode in [Mode::Playing, Mode::Respawning] {
            game.mode = mode;
            game.boss_started = false;
            assert_eq!(game.music_state(), cue);
            if game.stage_info.boss_kind != 0 {
                game.boss_started = true;
                let boss = MusicState::from_cue(match game.stage_info.boss_kind {
                    4 => 12,
                    5 => 20,
                    kind => 9 + kind,
                })
                .unwrap();
                assert_eq!(game.music_state(), boss);
                game.mode = Mode::Transition;
                assert_eq!(
                    game.music_state(),
                    if index == 11 {
                        MusicState::from_cue(19).unwrap()
                    } else {
                        boss
                    }
                );
            }
        }
    }
    game.mode = Mode::Victory;
    game.menu_ticks = crate::victory::FADE_TICKS;
    assert_eq!(game.music_state(), MusicState::Victory);
    game.mode = Mode::GameOver;
    assert_eq!(game.music_state(), MusicState::Defeat);
    game.mode = Mode::Title;
    assert_eq!(game.music_state(), MusicState::Title);
}

#[test]
fn menu_soundtrack_navigates_campaign_order_without_changing_the_scene() {
    use crate::digital::Track;
    fn scene(mode: Mode) -> Game {
        let mut game = Game::new();
        game.reset_scene(mode, 6, 300.0);
        game.ticks = 1234.0;
        game.menu_ticks = 123.0;
        game.player.x = 37.0;
        game.player.y = -22.0;
        game.actors[0] = enemy(assets::FIGHTER, 30, 10, 500);
        game.controls.flags |= FIRE_ARMED;
        game
    }
    for mode in [Mode::Title, Mode::Attract] {
        let mut game = scene(mode);
        let mut expected = scene(mode);
        assert_eq!(game.music_state(), MusicState::Title);
        assert_eq!(game.menu_music_override(), Track::HammondRocker as u8);
        game.step_menu_music(false);
        game.step_menu_music(true);
        assert_eq!(game, expected, "navigation is disabled in title-only mode");
        game.toggle_menu_music();
        expected.menu_soundtrack = true;
        assert_eq!(game, expected, "enabling must preserve the playing song");
        assert_eq!(game.hud().menu_music, MenuMusicStatus::Soundtrack);
        let mut order = Vec::new();
        for stage in 0..assets::SEGMENT_COUNT {
            order.push(crate::digital::track_for_scene(MusicState::Lowlands, stage));
        }
        order.extend([Track::MissionFailed, Track::GalacticDash, Track::HammondRocker]);
        let mut visited = Vec::new();
        for track in &order {
            game.step_menu_music(false);
            assert_eq!(game.menu_music_override(), *track as u8);
            assert_eq!(
                game.music_state(),
                if *track == Track::GalacticDash {
                    MusicState::Victory
                } else {
                    MusicState::Title
                }
            );
            expected.menu_music_track = *track as u8;
            assert_eq!(game, expected, "cycling must preserve the entire scene");
            assert!(!visited.contains(track), "repeated a track before wrapping");
            visited.push(*track);
        }
        assert_eq!(visited.len(), Track::ALL.len());
        assert_eq!(game.menu_music_override(), Track::HammondRocker as u8);
        assert_eq!(game.music_state(), MusicState::Title);
        for track in order.iter().rev().skip(1).chain(core::iter::once(&Track::HammondRocker)) {
            game.step_menu_music(true);
            expected.menu_music_track = *track as u8;
            assert_eq!(game, expected, "reverse navigation must preserve the scene");
        }
        game.step_menu_music(true);
        assert_eq!(game.menu_music_override(), Track::GalacticDash as u8);
        game.toggle_menu_music();
        expected.menu_soundtrack = false;
        expected.menu_music_track = Track::HammondRocker as u8;
        assert_eq!(game, expected, "disabling restores the title track only");
        assert_eq!(game.hud().menu_music, MenuMusicStatus::Title);
    }
}

#[test]
fn menu_music_toggle_is_ignored_outside_title_and_attract() {
    for mode in [
        Mode::Playing,
        Mode::Transition,
        Mode::Respawning,
        Mode::Victory,
        Mode::GameOver,
    ] {
        for track in crate::digital::Track::ALL {
            let mut game = Game::new();
            game.mode = mode;
            game.menu_ticks = crate::victory::FADE_TICKS;
            game.menu_music_track = track as u8;
            game.menu_soundtrack = true;
            let mut expected = Game::new();
            expected.mode = mode;
            expected.menu_ticks = crate::victory::FADE_TICKS;
            expected.menu_music_track = track as u8;
            expected.menu_soundtrack = true;
            let cue = game.music_state();
            assert_eq!(game.menu_music_override(), 255);
            game.toggle_menu_music();
            game.step_menu_music(false);
            game.step_menu_music(true);
            game.sync_menu_music(crate::digital::Track::LowlandApproach);
            assert_eq!(game.music_state(), cue);
            assert_eq!(game.menu_music_override(), 255);
            assert_eq!(game, expected, "ignored toggle changed {mode:?}");
        }
    }
}

#[test]
fn menu_music_selection_survives_scene_and_run_resets_until_reload() {
    use crate::digital::Track;
    let mut game = Game::new();
    game.toggle_menu_music();
    for track in &Track::ALL {
        game.sync_menu_music(*track);
        assert_eq!(game.menu_music_override(), *track as u8);
        let cue = game.music_state();
        for stage in [0, 1, 6, 10, 12, 14, 16] {
            game.reset_scene(Mode::Attract, stage, 0.0);
            assert_eq!(game.music_state(), cue);
            assert_eq!(game.menu_music_override(), *track as u8);
            assert!(game.menu_soundtrack_enabled());
        }
        game.reset_run();
        assert_eq!(game.music_state(), MusicState::Lowlands);
        assert_eq!(game.menu_music_override(), 255);
        assert!(!game.menu_soundtrack_enabled());
        game.mode = Mode::GameOver;
        assert_eq!(game.music_state(), MusicState::Defeat);
        assert_eq!(game.menu_music_override(), 255);
        game.reset_run();
        game.reset_scene(Mode::Title, 0, 0.0);
        assert_eq!(game.music_state(), cue);
        assert_eq!(game.menu_music_override(), *track as u8);
        assert!(game.menu_soundtrack_enabled());
        assert_eq!(Game::new().music_state(), MusicState::Title);
        assert_eq!(Game::new().menu_music_override(), Track::HammondRocker as u8);
        assert!(!Game::new().menu_soundtrack_enabled());
    }
}

pub(super) fn empty_segment(index: u8) -> [u8; assets::SEGMENT_SIZE] {
    let mut bytes = [0; assets::SEGMENT_SIZE];
    bytes[..4].copy_from_slice(b"SMS2");
    bytes[4] = index;
    bytes[6] = 5;
    let info = assets::preview_stage_info(index);
    bytes[5] = info.enemy_profile;
    bytes[8..16].copy_from_slice(&[
        info.enemy_profile,
        info.music_cue,
        info.bridge_profile,
        info.boss_kind,
        info.theme,
        info.next_theme,
        info.previous_theme,
        info.reserved,
    ]);
    bytes
}
#[cfg(feature = "host-tools")]
fn mission_segment(index: u8) -> [u8; assets::SEGMENT_SIZE] {
    enemies::authored::segment_bank(index)
}
#[cfg(not(feature = "host-tools"))]
fn mission_segment(index: u8) -> [u8; assets::SEGMENT_SIZE] {
    let mut bytes = empty_segment(index);
    bytes[5] = assets::preview_stage_info(index).enemy_profile;
    let mut records = [Spawn::default(); 64];
    let mut count = 0;
    if assets::preview_stage_info(index).boss_kind == 0 {
        for wave in 0..10u16 {
            for lane in 0..3i16 {
                records[count] = Spawn {
                    distance: 1200 + wave * 2700 + lane as u16 * 100,
                    kind: if wave % 3 == 2 {
                        assets::DIVER
                    } else {
                        assets::FIGHTER
                    },
                    x: (lane - 1) * 80,
                    y: if wave % 2 == 0 { 35 } else { -25 },
                    flags: if wave % 4 == 0 && lane == 1 { 1 } else { 0 },
                };
                count += 1;
            }
            if wave % 2 == 1 {
                records[count] = Spawn {
                    distance: 2400 + wave * 2700,
                    kind: assets::TURRET,
                    x: if wave % 4 == 1 { -95 } else { 95 },
                    y: -90,
                    flags: 0,
                };
                count += 1;
            }
        }
        for i in 0..6u16 {
            records[count] = Spawn {
                distance: 2200 + i * 4300,
                kind: if index == 2 {
                    assets::BUILDING
                } else {
                    assets::ROCK
                },
                x: if i % 2 == 0 { -70 } else { 70 },
                y: -110,
                flags: 0,
            };
            count += 1;
        }
    }
    records[..count].sort_unstable_by_key(|s| s.distance);
    bytes[7] = count as u8;
    for (i, r) in records[..count].iter().enumerate() {
        let p = 16 + i * 8;
        bytes[p..p + 2].copy_from_slice(&r.distance.to_le_bytes());
        bytes[p + 2] = r.kind;
        bytes[p + 3] = r.flags;
        bytes[p + 4..p + 6].copy_from_slice(&r.x.to_le_bytes());
        bytes[p + 6..p + 8].copy_from_slice(&r.y.to_le_bytes());
    }
    bytes
}
fn running() -> Game {
    let mut game = Game::new();
    game.reset_run();
    game.invulnerability = 0.0;
    game
}
/// Position hand-built fixtures using the explicit stage identity introduced
/// by the campaign. Transition fixtures remain attached to the outgoing stage.
trait RailTicks {
    fn rail_ticks(self) -> u32;
}
impl RailTicks for u32 {
    fn rail_ticks(self) -> u32 {
        self
    }
}
impl RailTicks for i32 {
    fn rail_ticks(self) -> u32 {
        self.try_into().unwrap()
    }
}
impl RailTicks for u16 {
    fn rail_ticks(self) -> u32 {
        self.into()
    }
}
impl RailTicks for f32 {
    fn rail_ticks(self) -> u32 {
        assert!(self >= 0.0 && self.fract() == 0.0, "whole rail units: {self}");
        self as u32
    }
}
fn set_rail(game: &mut Game, ticks: impl RailTicks) {
    let ticks = ticks.rail_ticks();
    let position = if game.mode == Mode::Transition {
        ticks.saturating_sub(1)
    } else {
        ticks
    };
    game.stage_id = (position / SECTION_TICKS as u32).min((assets::SEGMENT_COUNT - 1) as u32) as u8;
    game.stage_ticks = (ticks - game.stage_id as u32 * SECTION_TICKS as u32) as f32;
    game.stage_info = assets::preview_stage_info(game.stage_id);
}
/// Samples at a millisecond instant; wider values wrap like the 16-bit clock.
fn sample(game: &mut Game, bits: u8, ms: u32) {
    game.sample_input(InputSample {
        bits,
        pressed: 0,
        ms: ms as u16,
    });
}
fn queue_roll(game: &mut Game, direction: u8) {
    sample(game, direction, 100);
    sample(game, 0, 120);
    sample(game, direction, 200);
    sample(game, 0, 220);
}
#[test]
fn scenic_bridges_add_exactly_eight_seconds_and_keep_the_outgoing_checkpoint() {
    for outgoing in 0..assets::SEGMENT_COUNT - 1 {
        let mut game = running();
        let boundary = (outgoing as u32 + 1) * SECTION_TICKS as u32;
        set_rail(&mut game, boundary - 1);
        game.spawn_segment = outgoing;
        game.spawn_cursor = 17;
        game.score = 1234;
        game.shield = 61;
        game.boss_started = game.stage_info.boss_kind != 0;
        game.boss_defeated = game.boss_started;
        game.bosses[0].left = 0;
        game.bosses[0].right = 0;
        game.bosses[0].core = 0;
        let expected_shield = 61;
        let before_scene = game.scenery_ticks();
        let cue = game.music_state();
        let bytes = empty_segment(outgoing);
        let segment = Segment::new(&bytes).unwrap();
        game.tick(&segment, &test_bank(game.segment_index()));
        for elapsed in 0..TRANSITION_TICKS as u16 {
            let elapsed = f32::from(elapsed);
            assert_eq!(game.transition_progress(), Some((outgoing, elapsed)));
            assert_eq!(game.hud().distance, SECTION_TICKS as u16 * 8);
            assert_eq!(game.segment_index(), outgoing);
            assert_eq!(
                game.music_state(),
                if outgoing == 11 {
                    MusicState::from_cue(19).unwrap()
                } else {
                    cue
                }
            );
            assert_eq!(game.scenery_ticks(), before_scene + elapsed + 1.0);
            game.damage_player(100);
            assert_eq!(
                (game.shield, game.score, game.lives, game.bombs),
                (expected_shield, 1234, 3, 3)
            );
            game.tick(&segment, &test_bank(game.segment_index()));
        }
        assert_eq!(game.mode, Mode::Playing);
        assert_eq!(game.segment_index(), outgoing + 1);
        assert_eq!(game.stage_ticks, 0.0);
        assert_eq!(game.scenery_ticks(), 0.0);
        assert_eq!((game.spawn_segment, game.spawn_cursor), (outgoing + 1, 0));
        assert_eq!(
            (game.bosses[0].left, game.bosses[0].right, game.bosses[0].core),
            (40, 40, 120)
        );
        game.tick(&segment, &test_bank(game.segment_index())); // A stale outgoing view cannot spawn encounters.
        assert_eq!((game.stage_ticks, game.spawn_cursor), (1.0, 0));
        let mut incoming = empty_segment(outgoing + 1);
        incoming[7] = 1;
        incoming[18] = assets::FIGHTER; // An encounter at local distance zero.
        let incoming = Segment::new(&incoming).unwrap();
        game.tick(&incoming, &test_bank(game.segment_index()));
        assert_eq!(game.spawn_cursor, 1);
        assert_eq!(
            game.actors.iter().filter(|actor| actor.kind != 0).count(),
            1
        );
        let expected_z = 1784.0 - f32::from(test_bank(outgoing + 1).enemy(1).speed);
        assert!((expected_z - 64.0..=expected_z + 63.0).contains(&game.actors[0].pos.z));
        game.tick(&incoming, &test_bank(game.segment_index()));
        assert_eq!(
            game.actors.iter().filter(|actor| actor.kind != 0).count(),
            1
        );
    }
}
#[test]
fn crossing_exit_exposes_incoming_host_metadata_before_the_next_tick() {
    for outgoing in 0..assets::SEGMENT_COUNT - 1 {
        let mut game = running();
        set_rail(&mut game, (outgoing as u32 + 1) * SECTION_TICKS as u32 - 1);
        game.stage_ticks += 1.0;
        game.mode = Mode::Transition;
        game.transition_ticks = TRANSITION_TICKS - 1.0;
        game.boss_started = game.stage_info.boss_kind != 0;
        game.boss_defeated = game.boss_started;
        let bytes = empty_segment(outgoing);
        let segment = Segment::new(&bytes).unwrap();
        game.tick(&segment, &test_bank(outgoing));

        let incoming = assets::preview_stage_info(outgoing + 1);
        assert_eq!(game.mode, Mode::Playing);
        assert_eq!(game.segment_index(), outgoing + 1);
        assert_eq!(game.stage_info(), incoming);
        assert_eq!(game.simulation_profile(), incoming.simulation_profile());
        assert_eq!(
            game.music_state(),
            MusicState::from_cue(incoming.music_cue).unwrap()
        );
        assert_eq!(
            game.sky_color(),
            crate::scenery::sky_color(incoming.theme, None)
        );
        assert_eq!(game.hud().boss_kind, incoming.boss_kind);
    }
}
#[test]
fn bridge_entry_removes_hostiles_before_live_bombs_and_keeps_player_projectiles() {
    let mut game = running();
    set_rail(&mut game, SECTION_TICKS - 1.0);
    game.actors[0] = enemy(assets::FIGHTER, 0, 0, 180);
    game.shots[0] = Shot {
        pos: game.player,
        kind: 2,
        damage: 100,
        ..Shot::EMPTY
    };
    game.shots[1] = Shot {
        pos: Vec3 {
            x: 60.0,
            y: 10.0,
            z: 400.0,
        },
        kind: 3,
        damage: 4,
        ..Shot::EMPTY
    };
    game.pickups[0] = Pickup {
        pos: game.player,
        kind: 1,
    };
    game.controls.flags |= BOMB_PENDING;
    let bytes = empty_segment(0);
    game.tick(
        &Segment::new(&bytes).unwrap(),
        &test_bank(game.segment_index()),
    );
    assert!(game.actors.iter().all(|actor| actor.kind == 0));
    assert!(game.shots.iter().all(|shot| shot.kind != 2));
    assert!(game.pickups.iter().all(|pickup| pickup.kind == 0));
    assert_eq!(game.shots[1].pos.z, 432.0);
    assert_eq!(game.shots[1].kind, 3);
    assert_eq!(
        game.missile_target(game.player, &mut 0, &test_bank(game.segment_index())),
        None
    );
    assert_eq!((game.shield, game.score, game.bombs), (100, 0, 2));
    assert!(game.explosions.iter().any(|explosion| explosion.ticks != 0.0));
    assert_eq!(game.take_presentation_event(), PresentationEvent::Bomb);
}
#[test]
fn all_controls_and_double_taps_behave_identically_across_both_bridge_seams() {
    for entering in [true, false] {
        let mut game = running();
        if entering {
            set_rail(&mut game, SECTION_TICKS - 2.0);
        } else {
            game.mode = Mode::Transition;
            set_rail(&mut game, SECTION_TICKS);
            game.transition_ticks = TRANSITION_TICKS - 2.0;
        }
        let mut reference = running();
        set_rail(&mut reference, 1000);
        let banks = [empty_segment(0), empty_segment(1)];
        for (tick, bits) in [
            LEFT | FIRE,
            0,
            LEFT | FIRE,
            UP | FIRE,
            RIGHT | FIRE,
            0,
            RIGHT,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            // The initial charged shot and each two-tap gesture crosses a seam.
            let ms = 2200 + tick as u32 * 20;
            sample(&mut game, bits, ms);
            sample(&mut reference, bits, ms);
            game.tick(
                &Segment::new(&banks[game.segment_index() as usize]).unwrap(),
                &test_bank(game.segment_index()),
            );
            reference.tick(
                &Segment::new(&banks[0]).unwrap(),
                &test_bank(reference.segment_index()),
            );
            assert_eq!(game.player, reference.player);
            assert_eq!(game.flight, reference.flight);
            assert_eq!(game.roll_ticks, reference.roll_ticks);
            assert_eq!(game.bombs, reference.bombs);
            assert_eq!(
                game.take_presentation_event(),
                reference.take_presentation_event()
            );
            assert_eq!(game.controls.charge(), reference.controls.charge());
            for (actual, expected) in game.shots.iter().zip(&reference.shots) {
                assert_eq!(
                    (actual.kind, actual.pos, actual.damage),
                    (expected.kind, expected.pos, expected.damage)
                );
            }
            while let Some(expected) = reference.pop_audio() {
                assert_eq!(game.pop_audio(), Some(expected));
            }
            assert!(game.pop_audio().is_none());
        }
        assert_eq!(game.bombs, 2);
        assert!(game.roll_ticks > 0.0);
    }
}
#[test]
fn all_eighteen_checkpoints_restore_stage_encounters_and_bosses_after_repeated_deaths() {
    for stage in 0..assets::SEGMENT_COUNT {
        let mut game = running();
        set_rail(&mut game, stage as u32 * SECTION_TICKS as u32 + 2200);
        game.score = 12345;
        for remaining in [2, 1] {
            game.boss_started = true;
            game.bosses[0].left = 0;
            game.bosses[0].right = 3;
            game.bosses[0].core = 7;
            game.spawn_cursor = 20;
            game.actors[0] = enemy(assets::FIGHTER, 0, 0, 800);
            game.shots[0].kind = 2;
            game.invulnerability = 0.0;
            game.damage_player(100);
            assert_eq!(game.mode, Mode::Respawning);
            assert_eq!(game.lives, remaining);
            game.respawn();
            assert_eq!(game.stage_id, stage);
            assert_eq!(game.stage_info, assets::preview_stage_info(stage));
            assert_eq!(game.stage_ticks, 0.0);
            assert_eq!(game.scenery_ticks(), 0.0);
            assert_eq!((game.spawn_segment, game.spawn_cursor), (stage, 0));
            assert_eq!(
                (game.bosses[0].left, game.bosses[0].right, game.bosses[0].core),
                (40, 40, 120)
            );
            assert!(!game.boss_started && !game.boss_defeated);
            assert!(game.actors.iter().all(|actor| actor.kind == 0));
            assert!(game.shots.iter().all(|shot| shot.kind == 0));
            assert_eq!(game.score, 12345);
        }
    }
}
#[test]
fn all_boss_gates_start_on_time_and_allow_early_or_late_kills() {
    for stage in [3u8, 7, 11, 16, 17] {
        for early in [true, false] {
            let bytes = empty_segment(stage);
            let segment = Segment::new(&bytes).unwrap();
            let bank = test_bank(stage);
            let mut game = running();
            set_rail(
                &mut game,
                stage as u32 * SECTION_TICKS as u32
                    + if stage >= 16 {
                        SPACE_BOSS_START_TICKS as u32
                    } else {
                        BOSS_START_TICKS as u32
                    }
                    - 2,
            );
            game.tick(&segment, &bank);
            assert!(!game.boss_started);
            game.tick(&segment, &bank);
            assert!(game.boss_started);
            assert_eq!(
                game.simulation_profile(),
                game.stage_info.simulation_profile()
            );
            assert_eq!(game.hud().boss_kind, game.stage_info.boss_kind);
            assert_eq!(game.hud().boss_shield, 100);
            let boundary = (stage as u32 + 1) * SECTION_TICKS as u32;
            if early {
                game.bosses[0].left = 0;
                game.bosses[0].right = 0;
                game.bosses[0].core = 0;
                game.check_boss_death();
                game.tick(&segment, &bank);
                assert_eq!(
                    game.mode,
                    Mode::Playing,
                    "early kill must retain the stage duration"
                );
                set_rail(&mut game, boundary - 1);
            } else {
                set_rail(&mut game, boundary - 1);
                let animation = game.ticks;
                let before_z = game.bosses[0].pos.z;
                for _ in 0..80 {
                    game.tick(&segment, &bank);
                }
                assert_eq!(game.mode, Mode::Playing);
                assert_eq!(game.stage_ticks, SECTION_TICKS);
                assert_eq!(game.ticks, animation + 80.0);
                assert!(
                    game.bosses[0].pos.z < before_z,
                    "combat keeps advancing while the route is held"
                );
                game.bosses[0].left = 0;
                game.bosses[0].right = 0;
                game.bosses[0].core = 0;
                game.check_boss_death();
            }
            if stage == 17 {
                for _ in 0..2 {
                    while game.boss_split_ticks != 0.0 { game.tick(&segment, &bank); }
                    for boss in &mut game.bosses { boss.left = 0; boss.right = 0; boss.core = 0; }
                    game.check_boss_death();
                }
            }
            game.tick(&segment, &bank);
            assert_eq!(game.stage_ticks, SECTION_TICKS);
            assert_eq!(
                game.mode,
                if stage == assets::SEGMENT_COUNT - 1 {
                    Mode::Victory
                } else {
                    Mode::Transition
                }
            );
            assert_eq!(game.score, units(5000));
        }
    }
}
#[test]
fn act_clear_awards_a_life_without_repeating_the_boss_refill() {
    for stage in [3u8, 7, 11, 16] {
        for (bombs, lives, expected_lives) in [(0, 1, 2), (1, 2, 3), (3, 3, 3)] {
            let bytes = empty_segment(stage);
            let segment = Segment::new(&bytes).unwrap();
            let bank = test_bank(stage);
            let mut game = running();
            set_rail(&mut game, (stage as u32 + 1) * SECTION_TICKS as u32 - 1);
            game.boss_started = true;
            game.boss_defeated = true;
            game.shield = 17;
            game.bombs = bombs;
            game.lives = lives;
            game.score = 4567;
            game.tick(&segment, &bank);
            assert_eq!(game.mode, Mode::Transition);
            assert_eq!(
                (game.shield, game.bombs, game.lives),
                (17, bombs, expected_lives)
            );
            game.shield = 72;
            game.bombs = 0;
            game.lives = 1;
            for _ in 0..TRANSITION_TICKS as u32 {
                game.tick(&segment, &bank);
            }
            assert_eq!(
                (game.shield, game.bombs, game.lives, game.score),
                (72, 0, 1, 4567)
            );
            assert_eq!(game.stage_id, stage + 1);
            let incoming = empty_segment(stage + 1);
            let incoming = Segment::new(&incoming).unwrap();
            game.bind_stage(&incoming);
            assert_eq!(game.stage_info, assets::preview_stage_info(stage + 1));
            assert_eq!(
                game.simulation_profile(),
                game.stage_info.simulation_profile()
            );
            assert_eq!(
                game.music_state(),
                MusicState::from_cue(game.stage_info.music_cue).unwrap()
            );
        }
    }
}
#[test]
fn every_boss_refills_immediately_once_by_projectile_or_finishing_bomb() {
    for stage in [3, 7, 11, 16, 17] {
        for use_bomb in [false, true] {
            let mut game = Game::preview_at_for_test(stage);
            let bank = test_bank(stage);
            game.boss_started = true;
            game.bosses[0].left = 0;
            game.bosses[0].right = 0;
            game.bosses[0].core = if use_bomb { 8 } else { 4 };
            game.bosses[0].pos.z = 680.0;
            game.shield = 17;
            game.bombs = 1;
            game.lives = 2;
            game.shots[1] = Shot {
                kind: 2,
                ..Shot::EMPTY
            };
            if use_bomb {
                game.bomb(&bank);
            } else {
                game.shots[0] = Shot {
                    pos: Vec3 { x: 0.0, y: 0.0, z: 450.0 },
                    kind: 1,
                    damage: 4,
                    ..Shot::EMPTY
                };
                game.update_shots(&bank);
            }
            assert_eq!(game.boss_defeated, stage != 17, "stage {stage}, bomb {use_bomb}");
            let reward = if stage == 17 { 0 } else { units(5000) };
            if stage == 17 { assert_eq!((game.boss_phase, game.boss_split_ticks), (1, 50.0)); }
            assert_eq!(
                (game.shield, game.bombs, game.lives, game.score),
                (100, 3, 2, reward)
            );
            assert!(game.shots.iter().all(|s| s.kind != 2));
            game.shield = 73;
            game.bombs = 0;
            game.check_boss_death();
            assert_eq!((game.shield, game.bombs, game.score), (73, 0, reward));
        }
    }
}

#[test]
fn doubled_boss_health_keeps_a_normalized_hud_until_the_last_hit() {
    let mut game = running();
    assert_eq!(
        (game.bosses[0].left, game.bosses[0].right, game.bosses[0].core),
        (40, 40, 120)
    );
    assert_eq!(game.hud().boss_shield, 0);
    game.boss_started = true;
    assert_eq!(game.hud().boss_shield, 100);
    game.bosses[0].left = 0;
    game.bosses[0].right = 0;
    for (health, percent) in [(120, 60), (119, 60), (2, 1), (1, 1), (0, 0)] {
        game.bosses[0].core = health;
        assert_eq!(game.hud().boss_shield, percent);
    }
}

#[test]
fn each_boss_has_a_distinct_side_and_exposed_core_attack() {
    for (stage, rate, side_shots, core_rate, core_shots) in
        [(3, 50, 1, 50, 2), (7, 45, 3, 45, 1), (11, 40, 2, 25, 1)]
    {
        let mut game = running();
        set_rail(&mut game, stage as f32 * SECTION_TICKS + BOSS_START_TICKS);
        game.bosses[0].pos.z = 680.0;
        game.ticks = rate as f32 - 1.0;
        game.update_boss();
        assert!(game.shots.iter().all(|shot| shot.kind == 0));
        game.ticks = rate as f32;
        game.update_boss();
        assert_eq!(
            game.shots.iter().filter(|shot| shot.kind == 2).count(),
            side_shots
        );
        if stage != 11 {
            assert!(game.shots[..side_shots]
                .iter()
                .all(|shot| shot.pos.x == BOSS_TURRET_X));
        }
        if stage == 7 {
            let mut dx: std::vec::Vec<_> = game.shots[..3].iter().map(|shot| shot.dx).collect();
            dx.sort_by(f32::total_cmp);
            // The fan spreads two units a beat either side of the aimed shot,
            // within the hostile shots' 8-unit sideways limit. The aim from
            // the right pylon is now continuous (-6.26, formerly truncated to
            // -6), so the outer inward shot meets that limit.
            crate::assert_near!(dx[0], (dx[1] - 2.0).max(-8.0), 1e-4);
            crate::assert_near!(dx[2], (dx[1] + 2.0).min(8.0), 1e-4);
            assert!(dx[0] < dx[1] && dx[1] < dx[2], "three distinct fan shots: {dx:?}");
            assert!(
                dx[1] < 0.0,
                "the fan aims inward from the right reactor pylon"
            );
        }
        game.shots.fill(Shot::EMPTY);
        game.bosses[0].left = 0;
        game.bosses[0].right = 0;
        game.ticks = core_rate as f32;
        game.update_boss();
        assert_eq!(
            game.shots.iter().filter(|shot| shot.kind == 2).count(),
            core_shots
        );
        assert!(game.shots[..core_shots]
            .iter()
            .all(|shot| shot.pos.z == 480.0));
    }
}
#[test]
fn checkpoints_and_carrier_start_use_combat_distance_after_bridges() {
    let banks = [empty_segment(10), empty_segment(11)];
    let mut before = running();
    set_rail(&mut before, SECTION_TICKS * 11.0 - 1.0);
    before.damage_player(100);
    before.respawn();
    assert_eq!(before.stage_ticks, 0.0);
    assert_eq!(before.scenery_ticks(), 0.0);
    let mut game = running();
    set_rail(&mut game, SECTION_TICKS * 11.0 - 1.0);
    game.tick(
        &Segment::new(&banks[0]).unwrap(),
        &test_bank(game.segment_index()),
    );
    for _ in 0..TRANSITION_TICKS as u32 {
        game.tick(
            &Segment::new(&banks[0]).unwrap(),
            &test_bank(game.segment_index()),
        );
        assert!(!game.boss_started);
    }
    for _ in 0..BOSS_START_TICKS as u32 - 1 {
        game.tick(
            &Segment::new(&banks[1]).unwrap(),
            &test_bank(game.segment_index()),
        );
        assert!(!game.boss_started);
    }
    game.tick(
        &Segment::new(&banks[1]).unwrap(),
        &test_bank(game.segment_index()),
    );
    assert!(game.boss_started);
    assert_eq!(game.stage_ticks, BOSS_START_TICKS);
    game.damage_player(100);
    game.respawn();
    assert_eq!(game.stage_ticks, 0.0);
    assert_eq!(game.transition_progress(), None);
    assert_eq!(game.scenery_ticks(), 0.0);
    set_rail(&mut game, MISSION_TICKS - 1);
    game.boss_defeated = true;
    game.tick(
        &Segment::new(&banks[1]).unwrap(),
        &test_bank(game.segment_index()),
    );
    assert_eq!(game.mode, Mode::Victory);
    assert_eq!(game.scenery_ticks(), SECTION_TICKS);
}
#[derive(Debug, PartialEq)]
struct TerrainCapture {
    faces: [([Vec3; 3], u8); 54],
    count: usize,
}
impl GeometrySink for TerrainCapture {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
        assert_eq!(
            flags,
            0 | if flags & STATIC_SKY != 0 {
                STATIC_SKY
            } else {
                crate::EXTERIOR_TERRAIN
            }
        );
        assert!(
            self.count < self.faces.len(),
            "terrain exceeded its face reservation"
        );
        self.faces[self.count] = ([a, b, c], color);
        self.count += 1;
    }
}
fn theme_stage(theme: u8) -> u8 {
    [0, 2, 6, 10, 1, 4, 5, 7, 8, 9, 3, 11][theme as usize]
}
fn terrain_scene(style: u8, ticks: u16) -> TerrainCapture {
    let mut bytes = empty_segment(theme_stage(style));
    bytes[6] = [5, 9, 11, 6, 3, 11, 9, 12, 11, 4, 9, 6][style as usize];
    let segment = Segment::new(&bytes).unwrap();
    let mut game = Game::new();
    set_rail(&mut game, ticks);
    let mut capture = TerrainCapture {
        faces: [([Vec3::default(); 3], 0); 54],
        count: 0,
    };
    game.terrain(&mut capture, &segment);
    capture
}
#[test]
fn terrain_profile_is_bounded_repeatable_and_asymmetric() {
    for style in 0..assets::FIRST_ORBITAL_THEME {
        let (low, high) = match style {
            0 => (-105, 23),
            1 => (96, 160),
            2 | 3 => (-105, -41),
            4 => (-70, 122),
            5 => (-80, 112),
            6 => (-60, 36),
            7 => (-40, 88),
            8 => (-90, 70),
            9 => (-100, 92),
            10 => (72, 160),
            _ => (-105, -9),
        };
        let mut seen_low = false;
        let mut seen_high = false;
        let mut different_sides = false;
        for row in 0..16 {
            let left = terrain_height(row, false, style);
            let right = terrain_height(row, true, style);
            assert!((low..=high).contains(&left));
            assert!((low..=high).contains(&right));
            assert_eq!(terrain_height(row + 16, false, style), left);
            assert_eq!(terrain_height(row + 7, false, style), right);
            seen_low |= left == low;
            seen_high |= left == high;
            different_sides |= left != right;
        }
        assert!(seen_low && seen_high && different_sides);
    }
}
#[test]
fn terrain_keeps_the_flight_lane_flat_within_its_face_budget() {
    for style in 0..assets::FIRST_ORBITAL_THEME {
        for ticks in [0, 1, 63, 64, 1023, 3750, 14999] {
            let scene = terrain_scene(style, ticks);
            assert_eq!(scene, terrain_scene(style, ticks));
            assert_eq!(
                scene.count,
                if matches!(style, 1 | 2 | 6 | 7 | 10) {
                    54
                } else {
                    38
                }
            );
            let surface = &scene.faces[..scene.count - 14];
            let mut raised = false;
            for (points, color) in surface {
                assert!(*color < 16);
                for point in points {
                    if point.x.abs() <= 145.0 {
                        let guide = matches!(style, 2 | 6 | 7) && matches!(point.x.abs(), 95.0 | 100.0);
                        assert_eq!(point.y, if guide { -103.0 } else { -105.0 });
                    } else {
                        raised |= point.y > -105.0;
                    }
                }
            }
            assert!(raised, "each view must contain actual raised geometry");
            assert!(
                surface.chunks_exact(2).any(|pair| pair[0].1 != pair[1].1),
                "raised facets need distinct flat colors"
            );
        }
    }
}
#[test]
fn adjacent_terrain_bands_share_exact_edges() {
    for style in 0..assets::FIRST_ORBITAL_THEME {
        for ticks in [0, 19, 63, 64, 511, 3750, 14999] {
            let scene = terrain_scene(style, ticks);
            let faces_per_band = (scene.count - 14) / 4;
            for band in 0..3 {
                let left = &scene.faces[band * faces_per_band..(band + 1) * faces_per_band];
                let right = &scene.faces[(band + 1) * faces_per_band..(band + 2) * faces_per_band];
                let shared_z = 40.0 + (band as f32 + 1.0) * 512.0 - ((ticks & 63) * 8) as f32;
                for (from, to) in [(left, right), (right, left)] {
                    let mut shared = 0;
                    for point in from.iter().flat_map(|face| face.0.iter()) {
                        if point.z == shared_z {
                            assert!(to
                                .iter()
                                .flat_map(|face| face.0.iter())
                                .any(|other| other == point));
                            shared += 1;
                        }
                    }
                    assert!(shared >= 4);
                }
            }
        }
    }
}
#[test]
fn terrain_scrolls_continuously_across_row_replacement() {
    for style in 0..assets::FIRST_ORBITAL_THEME {
        // Includes the old 20-tick reset and two complete 64-tick rows.
        for tick in 0..130 {
            let before = terrain_scene(style, tick);
            let after = terrain_scene(style, tick + 1);
            let per_band = (before.count - 14) / 4;
            let retired = if tick & 63 == 63 { per_band } else { 0 };
            for i in 0..before.count - 14 - retired {
                let (old_points, old_color) = before.faces[i + retired];
                let (new_points, new_color) = after.faces[i];
                assert_eq!(
                    old_color, new_color,
                    "facet color must remain world anchored"
                );
                for corner in 0..3 {
                    let mut translated = old_points[corner];
                    translated.z -= SPEED;
                    assert_eq!(translated, new_points[corner], "style {style}, tick {tick}");
                }
            }
        }
    }
}
#[test]
fn clouds_remain_in_the_sky_behind_scenery_with_shared_facet_edges() {
    for theme in 0..assets::FIRST_ORBITAL_THEME {
        for face in 5..14 {
            let (points, color) = backdrop_face(theme, face);
            assert!(CLOUD_COLORS[theme as usize].contains(&color));
            for point in points {
                assert!(
                    point.z > 2400.0,
                    "clouds must be behind gameplay and mountains"
                );
                let (_, screen_y) = crate::projection::project(point);
                assert!(
                        (24.0..90.0).contains(&screen_y),
                        "cloud must stay above the horizon and below attract labels: theme {theme}, point {point:?}, screen {screen_y}"
                    );
            }
        }
        for cloud in 0..3 {
            let first = backdrop_face(theme, 5 + cloud * 3).0;
            let second = backdrop_face(theme, 6 + cloud * 3).0;
            let third = backdrop_face(theme, 7 + cloud * 3).0;
            for (a, b) in [(first, second), (second, third)] {
                let shared: Vec<_> = a.iter().copied().filter(|p| b.contains(p)).collect();
                assert_eq!(
                    shared.len(),
                    2,
                    "adjacent cloud facets share one complete edge"
                );
                let edge = (0..3)
                    .find_map(|i| {
                        let pair = (a[i], a[(i + 1) % 3]);
                        (shared.contains(&pair.0) && shared.contains(&pair.1)).then_some(pair)
                    })
                    .unwrap();
                assert!(
                    (0..3).any(|i| (b[i], b[(i + 1) % 3]) == (edge.1, edge.0)),
                    "camera-facing neighbors traverse their shared edge in opposite directions"
                );
            }
        }
    }
}
#[test]
fn backdrop_screen_geometry_follows_only_the_sky_parallax_across_camera_modes() {
    struct SkyCapture {
        faces: [([Vec3; 3], u8); 14],
        count: usize,
    }
    impl GeometrySink for SkyCapture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            if flags & STATIC_SKY != 0 {
                self.faces[self.count] = ([a, b, c], color);
                self.count += 1;
            }
        }
    }
    let bytes = model_bank_for_tests();
    let bank = AssetBank::new(&bytes).unwrap();
    for mode in [
        Mode::Title,
        Mode::Attract,
        Mode::Playing,
        Mode::Respawning,
        Mode::Victory,
        Mode::GameOver,
    ] {
        for player_y in [-65.0f32, -1.0, 0.0, 1.0, 65.0] {
            for ticks in (0..12).flat_map(|stage| {
                let stage = stage as f32;
                [
                    stage * SECTION_TICKS,
                    stage * SECTION_TICKS + 31.0,
                    (stage + 1.0) * SECTION_TICKS - 1.0,
                ]
            }) {
                let mut game = Game::new();
                game.mode = mode;
                game.player.y = player_y;
                game.player.x = if player_y < 0.0 { -100.0 } else { 100.0 };
                set_rail(&mut game, ticks);
                game.ticks = ticks;
                let theme = game.stage_info.theme;
                // The foreground camera never moves the backdrop directly;
                // only its separate parallax offset reaches these faces.
                let [dx, dy] = game.sky_parallax();
                if matches!(mode, Mode::Title | Mode::Attract) {
                    assert!((-64.0..=64.0).contains(&dx));
                    assert!((-8.0..=8.0).contains(&dy));
                } else {
                    assert_eq!([dx, dy], [game.player.x, player_y / 2.0]);
                    assert_eq!(game.scenery_camera_y(), 40.0 + player_y / 4.0);
                }
                let expected: [_; 14] = core::array::from_fn(|face| {
                    let (points, color) = backdrop_face(theme, face as u8);
                    (
                        points.map(|point| Vec3 {
                            x: point.x - dx,
                            y: point.y - dy,
                            z: point.z,
                        }),
                        color,
                    )
                });
                let segment_bytes = empty_segment(game.segment_index());
                let segment = Segment::new(&segment_bytes).unwrap();
                let mut capture = SkyCapture {
                    faces: [([Vec3::default(); 3], 0); 14],
                    count: 0,
                };
                game.render(&mut capture, &bank, &segment);
                assert_eq!(capture.count, 14);
                assert_eq!(capture.faces, expected);
            }
        }
    }
}
#[test]
fn clouds_are_visible_and_nearer_geometry_occludes_them() {
    for theme in 0..assets::FIRST_ORBITAL_THEME {
        let mut renderer = crate::render::Renderer::new();
        let (cloud, color) = backdrop_face(theme, 8);
        let near = cloud.map(|p| Vec3 {
            x: p.x / 2.0,
            y: p.y / 2.0,
            z: p.z / 2.0,
        });
        // Submit the nearer triangle first to exercise the depth sort.
        renderer.triangle(near[0], near[1], near[2], 6, 0);
        renderer.triangle(cloud[0], cloud[1], cloud[2], color, 0);
        assert_eq!(renderer.triangle_count, 2);
        renderer.finish();
        let mut cloud_only = crate::render::Renderer::new();
        cloud_only.triangle(cloud[0], cloud[1], cloud[2], color, 0);
        let mut near_only = crate::render::Renderer::new();
        near_only.triangle(near[0], near[1], near[2], 6, 0);
        let mut overlap = 0;
        for band in 0..25 {
            let mut actual = [0; crate::render::BAND_PIXELS];
            let mut distant = [0; crate::render::BAND_PIXELS];
            let mut foreground = [0; crate::render::BAND_PIXELS];
            renderer.render_band(band, &mut actual);
            cloud_only.render_band(band, &mut distant);
            near_only.render_band(band, &mut foreground);
            for pixel in 0..actual.len() {
                let expected = if foreground[pixel] == 6 {
                    6
                } else {
                    distant[pixel]
                };
                assert_eq!(actual[pixel], expected);
                if foreground[pixel] == 6 && distant[pixel] == color {
                    overlap += 1;
                }
            }
        }
        assert!(overlap > 0, "nearer geometry must visibly cover the cloud");
    }
}
#[test]
fn section_themes_are_distinct_compact_and_keep_all_backdrop_facets_cacheable() {
    let bytes = model_bank_for_tests();
    let bank = AssetBank::new(&bytes).unwrap();
    for theme in 0..assets::FIRST_ORBITAL_THEME {
        let mut game = running();
        set_rail(&mut game, theme_stage(theme) as f32 * SECTION_TICKS + 500.0);
        assert_eq!(game.sky_color(), SKY_COLORS[theme as usize]);
        let colors = [
            game.sky_color(),
            CLOUD_COLORS[theme as usize][0],
            CLOUD_COLORS[theme as usize][1],
        ];
        // Black is an intentional shadow facet in the orange ash landscape;
        // it occupies the VIC background slot rather than a nonblack palette.
        assert!(colors.iter().all(|color| *color < 16));
        assert_ne!(colors[0], colors[1]);
        assert_ne!(colors[0], colors[2]);
        assert_ne!(colors[1], colors[2]);
        for other in 0..theme {
            let horizon: [_; 5] = core::array::from_fn(|face| backdrop_face(theme, face as u8).0);
            let clouds: [_; 9] =
                core::array::from_fn(|face| backdrop_face(theme, 5 + face as u8).0);
            assert_ne!(
                horizon,
                core::array::from_fn(|face| backdrop_face(other, face as u8).0)
            );
            assert_ne!(
                clouds,
                core::array::from_fn(|face| backdrop_face(other, 5 + face as u8).0)
            );
        }
        let mut renderer = crate::render::Renderer::new();
        renderer.begin(game.sky_color());
        for face in 0..14 {
            let (points, color) = backdrop_face(theme, face);
            renderer.triangle(points[0], points[1], points[2], color, STATIC_SKY);
        }
        assert_eq!(
            renderer.triangle_count, 14,
            "theme {theme} lost a projected backdrop facet"
        );
        renderer.finish();
        for band in 0..25 {
            let mut pixels = [0; crate::render::BAND_PIXELS];
            renderer.render_band(band, &mut pixels);
            for cell in 0..40 {
                let mut colors = 0u16;
                for row in 0..8 {
                    for column in 0..4 {
                        colors |= 1 << pixels[row * 160 + cell * 4 + column];
                    }
                }
                assert!(
                    (colors & !1).count_ones() <= 3,
                    "backdrop palette overflow: theme {theme}, band {band}, cell {cell}"
                );
            }
        }
        let segment_bytes = empty_segment(theme_stage(theme));
        let segment = Segment::new(&segment_bytes).unwrap();
        renderer.begin(game.sky_color());
        game.render(&mut renderer, &bank, &segment);
        assert_eq!(renderer.dropped, 0);
    }
    assert!(
        core::mem::size_of_val(&SKY_COLORS)
            + core::mem::size_of_val(&HORIZON_COLORS)
            + core::mem::size_of_val(&CLOUD_COLORS)
            + core::mem::size_of_val(&HORIZONS)
            + core::mem::size_of_val(&CLOUD_CENTERS)
            + core::mem::size_of_val(&CLOUD_OUTLINES)
            <= 648
    );
}
#[test]
fn gameplay_backdrop_drifts_opposite_to_the_ship_while_terrain_stays_fixed() {
    #[derive(Default)]
    struct Capture(std::vec::Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }
    for stage in [0u8, 2, 6, 12] {
        let bytes = mission_segment(stage);
        let segment = Segment::new(&bytes).unwrap();
        // Sideways movement alone: the camera is unchanged, so terrain and
        // scenery must be identical while every backdrop face shifts left.
        let mut centered = Game::preview_at_for_test(stage);
        let mut moved = Game::preview_at_for_test(stage);
        centered.player.y = -64.0;
        moved.player.x = 100.0;
        moved.player.y = -64.0;
        assert_eq!(centered.sky_parallax(), [0.0, -32.0]);
        assert_eq!(moved.sky_parallax(), [100.0, -32.0]);
        let mut before = Capture::default();
        centered.render_scenery(&mut before, &segment);
        let mut after = Capture::default();
        moved.render_scenery(&mut after, &segment);
        assert_eq!(before.0.len(), after.0.len());
        let mut drifted = 0;
        for (old, new) in before.0.iter().zip(&after.0) {
            assert_eq!((old.1, old.2), (new.1, new.2));
            let backdrop = old.2 & STATIC_SKY != 0;
            for (a, b) in old.0.iter().zip(&new.0) {
                if backdrop {
                    assert_eq!((b.x, b.y, b.z), (a.x - 100.0, a.y, a.z), "stage {stage}");
                } else {
                    assert_eq!(a, b, "stage {stage}: terrain or scenery drifted");
                }
            }
            drifted += usize::from(backdrop);
        }
        assert!(drifted >= 10, "stage {stage} has no drifting backdrop");
        // Climbing lowers the backdrop (the camera also rises, moving terrain).
        let level = Game::preview_at_for_test(stage);
        let mut climbing = Game::preview_at_for_test(stage);
        climbing.player.y = 64.0;
        let mut before = Capture::default();
        level.render_scenery(&mut before, &segment);
        let mut after = Capture::default();
        climbing.render_scenery(&mut after, &segment);
        for (old, new) in before.0.iter().zip(&after.0) {
            if old.2 & STATIC_SKY != 0 {
                for (a, b) in old.0.iter().zip(&new.0) {
                    assert_eq!((b.x, b.y, b.z), (a.x, a.y - 32.0, a.z), "stage {stage}");
                }
            }
        }
    }
}
#[test]
fn menu_camera_sways_gently_without_following_the_player() {
    for (mode, base) in [(Mode::Title, 0.0f32), (Mode::Attract, 40.0)] {
        let mut game = Game::new();
        game.mode = mode;
        let mut minimum = [f32::MAX; 3];
        let mut maximum = [f32::MIN; 3];
        let mut previous = [base, 0.0, 0.0];
        for tick in 0..=1024 {
            game.ticks = tick as f32;
            game.player.x = -100.0;
            game.player.y = -65.0;
            let [dx, dy] = game.sky_parallax();
            let current = [game.scenery_camera_y(), dx, dy];
            game.player.x = 100.0;
            game.player.y = 65.0;
            assert_eq!(game.scenery_camera_y(), current[0]);
            assert_eq!(game.sky_parallax(), [dx, dy]);
            for axis in 0..3 {
                minimum[axis] = minimum[axis].min(current[axis]);
                maximum[axis] = maximum[axis].max(current[axis]);
                assert!(
                    (current[axis] - previous[axis]).abs() <= [1.0, 2.0, 1.0][axis],
                    "abrupt menu camera step: {mode:?}, tick {tick}, axis {axis}"
                );
            }
            previous = current;
        }
        // The continuous sine reaches its extremes on whole beats.
        for (axis, (low, high)) in [(base - 4.0, base + 4.0), (-64.0, 64.0), (-8.0, 8.0)]
            .into_iter()
            .enumerate()
        {
            crate::assert_near!(minimum[axis], low, 1e-3);
            crate::assert_near!(maximum[axis], high, 1e-3);
        }
        crate::assert_near!(previous[0], base, 1e-3);
        crate::assert_near!(previous[1], 0.0, 1e-3);
        crate::assert_near!(previous[2], 0.0, 1e-3);
        game.ticks = f32::from(u16::MAX);
        assert!((game.scenery_camera_y() - base).abs() <= 1.0);
        let [dx, dy] = game.sky_parallax();
        assert!(
            dx.abs() <= 2.0 && dy.abs() <= 1.0,
            "clock wrap must stay smooth"
        );
    }
}
#[test]
fn menu_camera_moves_foreground_and_terrain_together() {
    #[derive(Default)]
    struct Capture(std::vec::Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(0);
    for mode in [Mode::Title, Mode::Attract] {
        let mut game = Game::new();
        game.mode = mode;
        if mode == Mode::Attract {
            let mut hidden_player = Capture::default();
            game.render_foreground(&mut hidden_player, &bank, 174);
            assert!(
                hidden_player.0.is_empty(),
                "attract must not draw the player"
            );
            game.actors[0] = enemy(assets::FIGHTER, 30, 10, 500);
        }
        let mut foreground = Capture::default();
        let mut scenery = Capture::default();
        game.render_foreground(&mut foreground, &bank, 174);
        game.render_scenery(&mut scenery, &segment);
        assert!(!foreground.0.is_empty());
        let base_camera = game.scenery_camera_y();
        for tick in [256.0, 768.0] {
            // Hold simulation geometry fixed; these phases also preserve the
            // title ship's exhaust animation while the camera rises and falls.
            game.ticks = tick;
            let camera_delta = game.scenery_camera_y() - base_camera;
            let [dx, dy] = game.sky_parallax();
            assert_ne!(camera_delta, 0.0);
            let mut moved_foreground = Capture::default();
            let mut moved_scenery = Capture::default();
            game.render_foreground(&mut moved_foreground, &bank, 174);
            game.render_scenery(&mut moved_scenery, &segment);
            for (before, after, backdrop_allowed) in [
                (&foreground.0, &moved_foreground.0, false),
                (&scenery.0, &moved_scenery.0, true),
            ] {
                assert_eq!(before.len(), after.len());
                for (old, new) in before.iter().zip(after) {
                    assert_eq!((old.1, old.2), (new.1, new.2));
                    let backdrop = backdrop_allowed && old.2 & STATIC_SKY != 0;
                    let [shift_x, shift_y] = if backdrop {
                        [dx, dy]
                    } else {
                        [0.0, camera_delta]
                    };
                    for (a, b) in old.0.iter().zip(&new.0) {
                        crate::assert_vec_near!(
                            *b,
                            Vec3 {
                                x: a.x - shift_x,
                                y: a.y - shift_y,
                                z: a.z,
                            },
                            1e-3,
                            "camera mismatch: {mode:?}, tick {tick}, backdrop {backdrop}"
                        );
                    }
                }
            }
        }
    }
}
#[test]
fn title_activity_keeps_camera_time_but_scene_cuts_restore_neutral_framing() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(0);
    let mut game = Game::new();
    game.ticks = 255.0;
    game.menu_ticks = 400.0;
    sample(&mut game, RIGHT, 100);
    game.tick(&segment, &bank);
    assert_eq!(game.mode, Mode::Title);
    assert_eq!((game.ticks, game.menu_ticks), (256.0, 0.0));
    assert_ne!(game.scenery_camera_y(), 0.0);
    assert_ne!(game.sky_parallax(), [0.0, 0.0]);

    sample(&mut game, 0, 120);
    game.menu_ticks = ATTRACT_TICKS - 1.0;
    game.tick(&segment, &bank);
    assert_eq!(game.mode, Mode::Attract);
    assert_eq!(game.scenery_camera_y(), 40.0);
    assert_eq!(game.sky_parallax(), [0.0, 0.0]);
    game.ticks = 256.0;
    game.menu_ticks = ATTRACT_TICKS - 1.0;
    game.tick(&segment, &bank);
    assert_eq!((game.mode, game.stage_id), (Mode::Attract, 1));
    assert_eq!(game.scenery_camera_y(), 40.0);
    assert_eq!(game.sky_parallax(), [0.0, 0.0]);
}
#[test]
fn lowered_horizons_overlap_terrain_at_every_scroll_phase_and_camera_extreme() {
    fn occupied_rows(renderer: &crate::render::Renderer, last: bool) -> [Option<usize>; 160] {
        let mut rows = [None; 160];
        for band in 0..25 {
            let mut pixels = [0; crate::render::BAND_PIXELS];
            renderer.render_band(band, &mut pixels);
            for (offset, color) in pixels.iter().enumerate() {
                let column = offset % 160;
                if *color != 0 && (last || rows[column].is_none()) {
                    rows[column] = Some(band as usize * 8 + offset / 160);
                }
            }
        }
        rows
    }
    let mut worst = (0i16, 0, 0, 0.0f32, 0, 0, 0);
    for theme in 0..assets::FIRST_ORBITAL_THEME {
        // The cave deliberately leaves a dark interior between its roof and
        // floor. Its enclosing silhouette is checked separately below.
        if theme == 4 {
            continue;
        }
        // Title framing at camera 0 without drift, then the playing camera at
        // the ship's vertical extremes with the matching backdrop drift
        // (sky_parallax): a climbing camera lowers the backdrop, a diving one
        // raises it toward the terrain.
        for (camera_y, parallax_y) in [
            (0.0, 0.0),
            (scene_camera_y(Mode::Playing, -65.0, 0.0), -65.0 / 2.0),
            (40.0, 0.0),
            (scene_camera_y(Mode::Playing, 65.0, 0.0), 65.0 / 2.0),
        ] {
            let mut horizon = crate::render::Renderer::new();
            for face in 0..5 {
                let (points, color) = backdrop_face(theme, face);
                assert_ne!(color, SKY_COLORS[theme as usize]);
                assert!(points
                    .iter()
                    .any(|point| point.y == -544.0 - BACKDROP_CAMERA_Y));
                assert!(points
                    .iter()
                    .all(|point| point.z == 2350.0 && point.y >= -544.0 - BACKDROP_CAMERA_Y));
                let points = points.map(|point| Vec3 {
                    y: point.y - parallax_y,
                    ..point
                });
                horizon.triangle(points[0], points[1], points[2], 1, 0);
            }
            let horizon_bottom = occupied_rows(&horizon, true);
            for phase in 0..1024 {
                // All 64 scroll positions through all 16 repeating rows.
                let terrain = terrain_scene(theme, phase);
                let mut ground = crate::render::Renderer::new();
                for (points, _) in &terrain.faces[..terrain.count - 14] {
                    let points = points.map(|point| camera_point(point, camera_y));
                    ground.triangle(points[0], points[1], points[2], 1, 0);
                }
                let ground_top = occupied_rows(&ground, false);
                for column in 0..160 {
                    let bottom = horizon_bottom[column].expect("horizon must span the viewport");
                    let top = ground_top[column].expect("terrain must span the viewport");
                    let gap = top as i16 - bottom as i16 - 1;
                    if gap > worst.0 {
                        worst = (gap, theme, phase, camera_y, column, bottom, top);
                    }
                }
            }
        }
    }
    assert!(
        worst.0 <= 0,
        "sky gap (pixels, theme, phase, camera, x, horizon, terrain): {worst:?}"
    );
}
#[test]
fn crystal_cave_has_an_unbroken_roof_side_walls_and_visible_hanging_crystals() {
    let mut roof = crate::render::Renderer::new();
    for face in 0..5 {
        let (points, color) = backdrop_face(4, face);
        assert!([6, 11].contains(&color));
        roof.triangle(points[0], points[1], points[2], 1, 0);
    }
    roof.finish();
    let mut silhouette = [0; 160 * 200];
    for band in 0..25 {
        let mut pixels = [0; crate::render::BAND_PIXELS];
        roof.render_band(band, &mut pixels);
        silhouette[band as usize * pixels.len()..(band as usize + 1) * pixels.len()]
            .copy_from_slice(&pixels);
    }
    // Above the opening, the ceiling spans every column. Both walls surround
    // the distant flight opening; the interior retains a broad clear center.
    for y in 8..32 {
        assert!(silhouette[y * 160..(y + 1) * 160].iter().all(|&p| p == 1));
    }
    for y in 32..90 {
        assert_eq!(silhouette[y * 160 + 2], 1);
        assert_eq!(silhouette[y * 160 + 157], 1);
    }
    assert!(silhouette[70 * 160 + 45..70 * 160 + 115]
        .iter()
        .all(|&p| p == 0));
    for cluster in 0..3 {
        let points: Vec<_> = (0..3)
            .flat_map(|facet| backdrop_face(4, 5 + cluster * 3 + facet).0)
            .collect();
        let left_root = *points.iter().min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        let right_root = *points.iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        for root in [left_root, right_root] {
            let (x, y) = crate::projection::project(root);
            assert_eq!(silhouette[y as usize * 160 + x as usize], 1);
        }
        let tip = *points.iter().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        let (tip_x, tip_y) = crate::projection::project(tip);
        assert_eq!(silhouette[tip_y as usize * 160 + tip_x as usize], 0);
        assert!(tip_y >= 60.0, "crystals must visibly hang into the opening");
    }
}
#[test]
fn resident_state_fits_budget() {
    assert_eq!(core::mem::size_of::<PresentationEvent>(), 1);
    // The 768-byte budget of `Game` belonged to the C64's resident page
    // layout, which is gone with the MOS build; f32 state outgrows it.
}
#[test]
fn attract_silences_all_effects_and_gameplay_restores_them() {
    let mut g = Game::new();
    g.reset_scene(Mode::Attract, 0, 0.0);
    let effects = [
        Effect::Fire,
        Effect::EnemyFire,
        Effect::MissileLaunch,
        Effect::EnemyHit,
        Effect::Pickup,
        Effect::Roll,
        Effect::Bomb,
        Effect::EnemyExplosion,
    ];
    for effect in effects {
        g.sound(effect, 64);
        assert!(g.pop_audio().is_none(), "{effect:?} during attract");
    }
    g.reset_run();
    for effect in effects {
        g.sound(effect, 64);
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect, pan: 64 }));
    }
}
#[test]
fn attract_enemy_and_carrier_shots_spawn_and_move_silently() {
    for carrier in [false, true] {
        let mut g = Game::new();
        if carrier {
            g.reset_scene(Mode::Attract, 11, 1000.0);
            g.bosses[0].pos.z = 680.0;
            g.ticks = 39.0;
        } else {
            g.reset_scene(Mode::Attract, 0, 0.0);
            g.actors[0] = enemy(assets::FIGHTER, 50, 0, 1000);
            g.actors[0].age = 64.0;
        }
        let bytes = empty_segment(g.segment_index());
        let segment = Segment::new(&bytes).unwrap();
        g.tick(&segment, &test_bank(g.segment_index()));
        assert_eq!(
            g.shots.iter().filter(|shot| shot.kind == 2).count(),
            if carrier { 2 } else { 1 }
        );
        assert!(g.pop_audio().is_none());
        let z = g.shots[0].pos.z;
        g.tick(&segment, &test_bank(g.segment_index()));
        assert_eq!(g.shots[0].kind, 2);
        assert_eq!(g.shots[0].pos.z, z - 18.0);
        assert!(g.pop_audio().is_none());
    }
}
#[test]
fn attract_has_no_player_collisions_or_pickup_collection() {
    let mut g = Game::new();
    g.reset_scene(Mode::Attract, 0, 0.0);
    g.shield = 30;
    g.bombs = 0;
    g.actors[0] = enemy_at(assets::FIGHTER, Vec3::new(0.0, 0.0, PLAYER_Z + SPEED));
    g.shots[0] = Shot {
        pos: Vec3 {
            x: 0.0,
            y: 0.0,
            z: PLAYER_Z + 18.0,
        },
        damage: 12,
        kind: 2,
        ..Shot::EMPTY
    };
    g.pickups[0] = Pickup {
        pos: Vec3 {
            x: 0.0,
            y: 0.0,
            z: PLAYER_Z + SPEED,
        },
        kind: 1,
    };
    g.pickups[1] = Pickup {
        kind: 2,
        ..g.pickups[0]
    };
    g.update_actors(&test_bank(g.segment_index()));
    g.update_shots(&test_bank(g.segment_index()));
    g.update_pickups();
    assert_ne!(g.actors[0].kind, 0, "enemies fly through the absent ship");
    assert_ne!(g.shots[0].kind, 0, "hostile shots continue past the camera");
    assert!(g.pickups[..2].iter().all(|p| p.kind != 0));
    assert_eq!((g.shield, g.bombs, g.lives, g.score), (30, 0, 3, 0));
    assert!(g.explosions.iter().all(|e| e.ticks == 0.0));
    assert!(g.pop_audio().is_none());
    // Everything flies past the camera and retires behind the near plane.
    for _ in 0..40 {
        g.update_actors(&test_bank(g.segment_index()));
        g.update_shots(&test_bank(g.segment_index()));
        g.update_pickups();
    }
    assert!(g.actors.iter().all(|a| a.kind == 0));
    assert!(g.shots.iter().all(|s| s.kind == 0));
    assert!(g.pickups.iter().all(|p| p.kind == 0));
}
#[test]
fn attract_section_cuts_clear_encounters_boss_audio_and_gestures() {
    let mut g = Game::new();
    g.reset_scene(Mode::Attract, 6, 0.0);
    g.menu_ticks = ATTRACT_TICKS - 1.0;
    g.actors[0] = enemy(assets::FIGHTER, 50, 0, 500);
    g.shots[0] = Shot {
        kind: 2,
        ..Shot::EMPTY
    };
    g.pickups[0] = Pickup {
        kind: 1,
        ..Pickup::EMPTY
    };
    g.explosions[0] = Explosion {
        ticks: 10.0,
        ..Explosion::EMPTY
    };
    g.boss_started = true;
    g.bosses[0].left = 0;
    g.controls.now = 0xfff0;
    g.controls.flags |= FIRE_ARMED;
    g.controls.flags |= SHOT_PENDING;
    g.controls.roll_pending = -1;
    g.controls.flags |= BOMB_PENDING;
    // Seed stale audio directly: attract mode suppresses new sound events.
    g.audio[0] = AudioEvent {
        effect: Effect::EnemyFire,
        pan: 0,
    };
    g.audio_len = 1;
    let bytes = empty_segment(6);
    g.tick(
        &Segment::new(&bytes).unwrap(),
        &test_bank(g.segment_index()),
    );
    assert_eq!(g.mode, Mode::Attract);
    assert_eq!(g.stage_ticks, 0.0);
    assert_eq!(g.spawn_segment, 10);
    assert_eq!((g.menu_ticks, g.spawn_cursor), (0.0, 0));
    assert!(g.actors.iter().all(|a| a.kind == 0));
    assert!(g.shots.iter().all(|s| s.kind == 0));
    assert!(g.pickups.iter().all(|p| p.kind == 0));
    assert!(g.explosions.iter().all(|e| e.ticks == 0.0));
    assert!(!g.boss_started);
    assert_eq!((g.bosses[0].left, g.bosses[0].right, g.bosses[0].core), (40, 40, 120));
    assert_eq!(g.controls.now, 0xfff0);
    assert_eq!(g.controls.released_at, g.controls.now);
    assert!((g.controls.flags & FIRE_ARMED == 0));
    assert!((g.controls.flags & SHOT_PENDING == 0));
    assert!((g.controls.flags & BOMB_PENDING == 0));
    assert_eq!(g.controls.roll_pending, 0);
    assert!(g.pop_audio().is_none());
}
#[test]
fn result_screens_do_not_enter_attract_mode() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    for mode in [Mode::Victory, Mode::GameOver] {
        let mut g = Game::new();
        g.mode = mode;
        for _ in 0..(ATTRACT_TICKS * 2.0) as u32 {
            g.tick(&segment, &test_bank(g.segment_index()));
        }
        assert_eq!(g.mode, mode);
        assert_eq!(g.stage_ticks, 0.0);
    }
}
#[test]
fn compact_reset_matches_every_constructor_field_without_comparing_padding() {
    let mut game = running();
    game.mode = Mode::GameOver;
    game.presentation_event = PresentationEvent::Bomb;
    game.controls = Controls {
        bits: FIRE | LEFT,
        now: 14_000,
        released_at: 12_000,
        fire_at: 13_960,
        left_at: 13_980,
        right_at: 13_990,
        flags: FIRE_ARMED | LEFT_ARMED | RIGHT_ARMED | SHOT_PENDING | BOMB_PENDING | START_PENDING,
        cached_charge: 255,
        shot_charge: 255,
        roll_pending: -1,
    };
    game.player = Vec3 {
        x: 90.0,
        y: -65.0,
        z: 180.0,
    };
    set_rail(&mut game, MISSION_TICKS);
    game.transition_ticks = 99.0;
    game.score = 28_000;
    game.ticks = 36_000.0;
    game.menu_ticks = 400.0;
    game.menu_activity = true;
    game.actors.fill(enemy(1, 40, 20, 700));
    game.shots.fill(Shot {
        pos: game.player,
        dx: 2.0,
        dy: 3.0,
        damage: 4,
        kind: 3,
    });
    game.missile_targets.fill(0xff);
    game.missile_rng = 0x37;
    game.pickups.fill(Pickup {
        pos: game.player,
        kind: 2,
    });
    game.explosions.fill(Explosion {
        pos: game.player,
        ticks: 10.0,
        color: 7,
    });
    game.audio.fill(AudioEvent {
        effect: Effect::Bomb,
        pan: -127,
    });
    game.audio_head = 7;
    game.audio_len = 8;
    game.spawn_cursor = 12;
    game.repeat_spawn_cursor = 7;
    game.encounter_seed = 93;
    game.spawn_segment = 3;
    game.shield = 17;
    game.bombs = 1;
    game.bomb_kills = 4;
    game.lives = 1;
    game.shot_cooldown = 4.0;
    game.invulnerability = 29.0;
    game.hit_flash_ticks = 18.0;
    game.roll_ticks = 14.0;
    game.roll_cooldown = 33.0;
    game.roll_direction = -1;
    game.respawn_ticks = 12.0;
    game.flight.bank = -flight::BANK_MAX;
    game.flight.vel = [60.0, -8.0];
    game.flight.pitch = flight::PITCH_MAX;
    game.bosses[0].pos.z = 680.0;
    game.bosses[0].left = 0;
    game.bosses[0].right = 0;
    game.bosses[0].core = 0;
    game.boss_started = true;
    game.boss_defeated = true;
    game.kills = 279;
    game.reset_in_place();
    // Derived equality visits semantic fields, including every array member;
    // raw padding bytes are deliberately excluded from this comparison.
    assert_eq!(game, Game::new());
}
#[test]
fn victory_freezes_the_run_and_consumes_inputs_through_all_four_hundred_ticks() {
    let bytes = empty_segment(assets::SEGMENT_COUNT - 1);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(assets::SEGMENT_COUNT - 1);
    let mut game = Game::new();
    // A prior victory can be manually switched back to Hammond; winning a
    // subsequent run must select Galactic again for the reveal and menus.
    game.menu_music_track = crate::digital::Track::GalacticDash as u8;
    game.toggle_menu_music();
    game.toggle_menu_music();
    assert_eq!(game.music_state(), MusicState::Title);
    game.reset_run();
    game.invulnerability = 0.0;
    set_rail(&mut game, MISSION_TICKS - 1);
    game.boss_started = true;
    game.boss_defeated = true;
    game.bosses[0].left = 0;
    game.bosses[0].right = 0;
    game.bosses[0].core = 0;
    game.player.x = 24.0;
    game.player.y = -32.0;
    game.score = 12_345;
    game.shield = 76;
    game.bombs = 2;
    game.lives = 2;
    game.menu_ticks = 749.0;
    game.tick(&segment, &bank);
    assert_eq!(game.mode, Mode::Victory);
    assert_eq!(game.menu_music_track, crate::digital::Track::GalacticDash as u8);
    assert_eq!(game.menu_music_override(), 255);
    assert_eq!(game.victory_ticks(), 0.0);
    assert_eq!(
        (game.simulation_profile(), game.segment_index()),
        (7, assets::SEGMENT_COUNT - 1)
    );
    let frozen = (
        game.player,
        game.stage_ticks,
        game.flight,
        game.roll_ticks,
        game.bosses[0].pos.z,
        game.scenery_ticks(),
        game.scenery_camera_y(),
    );
    let resources = (game.score, game.shield, game.bombs, game.lives);
    while game.pop_audio().is_some() {}
    for elapsed in 1..=crate::victory::REVEAL_TICKS as u32 {
        // Alternate fire edges throughout the reveal, with a final press
        // on its very last tick. Direction and bomb gestures also expire.
        sample(
            &mut game,
            UP | RIGHT | if elapsed & 1 == 0 { FIRE } else { 0 },
            elapsed as u32 * 20,
        );
        game.tick(&segment, &bank);
        assert_eq!(game.mode, Mode::Victory);
        assert_eq!(game.hud().victory_ticks, elapsed as f32);
        assert_eq!(
            game.music_state(),
            if (elapsed as f32) < crate::victory::FADE_TICKS {
                MusicState::GateGuardian
            } else {
                MusicState::Victory
            }
        );
        assert_eq!((game.score, game.shield, game.bombs, game.lives), resources);
        assert_eq!(
            (
                game.player,
                game.stage_ticks,
                game.flight,
                game.roll_ticks,
                game.bosses[0].pos.z,
                game.scenery_ticks(),
                game.scenery_camera_y(),
            ),
            frozen
        );
        assert!((game.controls.flags & START_PENDING == 0));
        assert!((game.controls.flags & SHOT_PENDING == 0));
        assert!((game.controls.flags & BOMB_PENDING == 0));
        assert_eq!(game.controls.roll_pending, 0);
        assert!(game.pop_audio().is_none());
    }
    for elapsed in 401..=450 {
        sample(&mut game, FIRE, elapsed * 20);
        game.tick(&segment, &bank);
        assert_eq!(game.mode, Mode::Victory);
        assert_eq!(game.victory_ticks(), crate::victory::REVEAL_TICKS);
    }
    sample(&mut game, 0, 9020);
    game.tick(&segment, &bank);
    assert_eq!(game.mode, Mode::Victory);
    sample(&mut game, FIRE, 9040);
    game.tick(&segment, &bank);
    assert_eq!(game.mode, Mode::Title);
    assert_eq!(game.simulation_profile(), 7);
    assert_eq!(game.victory_ticks(), 0.0);
    assert_eq!(game.music_state(), MusicState::Victory);
    assert_eq!(
        (game.score, game.shield, game.bombs, game.lives),
        (0, 100, 3, 3)
    );
    // The fire that dismissed the medal is consumed. A fresh edge starts a
    // new run with its SID score while the menu reward survives every reset.
    let first = empty_segment(0);
    let first = Segment::new(&first).unwrap();
    game.tick(&first, &test_bank(0));
    assert_eq!(game.mode, Mode::Title);
    sample(&mut game, 0, 9060);
    game.tick(&first, &test_bank(0));
    sample(&mut game, FIRE, 9080);
    game.tick(&first, &test_bank(0));
    assert_eq!(game.mode, Mode::Playing);
    assert_eq!(game.music_state(), MusicState::Lowlands);
    game.mode = Mode::GameOver;
    assert_eq!(game.music_state(), MusicState::Defeat);
    game.reset_run();
    for stage in [0, 1, 6, 10, 12, 14, 16] {
        game.reset_scene(Mode::Attract, stage, 0.0);
        assert_eq!(game.music_state(), MusicState::Victory);
    }
    game.reset_scene(Mode::Title, 0, 0.0);
    assert_eq!(game.music_state(), MusicState::Victory);
    assert_eq!(game.hud().menu_music, MenuMusicStatus::Victory);
    game.toggle_menu_music();
    assert!(game.menu_soundtrack_enabled(), "winning must not lock the toggle");
    assert_eq!(game.menu_music_override(), crate::digital::Track::GalacticDash as u8);
    assert_eq!(game.hud().menu_music, MenuMusicStatus::Soundtrack);
    game.step_menu_music(false);
    assert_eq!(game.menu_music_override(), crate::digital::Track::HammondRocker as u8);
    game.step_menu_music(true);
    assert_eq!(game.menu_music_override(), crate::digital::Track::GalacticDash as u8);
    game.toggle_menu_music();
    assert_eq!(game.hud().menu_music, MenuMusicStatus::Title);
    assert_eq!(game.music_state(), MusicState::Title);
    assert_eq!(Game::new().music_state(), MusicState::Title);
}
#[test]
fn victory_world_keeps_only_the_frozen_ship_and_scenery_until_blackout() {
    #[derive(Default)]
    struct Capture(std::vec::Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }
    let bytes = empty_segment(assets::SEGMENT_COUNT - 1);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(assets::SEGMENT_COUNT - 1);
    let mut game = running();
    game.mode = Mode::Victory;
    set_rail(&mut game, MISSION_TICKS);
    game.player.x = -65.0;
    game.player.y = 42.0;
    game.flight.bank = -flight::BANK_MAX;
    game.boss_started = true;
    game.actors[0] = enemy(1, 0, 0, 700);
    game.shots[0] = Shot {
        kind: 2,
        ..Shot::EMPTY
    };
    game.pickups[0] = Pickup {
        kind: 1,
        ..Pickup::EMPTY
    };
    game.explosions[0] = Explosion {
        ticks: 10.0,
        color: 7,
        ..Explosion::EMPTY
    };
    let mut foreground = Capture::default();
    game.render_foreground(&mut foreground, &bank, 174);
    assert_eq!(
        foreground.0.len(),
        bank.face_count(assets::PLAYER) as usize + 4
    );
    let mut scenery = Capture::default();
    game.render_scenery(&mut scenery, &segment);
    assert!(!scenery.0.is_empty());
    for elapsed in [1.0, 20.0, 50.0, 99.0] {
        game.menu_ticks = elapsed;
        game.ticks = elapsed;
        let mut actual = Capture::default();
        game.render_foreground(&mut actual, &bank, 174);
        assert_eq!(actual.0, foreground.0);
        let mut actual = Capture::default();
        game.render_scenery(&mut actual, &segment);
        assert_eq!(actual.0, scenery.0);
    }
    for elapsed in [100.0, 101.0, 399.0, 400.0] {
        game.menu_ticks = elapsed;
        let mut actual = Capture::default();
        game.render_foreground(&mut actual, &bank, 174);
        game.render_scenery(&mut actual, &segment);
        assert!(actual.0.is_empty());
    }
}
#[cfg(feature = "host-tools")]
#[test]
fn victory_host_and_native_staging_match_through_fade_reveal_and_idle() {
    use crate::render::{Renderer, BAND_PIXELS};
    let bank = test_bank(assets::SEGMENT_COUNT - 1);
    let bytes = mission_segment(assets::SEGMENT_COUNT - 1);
    let segment = Segment::new(&bytes).unwrap();
    for elapsed in [
        0.0, 1.0, 20.0, 40.0, 60.0, 80.0, 99.0, 100.0, 101.0, 200.0, 399.0, 400.0, 401.0, 800.0,
        65535.0,
    ] {
        let game = Game::preview_victory(elapsed);
        let mut direct = Renderer::new();
        direct.begin(game.sky_color());
        game.render(&mut direct, &bank, &segment);
        direct.finish();
        let mut staged = Renderer::new();
        staged.begin(crate::scenery::sky_color(15, None));
        let raw_count = {
            let mut stage = staged.scenery_stage();
            game.stage_scenery(&mut stage, &segment);
            stage.count()
        };
        let [dx, dy] = game.sky_parallax();
        let prefix = staged.project_scenery(raw_count, dx, dy);
        game.render_foreground(&mut staged, &bank, 174.min(256 - prefix));
        staged.scenery_last(prefix);
        staged.fade_scene(game.victory_ticks());
        game.render_medal(&mut staged, &bank);
        staged.finish();
        assert_eq!((direct.dropped, staged.dropped), (0, 0), "tick {elapsed}");
        assert_eq!(
            direct.triangle_count, staged.triangle_count,
            "tick {elapsed}"
        );
        for band in 0..25 {
            let mut expected = [0; BAND_PIXELS];
            let mut actual = [0; BAND_PIXELS];
            direct.render_band(band, &mut expected);
            staged.render_band(band, &mut actual);
            assert_eq!(actual, expected, "tick {elapsed}, band {band}");
        }
    }
}
#[test]
fn swept_projectile_hits_between_endpoints() {
    let mut g = running();
    g.actors[0] = Actor {
        pos: Vec3 { x: 0.0, y: 0.0, z: 230.0 },
        kind: assets::FIGHTER,
        hp: 1,
        ..Actor::EMPTY
    };
    g.shots[0] = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 205.0 },
        kind: 1,
        damage: 1,
        ..Shot::EMPTY
    };
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.actors[0].kind, 0);
    assert_eq!(g.score, units(100));
}
#[test]
fn joystick_vertical_axis_follows_direction_and_opposing_inputs_cancel() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let mut reached = [0.0f32; 3];
    for (slot, bits) in [UP, DOWN, UP | DOWN].into_iter().enumerate() {
        let mut g = running();
        sample(&mut g, bits, 20);
        for _ in 0..20 {
            g.tick(&segment, &test_bank(g.segment_index()));
        }
        reached[slot] = g.player.y;
        assert_eq!(g.player.x, 0.0);
    }
    assert!(
        reached[0] > 20.0,
        "a held stick reaches cruising climb: {reached:?}"
    );
    // The continuous model is symmetric (Q8 rounding allowed one unit).
    assert!(
        (reached[0] + reached[1]).abs() <= 1e-3,
        "mirrored axes: {reached:?}"
    );
    assert_eq!(reached[2], 0.0);
}
#[test]
fn released_roll_pushes_the_ship_sideways_and_does_not_snap_back() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    for (direction, sign) in [(LEFT, -1.0f32), (RIGHT, 1.0)] {
        let mut g = running();
        queue_roll(&mut g, direction);
        let mut previous = 0.0;
        for tick in 1..=25 {
            g.tick(&segment, &test_bank(g.segment_index()));
            assert_eq!(g.roll_ticks, 26.0 - tick as f32);
            // The push accelerates the ship for the whole spin.
            assert!(g.player.x * sign >= previous, "roll tick {tick}");
            previous = g.player.x * sign;
            assert!(g.flight.vel[0] * sign > 0.0);
        }
        assert!(
            (40.0..=60.0).contains(&previous),
            "spin displacement {previous}"
        );
        let mut settled = None;
        for _ in 0..100 {
            g.tick(&segment, &test_bank(g.segment_index()));
            assert!(g.player.x * sign >= previous, "no snap back");
            previous = g.player.x * sign;
            if g.flight.vel[0] == 0.0 && settled.is_none() {
                settled = Some(previous);
            }
        }
        // The coast after the spin roughly doubles the displacement, then the
        // ship rests exactly, level, without drifting.
        assert_eq!(settled, Some(previous));
        assert!(
            (50.0..=70.0).contains(&previous),
            "settled displacement {previous}"
        );
        assert_eq!(
            (g.flight.vel, g.flight.bank, g.flight.pitch),
            ([0.0, 0.0], 0.0, 0.0)
        );
        assert_eq!(g.roll_ticks, 0.0);
        assert_eq!(g.roll_cooldown, 0.0);
    }
}
#[test]
fn dodge_keeps_horizontal_vertical_and_fire_controls_live() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let mut g = running();
    queue_roll(&mut g, RIGHT);
    sample(&mut g, RIGHT | UP | FIRE, 240);
    for _ in 0..10 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    assert!(g.player.x > 10.0, "stick and push add up: {}", g.player.x);
    assert!(g.player.y > 5.0);
    let shots: std::vec::Vec<_> = g.shots.iter().filter(|shot| shot.kind == 1).collect();
    assert!(shots.len() >= 2);
    assert!(shots
        .iter()
        .all(|shot| shot.pos.x >= 0.0 && shot.pos.x <= g.player.x));
    assert!(
        shots.iter().any(|shot| shot.pos.x > 0.0),
        "fire uses the displaced position"
    );
    assert!(g.flight.bank < 0.0, "banked into the turn");
    assert!(g.flight.pitch < 0.0, "nose up while climbing");
    let (x, vx) = (g.player.x, g.flight.vel[0]);

    sample(&mut g, LEFT | DOWN | FIRE, 460);
    for _ in 0..10 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    assert_eq!(g.roll_ticks, 6.0);
    assert!(g.player.x > x, "momentum carries the ship on");
    assert!(g.flight.vel[0] < vx, "opposite steering brakes the push");
    assert!(g.flight.vel[1] < 0.0, "the vertical axis reverses");
    assert!(g.flight.bank > 0.0, "banks against the braking");
    assert!(g.flight.pitch > 0.0);
}
#[test]
fn a_right_roll_spins_the_same_way_as_a_right_bank() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    for (direction, sign) in [(LEFT, -1.0f32), (RIGHT, 1.0)] {
        let mut g = running();
        queue_roll(&mut g, direction);
        for _ in 0..5 {
            g.tick(&segment, &test_bank(g.segment_index()));
        }
        // Negative mesh angles lower the right wing: a right roll's spin and
        // its bank into the push both read negative, a left roll's positive.
        let angle = g.player_appearance().0;
        assert!(angle * sign < 0.0, "roll angle {angle} for direction {sign}");
        assert!(g.flight.bank * sign < 0.0);
    }
}
#[test]
fn dodge_and_steering_share_the_arena_limits() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    for (direction, sign) in [(LEFT, -1.0f32), (RIGHT, 1.0)] {
        let mut g = running();
        g.player.x = sign * 99.0;
        g.player.y = 64.0;
        queue_roll(&mut g, direction);
        sample(&mut g, direction | UP, 240);
        for _ in 0..60 {
            g.tick(&segment, &test_bank(g.segment_index()));
            assert!(g.player.x * sign <= 100.0 && g.player.y <= 65.0);
        }
        // The soft wall settles the ship exactly on the former hard limits.
        assert_eq!((g.player.x, g.player.y), (sign * 100.0, 65.0));
        assert_eq!(g.flight.vel, [0.0, 0.0]);
    }
}
#[test]
fn flight_state_outside_the_arena_returns_inside_without_a_jump() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let mut g = running();
    g.player.x = 100.0;
    // Just outside both walls (the old Q8 fractions 200/256 and 90/256).
    g.player.x = 100.0 + 200.0 / 256.0;
    g.player.y = -66.0 + 90.0 / 256.0;
    for _ in 0..80 {
        g.tick(&segment, &test_bank(g.segment_index()));
        assert!(g.player.x <= 100.0 + 200.0 / 256.0 && g.player.y >= -66.0 + 90.0 / 256.0);
        assert!(g.flight.vel[0] <= 0.0 && g.flight.vel[1] >= 0.0);
    }
    // The wall pushes the ship back to its rest point at the old hard limit,
    // or just inside it.
    let (x, y) = (g.player.x, g.player.y);
    assert!((98.0..=100.0).contains(&x), "{x}");
    assert!((-65.0..=-63.0).contains(&y), "{y}");
    assert_eq!(g.flight.vel, [0.0, 0.0]);
}
#[test]
fn sidestep_avoids_old_lane_scenery_but_can_hit_the_new_lane() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    // Where the push has carried the ship when the rock arrives.
    let mut probe = running();
    queue_roll(&mut probe, RIGHT);
    for _ in 0..30 {
        probe.tick(&segment, &test_bank(probe.segment_index()));
    }
    let lane = probe.player.x;
    assert!(lane > 35.0, "the sidestep clears a rock's radius: {lane}");
    for (rolling, obstacle_x, expected_shield) in [(false, 0.0, 85), (true, 0.0, 100), (true, lane, 85)]
    {
        let mut g = running();
        g.actors[0] = Actor {
            pos: Vec3 {
                x: obstacle_x,
                y: -20.0,
                z: PLAYER_Z + SPEED * 30.0 + 31.0,
            },
            kind: assets::ROCK,
            hp: 255,
            ..Actor::EMPTY
        };
        if rolling {
            queue_roll(&mut g, RIGHT);
        }
        for _ in 0..30 {
            g.tick(&segment, &test_bank(g.segment_index()));
        }
        assert_eq!(g.shield, expected_shield);
    }
}
#[test]
fn roll_deflects_projectiles_but_not_scenery() {
    let mut g = running();
    g.roll_ticks = 10.0;
    g.shots[0] = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 190.0 },
        kind: 2,
        damage: 12,
        ..Shot::EMPTY
    };
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.shield, 100);
    g.actors[0] = Actor {
        pos: Vec3 { x: 0.0, y: 0.0, z: 190.0 },
        kind: assets::ROCK,
        hp: 255,
        ..Actor::EMPTY
    };
    g.update_actors(&test_bank(g.segment_index()));
    assert_eq!(g.shield, 85);
}
#[test]
fn respawn_uses_section_checkpoint_and_retains_score() {
    let mut g = running();
    set_rail(&mut g, 8000);
    g.score = 1234;
    g.damage_player(100);
    assert_eq!(g.mode, Mode::Respawning);
    assert_eq!(g.lives, 2);
    let bytes = empty_segment(2);
    let segment = Segment::new(&bytes).unwrap();
    for _ in 0..75 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    assert_eq!(g.mode, Mode::Playing);
    assert_eq!((g.hud().section, g.hud().distance), (2, 0));
    assert_eq!(g.shield, 100);
    assert_eq!(g.score, 1234);
}
#[test]
fn carrier_core_is_protected_until_both_turrets_die() {
    let mut g = running();
    g.boss_started = true;
    g.bosses[0].pos.z = 680.0;
    g.shots[0] = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 450.0 },
        kind: 1,
        damage: 4,
        ..Shot::EMPTY
    };
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.bosses[0].core, 120);
    g.bosses[0].left = 0;
    g.bosses[0].right = 0;
    g.shots[0] = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 450.0 },
        kind: 1,
        damage: 4,
        ..Shot::EMPTY
    };
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.bosses[0].core, 116);
}
#[test]
fn shield_magnet_recovers_near_misses_and_rewards_once() {
    for (x, y) in [(56.0, -56.0), (-56.0, 56.0)] {
        for (initial_shield, expected_shield) in [(10, 70), (40, 100), (90, 100), (100, 100)] {
            let mut g = running();
            g.shield = initial_shield;
            g.pickups[0] = Pickup {
                pos: Vec3 {
                    x,
                    y,
                    z: PLAYER_Z + 240.0 + SPEED,
                },
                kind: 1,
            };
            for _ in 0..10 {
                let before = g.pickups[0].pos;
                g.update_pickups();
                let after = g.pickups[0].pos;
                assert!(after.x.abs() < before.x.abs());
                assert!(after.y.abs() < before.y.abs());
                assert_eq!(after.z, before.z - SPEED);
                assert_eq!(g.pickups[0].kind, 1);
                assert_eq!((g.shield, g.score), (initial_shield, 0));
                assert!(g.pop_audio().is_none());
            }
            for _ in 0..30 {
                g.update_pickups();
            }
            assert_eq!(g.pickups[0].kind, 0);
            assert_eq!((g.shield, g.score), (expected_shield, units(50)));
            assert_eq!(g.pop_audio().unwrap().effect, Effect::Pickup);
            assert!(g.pop_audio().is_none());
            g.update_pickups();
            assert_eq!((g.shield, g.score), (expected_shield, units(50)));
            assert!(g.pop_audio().is_none());
        }
    }
}

#[test]
fn pickup_magnet_respects_proximity_and_mode() {
    // Depths describe the pickup after its normal forward movement.
    for (kind, mode, x, y, depth, attracted) in [
        (1, Mode::Playing, 64.0f32, -64.0f32, 240.0, true),
        (1, Mode::Playing, -64.0, 64.0, 0.0, true),
        (1, Mode::Playing, 65.0, 0.0, 120.0, false),
        (1, Mode::Playing, 0.0, -65.0, 120.0, false),
        (1, Mode::Playing, 56.0, -56.0, 241.0, false),
        (1, Mode::Playing, 56.0, -56.0, -1.0, false),
        (2, Mode::Playing, 56.0, -56.0, 120.0, true),
        (2, Mode::Playing, -64.0, 64.0, 240.0, true),
        (2, Mode::Playing, 65.0, 0.0, 120.0, false),
        (2, Mode::Playing, 0.0, -65.0, 120.0, false),
        (2, Mode::Playing, 56.0, -56.0, 241.0, false),
        (2, Mode::Playing, 56.0, -56.0, -1.0, false),
        (1, Mode::Attract, 56.0, -56.0, 120.0, false),
        (2, Mode::Attract, 56.0, -56.0, 120.0, false),
    ] {
        let mut g = running();
        g.mode = mode;
        g.player.x = 20.0;
        g.player.y = -10.0;
        let before = Vec3 {
            x: g.player.x + x,
            y: g.player.y + y,
            z: PLAYER_Z + depth + SPEED,
        };
        g.pickups[0] = Pickup { pos: before, kind };
        g.update_pickups();
        let after = g.pickups[0].pos;
        assert_eq!(after.z, PLAYER_Z + depth);
        if attracted {
            assert!((after.x - g.player.x).abs() < x.abs());
            assert!((after.y - g.player.y).abs() < y.abs());
        } else {
            assert_eq!((after.x, after.y), (before.x, before.y));
        }
        assert_eq!(g.pickups[0].kind, kind);
        assert_eq!(g.score, 0);
    }
}

#[test]
fn bomb_pickups_follow_the_same_pull_and_award_once_at_the_inventory_cap() {
    for bombs in [0, 2, 3] {
        let mut game = running();
        game.bombs = bombs;
        game.shield = 17;
        game.pickups[0] = Pickup {
            pos: Vec3 {
                x: -56.0,
                y: 56.0,
                z: PLAYER_Z + 240.0 + SPEED,
            },
            kind: 2,
        };
        for _ in 0..40 {
            game.update_pickups();
        }
        assert_eq!(game.pickups[0].kind, 0);
        assert_eq!(
            (game.bombs, game.shield, game.score),
            ((bombs + 1).min(3), 17, units(50))
        );
        assert_eq!(game.pop_audio().unwrap().effect, Effect::Pickup);
        game.update_pickups();
        assert!(game.pop_audio().is_none());
        assert_eq!(game.score, units(50));
    }
}

#[test]
fn pickup_magnet_does_not_overshoot_or_expand_collection_hitbox() {
    for kind in [1, 2] {
        let mut g = running();
        g.shield = 40;
        g.pickups[0] = Pickup {
            pos: Vec3 {
                x: 1.0,
                y: -1.0,
                z: PLAYER_Z + 80.0 + SPEED,
            },
            kind,
        };
        for _ in 0..2 {
            g.update_pickups();
            assert_eq!((g.pickups[0].pos.x, g.pickups[0].pos.y), (0.0, 0.0));
            assert_eq!(g.pickups[0].kind, kind);
        }
        for (x, y) in [(31.0, 0.0), (-31.0, 0.0), (0.0, 31.0), (0.0, -31.0)] {
            g.pickups[0] = Pickup {
                pos: Vec3 {
                    x,
                    y,
                    z: PLAYER_Z + 8.0 + SPEED,
                },
                kind,
            };
            g.update_pickups();
            assert_eq!(g.pickups[0].kind, kind, "29 units is outside the hitbox");
            g.update_pickups();
            assert_eq!(g.pickups[0].kind, 0, "27 units is inside the hitbox");
        }
        g.pickups[0] = Pickup {
            pos: Vec3 {
                x: 0.0,
                y: 0.0,
                z: PLAYER_Z + 25.0 + SPEED,
            },
            kind,
        };
        g.update_pickups();
        assert_eq!(g.pickups[0].kind, kind, "depth 25 is outside the hitbox");
        g.update_pickups();
        assert_eq!(g.pickups[0].kind, 0, "depth 17 is inside the hitbox");
    }
}

#[test]
fn pickups_cap_and_bombs_clear_hostile_shots() {
    let mut g = running();
    g.pickups[0] = Pickup {
        pos: Vec3 {
            x: 0.0,
            y: 0.0,
            z: PLAYER_Z + 8.0,
        },
        kind: 2,
    };
    g.update_pickups();
    assert_eq!(g.bombs, 3);
    g.shots[0] = Shot {
        kind: 2,
        ..Shot::EMPTY
    };
    g.bomb(&test_bank(g.segment_index()));
    assert_eq!(g.bombs, 2);
    assert_eq!(g.shots[0].kind, 0);
}
#[test]
fn bomb_presentation_survives_rewarded_inventory_full_audio_and_catch_up() {
    let mut g = running();
    g.bomb_kills = 10;
    for actor in &mut g.actors[..5] {
        *actor = Actor {
            kind: assets::FIGHTER,
            hp: 1,
            ..Actor::EMPTY
        };
    }
    for effect in [Effect::Fire, Effect::EnemyFire, Effect::EnemyHit, Effect::BossHit,
        Effect::Footstep, Effect::BirdCall, Effect::Transport, Effect::TransportAway] {
        g.sound(effect, 0);
    }
    g.controls.flags |= BOMB_PENDING;
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    g.tick(&segment, &test_bank(g.segment_index()));
    assert_eq!(g.bombs, 3, "the reward hides the inventory decrement");
    assert_eq!(g.audio_len as usize, AUDIO_CAPACITY);
    while g.pop_audio().is_some() {}
    for _ in 0..50 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    assert_eq!(g.take_presentation_event(), PresentationEvent::Bomb);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
}
#[test]
fn killing_the_gate_guardian_keeps_bomb_presentation_on_the_victory_screen() {
    let mut g = running();
    set_rail(&mut g, MISSION_TICKS - 1);
    g.boss_started = true;
    g.boss_phase = 2;
    g.bosses[0].left = 0;
    g.bosses[0].right = 0;
    g.bosses[0].core = 8;
    g.controls.flags |= BOMB_PENDING;
    let bytes = empty_segment(assets::SEGMENT_COUNT - 1);
    let segment = Segment::new(&bytes).unwrap();
    g.tick(&segment, &test_bank(g.segment_index()));
    assert_eq!(g.mode, Mode::Victory);
    assert!(g.boss_defeated);
    assert_eq!((g.shield, g.bombs), (100, 3));
    for _ in 0..50 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    assert_eq!(g.take_presentation_event(), PresentationEvent::Bomb);
}
#[test]
fn presentation_resets_and_bombs_keep_only_the_latest_request() {
    let mut g = Game::new();
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
    g.reset_run();
    assert_eq!(g.take_presentation_event(), PresentationEvent::Reset);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
    g.bomb(&test_bank(g.segment_index()));
    g.reset_scene(Mode::Title, 0, 0.0);
    assert_eq!(g.take_presentation_event(), PresentationEvent::Reset);
    g.reset_run();
    g.bomb(&test_bank(g.segment_index()));
    assert_eq!(g.take_presentation_event(), PresentationEvent::Bomb);
    g.bomb(&test_bank(g.segment_index()));
    g.bomb(&test_bank(g.segment_index()));
    assert_eq!(g.take_presentation_event(), PresentationEvent::Bomb);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
    g.reset_run();
    g.bomb(&test_bank(g.segment_index()));
    g.respawn();
    assert_eq!(g.take_presentation_event(), PresentationEvent::Reset);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
}
#[test]
fn player_damage_requests_a_hit_impulse_that_bombs_outrank_and_resets_replace() {
    let mut g = running();
    // The run reset itself requests the usual Reset first.
    assert_eq!(g.take_presentation_event(), PresentationEvent::Reset);
    g.invulnerability = 0.0;
    g.damage_player(10);
    assert_eq!(g.shield, 90);
    assert_eq!(g.take_presentation_event(), PresentationEvent::Hit);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
    // Immune hits request nothing.
    g.damage_player(10);
    assert_eq!(g.shield, 90);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
    // A bomb in the same catch-up window keeps its bigger shake.
    g.bomb(&test_bank(g.segment_index()));
    g.invulnerability = 0.0;
    g.damage_player(10);
    assert_eq!(g.take_presentation_event(), PresentationEvent::Bomb);
    // A hit followed by a bomb reports the bomb; a reset replaces either.
    g.invulnerability = 0.0;
    g.damage_player(10);
    g.bomb(&test_bank(g.segment_index()));
    assert_eq!(g.take_presentation_event(), PresentationEvent::Bomb);
    g.invulnerability = 0.0;
    g.damage_player(10);
    g.respawn();
    assert_eq!(g.take_presentation_event(), PresentationEvent::Reset);
    // Outside play nothing is requested.
    g.reset_scene(Mode::Title, 0, 0.0);
    let _ = g.take_presentation_event();
    g.invulnerability = 0.0;
    g.damage_player(10);
    assert_eq!(g.take_presentation_event(), PresentationEvent::None);
}
#[test]
fn every_fifteenth_projectile_kill_adds_a_bomb_up_to_three_without_banking_overflow() {
    let mut g = running();
    g.bombs = 0;
    for kill in 1..=75 {
        if kill == 61 {
            // The reward at 60 was consumed at the cap, not deferred.
            g.bombs = 2;
        }
        g.actors[0] = Actor {
            pos: Vec3 { x: 0.0, y: 0.0, z: 210.0 },
            kind: assets::FIGHTER,
            hp: 1,
            flags: u8::from(kill <= 25 && kill % 5 == 0),
            ..Actor::EMPTY
        };
        g.shots[0] = Shot {
            pos: Vec3 { x: 0.0, y: 0.0, z: 180.0 },
            damage: 1,
            kind: if kill % 2 == 0 { 3 } else { 1 },
            ..Shot::EMPTY
        };
        g.update_shots(&test_bank(g.segment_index()));
        assert_eq!(g.actors[0].kind, 0);
        assert_eq!(g.shots[0].kind, 0);
        assert_eq!(g.kills, kill);
        let expected = if (61..75).contains(&kill) {
            2
        } else {
            (kill / 15).min(3) as u8
        };
        assert_eq!(g.hud().bombs, expected, "kill {kill}");
        if kill == 8 {
            assert_eq!(g.pickups.iter().filter(|p| p.kind == 1).count(), 1);
        }
        if kill <= 25 && kill % 5 == 0 {
            assert_eq!(
                g.pickups.iter().filter(|p| p.kind == 2).count(),
                usize::from(kill >= 15)
            );
        }
        // A spent projectile cannot award the same kill twice.
        g.update_shots(&test_bank(g.segment_index()));
        assert_eq!(g.kills, kill);
        assert_eq!(g.bombs, expected);
    }
}
#[test]
fn shields_drop_every_eighth_enemy_kill_with_existing_priority_and_pool_rules() {
    let mut game = running();
    let bank = test_bank(0);
    for kill in 1..=24 {
        game.pickups.fill(Pickup::EMPTY);
        game.actors[0] = enemy(assets::FIGHTER, 0, 0, 900);
        game.kill_actor(0, &bank);
        assert_eq!(
            game.pickups.iter().filter(|p| p.kind == 1).count(),
            usize::from(kill % 8 == 0)
        );
    }
    // A marked bomb drop takes precedence on the same eighth-kill milestone.
    game.kills = 31;
    game.bomb_kills = (game.bomb_kills & 15) | 32;
    game.pickups.fill(Pickup::EMPTY);
    game.actors[0] = enemy(assets::FIGHTER, 0, 0, 900);
    game.actors[0].flags = 1;
    game.kill_actor(0, &bank);
    assert_eq!(game.pickups[0].kind, 2);
    assert!(game.pickups.iter().all(|p| p.kind != 1));
    game.kills = u16::MAX;
    game.pickups.fill(Pickup::EMPTY);
    game.actors[0] = enemy(assets::FIGHTER, 0, 0, 900);
    game.kill_actor(0, &bank);
    assert_eq!((game.kills, game.pickups[0].kind), (0, 1));
    // Neither a full pool nor the total-kill wrap defers a milestone.
    game.kills = u16::MAX;
    game.pickups.fill(Pickup {
        kind: 2,
        ..Pickup::EMPTY
    });
    game.actors[0] = enemy(assets::FIGHTER, 0, 0, 900);
    game.kill_actor(0, &bank);
    assert_eq!(game.kills, 0);
    game.pickups.fill(Pickup::EMPTY);
    for kill in 1..=8 {
        game.actors[0] = enemy(assets::FIGHTER, 0, 0, 900);
        game.kill_actor(0, &bank);
        assert_eq!(
            game.pickups.iter().filter(|p| p.kind == 1).count(),
            usize::from(kill == 8)
        );
    }
}

#[test]
fn bomb_multi_kills_award_a_crossed_fifteen_kill_milestone() {
    let mut g = running();
    g.bombs = 1;
    g.bomb_kills = 14;
    for actor in &mut g.actors[..10] {
        *actor = Actor {
            kind: assets::FIGHTER,
            hp: 1,
            ..Actor::EMPTY
        };
    }
    g.actors[10] = Actor {
        kind: assets::ROCK,
        hp: 255,
        ..Actor::EMPTY
    };
    g.actors[11] = Actor {
        kind: assets::TURRET,
        hp: 9,
        ..Actor::EMPTY
    };
    g.bomb(&test_bank(g.segment_index()));
    assert_eq!(g.kills, 10);
    assert_eq!(g.bombs, 1, "spend one bomb and immediately earn one");
    assert_eq!(g.actors[10].hp, 255);
    assert_eq!(g.actors[11].hp, 1, "damage alone is not a kill");
}
#[test]
fn bomb_reward_progress_survives_respawn_and_kill_total_wrap_but_resets_with_run() {
    let mut g = running();
    for _ in 0..14 {
        g.actors[0] = Actor {
            kind: assets::FIGHTER,
            hp: 1,
            ..Actor::EMPTY
        };
        g.kill_actor(0, &test_bank(g.segment_index()));
    }
    g.bombs = 0;
    g.damage_player(100);
    assert_eq!(g.mode, Mode::Respawning);
    g.respawn();
    assert_eq!(g.bombs, 1);
    g.actors[0] = Actor {
        kind: assets::FIGHTER,
        hp: 1,
        ..Actor::EMPTY
    };
    g.kill_actor(0, &test_bank(g.segment_index()));
    assert_eq!(
        g.bombs, 2,
        "the fifteenth kill still completes the pre-death progress"
    );

    g.kills = u16::MAX - 1;
    g.bombs = 0;
    for kill in 1..=15 {
        g.actors[0] = Actor {
            kind: assets::FIGHTER,
            hp: 1,
            ..Actor::EMPTY
        };
        g.kill_actor(0, &test_bank(g.segment_index()));
        assert_eq!(g.bombs, u8::from(kill == 15));
    }
    assert_eq!(g.kills, 13);

    for _ in 0..14 {
        g.actors[0] = Actor {
            kind: assets::FIGHTER,
            hp: 1,
            ..Actor::EMPTY
        };
        g.kill_actor(0, &test_bank(g.segment_index()));
    }
    g.reset_run();
    assert_eq!((g.kills, g.bombs, g.bomb_kills), (0, 3, 0));
    g.bombs = 0;
    for kill in 1..=15 {
        g.actors[0] = Actor {
            kind: assets::FIGHTER,
            hp: 1,
            ..Actor::EMPTY
        };
        g.kill_actor(0, &test_bank(g.segment_index()));
        assert_eq!(g.bombs, u8::from(kill == 15));
    }
}
#[test]
fn paused_gestures_do_not_trigger_actions_after_neutral_resume() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(0);
    for direction in [LEFT, RIGHT] {
        let mut g = running();
        let player = g.player;
        // Also discard queued actions captured immediately before the pause.
        sample(&mut g, FIRE | direction, 60);
        sample(&mut g, 0, 80);
        sample(&mut g, FIRE | direction, 100);
        assert!((g.controls.flags & BOMB_PENDING != 0));
        assert_ne!(g.controls.roll_pending, 0);
        for (bits, ms) in [
            (0, 120),
            (FIRE | direction, 200),
            (0, 220),
            (FIRE | direction, 300),
            (0, 320),
            (0, 3000),
        ] {
            g.sample_paused_input(bits, ms);
        }
        sample(&mut g, 0, 3020);
        g.tick(&segment, &bank);
        assert!(g.shots.iter().all(|shot| shot.kind == 0));
        assert_eq!((g.bombs, g.roll_ticks, g.roll_cooldown), (3, 0.0, 0.0));
        assert_eq!(g.player, player);
        assert_eq!(g.audio_len, 0);
    }
    // Fire while paused must not become a delayed title-screen start.
    let mut title = Game::new();
    title.sample_paused_input(FIRE, 100);
    title.sample_paused_input(0, 120);
    sample(&mut title, 0, 3000);
    title.tick(&segment, &bank);
    assert_eq!(title.mode, Mode::Title);
    assert!(!title.menu_activity);
}

#[test]
fn taps_cannot_bridge_pause_and_later_double_taps_work() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(0);
    for bits in [FIRE, LEFT, RIGHT] {
        for first_tap_paused in [false, true] {
            let mut g = running();
            if first_tap_paused {
                g.sample_paused_input(bits, 100);
            } else {
                sample(&mut g, bits, 100);
                g.tick(&segment, &bank);
            }
            g.sample_paused_input(0, 120);
            sample(&mut g, bits, 200);
            g.tick(&segment, &bank);
            assert_eq!(g.bombs, 3, "a fire tap cannot pair across pause");
            assert_eq!(g.roll_ticks, 0.0, "a direction tap cannot pair across pause");
            sample(&mut g, 0, 220);
            sample(&mut g, bits, 300);
            g.tick(&segment, &bank);
            if bits == FIRE {
                assert_eq!(g.bombs, 2, "two resumed fire taps still drop a bomb");
            } else {
                assert_eq!(g.roll_ticks, 25.0);
                assert_eq!(g.roll_direction, if bits == LEFT { -1 } else { 1 });
            }
        }
    }
}

#[test]
fn held_steering_and_autofire_resume_without_replaying_a_paused_edge() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(0);
    let mut g = running();
    g.sample_paused_input(0, 2000);
    assert_eq!(g.hud().charge, 255);
    g.sample_paused_input(FIRE | RIGHT | UP, 2020);
    g.sample_paused_input(FIRE | RIGHT | UP, 3000);
    sample(&mut g, FIRE | RIGHT | UP, 3020);
    g.tick(&segment, &bank);
    assert!(g.flight.vel[0] > 0.0 && g.flight.vel[1] > 0.0);
    assert_eq!(g.shots.iter().filter(|shot| shot.kind != 0).count(), 1);
    assert_eq!((g.shots[0].kind, g.shots[0].damage), (1, 1));
    assert_eq!((g.bombs, g.roll_ticks, g.hud().charge), (3, 0.0, 0));
}

#[test]
fn paused_charge_tracks_release_through_clock_wrap_and_fires_after_resume() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(0);
    let mut g = running();
    let release = u16::MAX as u32 - 1490;
    g.sample_paused_input(FIRE, (release - 20) as u16);
    g.sample_paused_input(0, release as u16);
    for elapsed in (20..=70_000u32).step_by(20) {
        g.sample_paused_input(0, (release + elapsed) as u16);
        let expected = if elapsed <= 1000 {
            0
        } else if elapsed >= 2000 {
            255
        } else {
            ((elapsed - 1000) * 51 / 200) as u8
        };
        assert_eq!(g.hud().charge, expected, "paused for {elapsed} ms");
    }
    sample(&mut g, FIRE, release + 70_020);
    g.tick(&segment, &bank);
    assert_eq!(g.shots.iter().filter(|shot| shot.kind != 0).count(), 1);
    assert_eq!((g.shots[0].kind, g.shots[0].damage), (3, 4));
    assert_eq!(g.bombs, 3);
}

#[test]
fn charge_uses_elapsed_milliseconds_and_wraps_safely() {
    let mut g = running();
    sample(&mut g, FIRE, u16::MAX as u32 - 1500);
    sample(&mut g, 0, u16::MAX as u32 - 1490);
    sample(&mut g, 0, 509);
    assert_eq!(g.hud().charge, 255);
    sample(&mut g, FIRE, 510);
    assert_eq!(g.controls.shot_charge, 255);
}
#[test]
fn remembered_instants_survive_the_clock_wrapping_many_times() {
    // Twenty minutes of idle sampling (over eighteen clock wraps): the charge
    // stays saturated and a single old tap never pairs with a new one.
    let mut g = running();
    sample(&mut g, FIRE, 100);
    sample(&mut g, 0, 120);
    sample(&mut g, RIGHT, 300);
    sample(&mut g, 0, 320);
    let mut ms = 320u32;
    while ms < 20 * 60 * 1000 {
        ms += 100;
        sample(&mut g, 0, ms);
        let elapsed = ms - 120;
        let expected = if elapsed <= 1000 {
            0
        } else if elapsed >= 2000 {
            255
        } else {
            ((elapsed - 1000) * 51 / 200) as u8
        };
        assert_eq!(g.hud().charge, expected, "at {ms}");
    }
    assert!((g.controls.flags & RIGHT_ARMED == 0) && (g.controls.flags & FIRE_ARMED == 0));
    sample(&mut g, RIGHT, ms + 20);
    assert_eq!(
        g.controls.roll_pending, 0,
        "a tap twenty minutes later is a first tap"
    );
    sample(&mut g, 0, ms + 40);
    sample(&mut g, RIGHT, ms + 60);
    assert_eq!(
        g.controls.roll_pending, 1,
        "the second tap within the window rolls"
    );
    sample(&mut g, FIRE, ms + 80);
    assert!(
        (g.controls.flags & BOMB_PENDING == 0),
        "an ancient fire tap is not half of a double tap"
    );
    assert_eq!(g.controls.shot_charge, 255);
}
#[test]
fn three_deaths_reach_game_over_and_fresh_press_restarts() {
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let mut g = running();
    for life in (0..3).rev() {
        g.invulnerability = 0.0;
        g.damage_player(100);
        assert_eq!(g.lives, life);
        if life > 0 {
            for _ in 0..75 {
                g.tick(&segment, &test_bank(g.segment_index()));
            }
        }
    }
    assert_eq!(g.mode, Mode::GameOver);
    g.controls.bits = FIRE;
    sample(&mut g, FIRE, 5000);
    g.tick(&segment, &test_bank(g.segment_index()));
    assert_eq!(g.mode, Mode::GameOver);
    sample(&mut g, 0, 5020);
    sample(&mut g, FIRE, 5040);
    g.tick(&segment, &test_bank(g.segment_index()));
    assert_eq!(g.mode, Mode::Playing);
    assert_eq!(g.lives, 3);
    assert_eq!(g.score, 0);
    assert_eq!(g.hud().distance, 0);
}
#[test]
fn partial_charge_scales_damage_and_full_charge_deals_four() {
    let mut g = running();
    g.fire_player(0);
    g.fire_player(127);
    g.fire_player(254);
    g.fire_player(255);
    assert_eq!(
        [
            g.shots[0].damage,
            g.shots[1].damage,
            g.shots[2].damage,
            g.shots[3].damage
        ],
        [1, 2, 3, 4]
    );
    assert_eq!(
        [
            g.shots[0].kind,
            g.shots[1].kind,
            g.shots[2].kind,
            g.shots[3].kind
        ],
        [1, 1, 1, 3]
    );
    g.update_shots(&test_bank(g.segment_index()));
    assert!(g.shots[..3]
        .iter()
        .all(|shot| shot.pos.z == PLAYER_Z + 18.0 + 48.0));
    assert_eq!(g.shots[3].pos.z, PLAYER_Z + 18.0 + 32.0);
}
#[test]
fn missile_launch_is_retained_when_the_game_audio_queue_is_full() {
    let mut g = running();
    while g.pop_audio().is_some() {}
    for effect in [Effect::EnemyFire, Effect::Fire, Effect::Meteor, Effect::EnemyExplosion,
        Effect::Footstep, Effect::BirdCall, Effect::Transport, Effect::TransportAway] {
        g.sound(effect, 0);
    }
    assert_eq!(g.audio_len, 8);
    g.fire_player(255);
    for _ in 0..AUDIO_CAPACITY - 1 {
        assert!(g.pop_audio().unwrap().effect.priority() < Effect::MissileLaunch.priority());
    }
    assert_eq!(
        g.pop_audio(),
        Some(AudioEvent {
            effect: Effect::MissileLaunch,
            pan: 0,
        })
    );
    assert!(g.pop_audio().is_none());
}
fn enemy(kind: u8, x: i16, y: i16, z: i16) -> Actor {
    enemy_at(kind, Vec3::new(f32::from(x), f32::from(y), f32::from(z)))
}
fn enemy_at(kind: u8, pos: Vec3) -> Actor {
    let Vec3 { x, y, z } = pos;
    Actor {
        pos: Vec3 { x, y, z },
        origin_x: x,
        origin_y: y,
        kind,
        hp: if kind == assets::TURRET { 6 } else { 3 },
        approach_speed: if kind == assets::DIVER { 12.0 } else { 8.0 },
        ..Actor::EMPTY
    }
}
#[test]
fn missile_random_acquisition_covers_every_candidate_count_without_bias() {
    let origin = Vec3 { x: 0.0, y: 0.0, z: 200.0 };
    let bank = test_bank(0);
    // The core is exposed only after both turrets die, so fourteen is the
    // largest possible candidate set: twelve actors and two boss turrets.
    for count in 0..=ACTORS + 2 {
        let mut g = running();
        for index in 0..count.min(ACTORS) {
            g.actors[index] = enemy(assets::FIGHTER, index as i16 * 10, 0, 900);
        }
        g.boss_started = count > ACTORS;
        g.bosses[0].left = u8::from(count > ACTORS);
        g.bosses[0].right = u8::from(count > ACTORS + 1);
        g.bosses[0].core = BOSS_CORE_HP;
        let seed = g.missile_rng;
        if count == 0 {
            let mut lock = 15;
            assert_eq!(g.missile_target(origin, &mut lock, &bank), None);
            assert_eq!((lock, g.missile_rng), (0, seed));
            continue;
        }
        let mut selections = [0; ACTORS + 3];
        for _ in 0..16 * count {
            let mut lock = 0;
            let (target, _) = g.missile_target(origin, &mut lock, &bank).unwrap();
            assert!((1..=count as u8).contains(&lock));
            selections[lock as usize - 1] += 1;
            if lock as usize <= ACTORS {
                assert_eq!(
                    target,
                    actor_center_sim(&g.actors[lock as usize - 1], &bank)
                );
            } else {
                assert_eq!(target.x, if lock == 13 { -130.0 } else { 130.0 });
            }
        }
        assert!(selections[..count].iter().all(|selected| *selected == 16));
        if count == 1 {
            assert_eq!(g.missile_rng, seed, "one candidate needs no random draw");
        }
    }
}
#[test]
fn missile_random_acquisition_is_reproducible_for_every_nonzero_seed() {
    let origin = Vec3 { x: 0.0, y: 0.0, z: 200.0 };
    let bank = test_bank(0);
    let mut seen = [false; 3];
    for seed in 1..=u8::MAX {
        let mut g = running();
        for index in 0..3 {
            g.actors[index] = enemy(assets::FIGHTER, index as i16 * 30, 0, 700);
        }
        g.missile_rng = seed;
        let mut replay = running();
        replay.actors = g.actors;
        replay.missile_rng = seed;
        let mut lock = 0;
        let mut replay_lock = 0;
        for _ in 0..12 {
            let target = g.missile_target(origin, &mut lock, &bank);
            assert_eq!(
                target,
                replay.missile_target(origin, &mut replay_lock, &bank)
            );
            assert_eq!((lock, g.missile_rng), (replay_lock, replay.missile_rng));
            assert!((1..=3).contains(&lock));
            seen[lock as usize - 1] = true;
            lock = 0;
            replay_lock = 0;
        }
    }
    assert_eq!(seen, [true; 3]);
}
#[test]
fn missile_keeps_its_random_lock_when_closer_targets_appear() {
    let mut g = running();
    let bank = test_bank(0);
    let origin = Vec3 { x: 0.0, y: 0.0, z: 200.0 };
    g.actors[0] = enemy(assets::FIGHTER, 0, 0, 300);
    g.actors[1] = enemy(assets::DIVER, -80, 0, 1600);
    g.actors[2] = enemy(assets::FIGHTER, 40, 0, 700);
    let mut lock = 0;
    assert_eq!(
        g.missile_target(origin, &mut lock, &bank),
        Some((g.actors[1].pos, 44.0))
    );
    assert_eq!((lock, g.missile_rng), (2, 0x26));
    g.actors[0].pos.z = 201.0;
    g.actors[2].pos.x = 0.0;
    g.actors[1].pos = Vec3 {
        x: 70.0,
        y: -20.0,
        z: 1500.0,
    };
    g.actors[1].approach_speed = 14.0;
    assert_eq!(
        g.missile_target(origin, &mut lock, &bank),
        Some((g.actors[1].pos, 46.0))
    );
    assert_eq!(
        (lock, g.missile_rng),
        (2, 0x26),
        "a valid lock consumes no randomness"
    );
}
#[test]
fn missile_candidates_exclude_empty_dead_passed_and_indestructible_actors() {
    let mut g = Game::preview_at_for_test(12);
    let bank = test_bank(12);
    let origin = Vec3 { x: 0.0, y: 0.0, z: 200.0 };
    g.actors[0] = enemy(assets::ROCK, 0, 0, 300);
    g.actors[0].hp = 255;
    g.actors[1] = enemy(assets::BUILDING, 0, 0, 300);
    g.actors[1].hp = 255;
    g.actors[2] = enemy(assets::FIGHTER, 0, 0, 199);
    g.actors[3] = enemy(assets::FIGHTER, 0, 0, 200);
    g.actors[4] = enemy(assets::FIGHTER, 0, 0, 400);
    g.actors[4].hp = 0;
    g.actors[5] = enemy(0, 0, 0, 500);
    g.actors[5].flags = assets::SMALL_DEBRIS;
    g.actors[6] = enemy(assets::ROCK, 70, -10, 800);
    g.actors[6].flags = assets::SMALL_DEBRIS;
    g.actors[6].hp = 2;
    for invalid_lock in 0..=6 {
        let mut lock = invalid_lock;
        assert_eq!(
            g.missile_target(origin, &mut lock, &bank),
            Some((
                Vec3 {
                    x: 70.0,
                    y: 0.0,
                    z: 800.0
                },
                40.0
            ))
        );
        assert_eq!(lock, 7);
        assert_eq!(g.missile_rng, 0xA5);
    }
}
#[test]
fn missile_reacquires_after_death_slot_reuse_and_passing_and_coasts_without_targets() {
    let mut g = running();
    let mut s = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 200.0 },
        kind: 3,
        damage: 4,
        ..Shot::EMPTY
    };
    let mut lock = 0;
    g.actors[0] = enemy(assets::FIGHTER, 100, 0, 700);
    g.steer_missile(&mut s, &mut lock, &test_bank(g.segment_index()));
    assert_eq!(s.dx, 1.0);
    assert_eq!(lock, 1);
    g.actors[0].kind = 0;
    g.steer_missile(&mut s, &mut lock, &test_bank(g.segment_index()));
    assert_eq!(lock, 0);
    assert_eq!(
        s.dx, 0.0,
        "lost target reduces steering without stale references"
    );
    g.actors[0] = enemy(assets::FIGHTER, -100, 0, 700);
    g.steer_missile(&mut s, &mut lock, &test_bank(g.segment_index()));
    assert_eq!(lock, 1);
    assert_eq!(s.dx, -1.0, "a reused slot is considered at its new position");
    g.actors[0].pos.z = 199.0;
    g.steer_missile(&mut s, &mut lock, &test_bank(g.segment_index()));
    assert_eq!(lock, 0);
    assert_eq!(
        s.dx, 0.0,
        "the seeker cannot turn back toward a passed target"
    );
    g.shots[0] = s;
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.shots[0].pos, Vec3 { x: 0.0, y: 0.0, z: 232.0 });
    for _ in 0..70 {
        g.update_shots(&test_bank(g.segment_index()));
    }
    assert_eq!(
        g.shots[0].kind, 0,
        "unguided missiles expire at the existing range limit"
    );
    assert_eq!(g.missile_lock(0), 0);
}
#[test]
fn missiles_acquire_on_first_update_and_can_share_the_same_target() {
    let mut g = running();
    let bank = test_bank(0);
    g.actors[0] = enemy(assets::FIGHTER, 70, 0, 1800);
    g.fire_player(255);
    assert_eq!(g.missile_lock(0), 0);
    assert_eq!(g.missile_rng, 0xA5);
    g.update_shots(&bank);
    assert_eq!(g.missile_lock(0), 1);
    g.fire_player(255);
    assert_eq!((g.missile_lock(0), g.missile_lock(1)), (1, 0));
    g.update_shots(&bank);
    assert_eq!((g.missile_lock(0), g.missile_lock(1)), (1, 1));
    assert_eq!(g.missile_rng, 0xA5);
}
#[test]
fn actor_slot_reuse_invalidates_all_missile_locks_to_its_previous_occupant() {
    let mut g = running();
    let bank = test_bank(0);
    g.actors[0] = enemy(assets::FIGHTER, 80, 0, 1000);
    g.actors[1] = enemy(assets::DIVER, -80, 0, 1200);
    for slot in 0..SHOTS {
        g.set_missile_lock(slot, 1 + (slot % 2) as u8);
    }
    g.kill_actor(0, &bank);
    g.spawn_actor(
        Spawn {
            kind: assets::FIGHTER,
            x: -80,
            ..Spawn::default()
        },
        0.0,
        &bank,
    );
    assert_eq!(g.actors[0].pos.x, -80.0);
    for slot in 0..SHOTS {
        assert_eq!(g.missile_lock(slot), if slot % 2 == 0 { 0 } else { 2 });
    }
    // Invalidating the odd half of every packed byte must preserve its even
    // neighbor, including both the first and last projectile slots.
    for slot in (0..SHOTS).step_by(2) {
        g.set_missile_lock(slot, 15);
    }
    g.kill_actor(1, &bank);
    g.spawn_actor(
        Spawn {
            kind: assets::DIVER,
            ..Spawn::default()
        },
        0.0,
        &bank,
    );
    for slot in 0..SHOTS {
        assert_eq!(g.missile_lock(slot), if slot % 2 == 0 { 15 } else { 0 });
    }
}
#[test]
fn missile_lock_clears_on_impact_and_range_expiry() {
    let bank = test_bank(0);
    for z in [700, 3000] {
        let mut g = running();
        g.actors[0] = enemy(assets::FIGHTER, 0, 0, z);
        g.shots[0] = Shot {
            pos: Vec3 {
                x: 0.0,
                y: 0.0,
                z: if z == 700 { 668.0 } else { 2390.0 },
            },
            damage: 4,
            kind: 3,
            ..Shot::EMPTY
        };
        g.set_missile_lock(0, 1);
        g.update_shots(&bank);
        assert_eq!(g.shots[0].kind, 0);
        assert_eq!(g.missile_lock(0), 0);
    }
}
#[test]
fn missile_scene_resets_clear_locks_and_respawns_preserve_random_sequence() {
    let mut g = running();
    g.missile_targets.fill(0xef);
    g.missile_rng = 0x37;
    g.respawn();
    assert_eq!(g.missile_targets, [0; SHOTS]);
    assert_eq!(g.missile_rng, 0x37);
    g.missile_targets.fill(0xef);
    g.reset_scene(Mode::Attract, 6, 100.0);
    assert_eq!(g.missile_targets, [0; SHOTS]);
    assert_eq!(g.missile_rng, 0xA5);
    g.missile_targets.fill(0xef);
    g.missile_rng = 0x49;
    g.reset_run();
    assert_eq!(g.missile_targets, [0; SHOTS]);
    assert_eq!(g.missile_rng, 0xA5);
}
#[test]
fn missile_guidance_reaches_moving_fighters_divers_and_distant_opposite_side_turrets() {
    for kind in [assets::FIGHTER, assets::DIVER, assets::TURRET] {
        for z in [1000, 1200, 1400, 1800] {
            let mut g = running();
            g.player.x = 100.0;
            g.player.y = if kind == assets::TURRET { 65.0 } else { -65.0 };
            g.actors[0] = if kind == assets::TURRET {
                enemy(kind, -95, -90, z)
            } else {
                enemy(kind, -80, 35, z)
            };
            g.fire_player(255);
            let initial_hp = g.actors[0].hp;
            let mut hit = false;
            for _ in 0..60 {
                let before = g.shots[0];
                g.update_actors(&test_bank(g.segment_index()));
                g.update_shots(&test_bank(g.segment_index()));
                let after = g.shots[0];
                // Guidance turns by at most one unit a beat a beat; the f32
                // sum `v + 1.0` can round the measured change past 1 by an ulp.
                assert!((after.dx - before.dx).abs() <= 1.0 + 1e-5);
                assert!((after.dy - before.dy).abs() <= 1.0 + 1e-5);
                assert!(after.dx.abs() <= 12.0 && after.dy.abs() <= 12.0);
                if g.actors[0].kind == 0 || g.actors[0].hp < initial_hp {
                    hit = true;
                    assert_eq!(g.shots[0].kind, 0);
                    if kind == assets::TURRET {
                        assert_eq!(g.actors[0].hp, 2, "missile damage remains four");
                    } else {
                        assert_eq!(g.score, units(100), "missile kills use ordinary scoring");
                    }
                    break;
                }
            }
            assert!(hit, "missile missed kind {kind} at initial z {z}");
        }
    }
}
#[test]
fn missile_boss_targeting_tracks_live_turrets_then_exposed_core() {
    let mut g = running();
    g.boss_started = true;
    g.bosses[0].pos.z = 900.0;
    let origin = Vec3 { x: 0.0, y: 0.0, z: 200.0 };
    let mut lock = 0;
    assert_eq!(
        g.missile_target(origin, &mut lock, &test_bank(g.segment_index())),
        Some((
            Vec3 {
                x: 130.0,
                y: 30.0,
                z: 830.0
            },
            40.0
        ))
    );
    assert_eq!(lock, 14);
    g.bosses[0].right = 0;
    g.bosses[0].pos.z = 680.0;
    assert_eq!(
        g.missile_target(origin, &mut lock, &test_bank(g.segment_index())),
        Some((
            Vec3 {
                x: -130.0,
                y: 30.0,
                z: 610.0
            },
            32.0
        ))
    );
    assert_eq!(lock, 13);
    g.bosses[0].left = 0;
    assert_eq!(
        g.missile_target(origin, &mut lock, &test_bank(g.segment_index())),
        Some((Vec3 { x: 0.0, y: 0.0, z: 480.0 }, 32.0))
    );
    assert_eq!(lock, 15);
    g.fire_player(255);
    for _ in 0..20 {
        g.update_shots(&test_bank(g.segment_index()));
    }
    assert_eq!(g.bosses[0].core, 116);
    g.boss_defeated = true;
    assert_eq!(
        g.missile_target(origin, &mut lock, &test_bank(g.segment_index())),
        None
    );
    assert_eq!(lock, 0);
}
#[test]
fn missile_rejects_shielded_dead_passed_and_inactive_boss_locks() {
    let mut g = running();
    let bank = test_bank(0);
    let origin = Vec3 { x: 0.0, y: 0.0, z: 200.0 };
    g.boss_started = true;
    g.bosses[0].pos.z = 680.0;
    let mut lock = 15;
    assert!(g.missile_target(origin, &mut lock, &bank).is_some());
    assert_eq!(lock, 14, "a shielded core lock reacquires a live turret");
    g.bosses[0].left = 0;
    g.bosses[0].right = 0;
    g.bosses[0].core = 0;
    assert_eq!(g.missile_target(origin, &mut lock, &bank), None);
    assert_eq!(lock, 0);
    g.bosses[0].core = 120;
    g.bosses[0].pos.z = origin.z - BOSS_CORE_Z;
    lock = 15;
    assert_eq!(g.missile_target(origin, &mut lock, &bank), None);
    assert_eq!(lock, 0, "targets at the missile depth are no longer ahead");
    g.bosses[0].pos.z = 680.0;
    g.boss_started = false;
    lock = 15;
    assert_eq!(g.missile_target(origin, &mut lock, &bank), None);
    assert_eq!(lock, 0);
}
#[test]
fn enemy_shot_boxes_cover_their_scaled_boundaries_in_every_roster() {
    for level in 0..assets::SEGMENT_COUNT {
        let bank = test_bank(level);
        for kind in 1..=bank.enemy_count() {
            let center_y = bank.enemy(kind).center_y as i16;
            for (offset, hit) in [(28.0, true), (29.0, false), (-28.0, true), (-29.0, false)] {
                for axis in 0..3 {
                    let mut g = running();
                    g.actors[0] = enemy(kind, 0, -center_y, 700);
                    let hp = g.actors[0].hp;
                    // Positive depth probes start at the rear boundary;
                    // negative probes finish at the front boundary.
                    g.shots[0] = Shot {
                        pos: Vec3 {
                            x: if axis == 0 { offset } else { 0.0 },
                            y: if axis == 1 { offset } else { 0.0 },
                            z: if axis == 2 {
                                700.0 + offset - if offset < 0.0 { 48.0 } else { 0.0 }
                            } else {
                                652.0
                            },
                        },
                        kind: 1,
                        damage: 1,
                        ..Shot::EMPTY
                    };
                    g.update_shots(&bank);
                    assert_eq!(
                        g.actors[0].hp,
                        hp - u8::from(hit),
                        "{level}/{kind}, axis {axis}, offset {offset}"
                    );
                    assert_eq!(g.shots[0].kind == 0, hit);
                }
            }
        }
    }
}
#[test]
fn scaled_ram_boxes_include_depth_while_obstacles_keep_their_original_depth() {
    for (kind, center_y, radius, depth) in [
        (assets::TURRET, 19, 27, assets::enemy_scaled(32)),
        (assets::ROCK, 20, 36, 32),
    ] {
        for (x, dz, hit) in [
            (radius, depth - 1, true),
            (radius + 1, 0, false),
            (0, depth, false),
        ] {
            let mut g = running();
            g.actors[0] = enemy(kind, x, -center_y, 0);
            g.actors[0].pos.z = PLAYER_Z + f32::from(dz) + 8.0;
            g.update_actors(&test_bank(0));
            assert_eq!(
                g.shield,
                if hit { 85 } else { 100 },
                "kind {kind}, x {x}, depth {dz}"
            );
        }
    }
}
#[test]
#[cfg(feature = "host-tools")]
fn actors_fly_through_the_near_plane_until_their_mesh_is_fully_behind_it() {
    use crate::render::{Renderer, NEAR};
    #[derive(Default)]
    struct Count(usize);
    impl GeometrySink for Count {
        fn triangle(&mut self, _: Vec3, _: Vec3, _: Vec3, _: u8, _: u8) {
            self.0 += 1;
        }
    }
    for level in [0, 2, 6, 12] {
        let bank = test_bank(level);
        for kind in (1..=bank.enemy_count()).chain([assets::ROCK, assets::BUILDING]) {
            let depths = (0..bank.vertex_count(kind)).map(|index| bank.vertex(kind, index).z);
            let front = depths.clone().fold(f32::MIN, f32::max);
            let back = depths.fold(f32::MAX, f32::min);
            assert!(
                ACTOR_RETIRE_Z + front < NEAR,
                "level {level} kind {kind} can still be visible when retired"
            );
            // A straddling solid still reaches clipping, but can have no
            // front-facing remainder when the camera is inside its hull.
            let straddle = NEAR - front + 16.0;
            assert!(
                straddle + back < NEAR,
                "level {level} kind {kind} fixture does not straddle"
            );
            for (z, drawn) in [
                (80.0, Some(true)),
                (straddle, None),
                (NEAR - front - 1.0, Some(false)),
                (ACTOR_RETIRE_Z, Some(false)),
            ] {
                let mut g = running();
                g.actors[0] = enemy_at(kind, Vec3::new(0.0, 0.0, z));
                let mut renderer = Renderer::new();
                renderer.begin(0);
                g.render_combat(
                    &mut SceneBudget {
                        sink: &mut renderer,
                        count: 0,
                        limit: 174,
                        camera_y: 0.0,
                        color_override: 0,
                        extra_flags: 0,
                    },
                    &bank,
                );
                if let Some(drawn) = drawn {
                    assert_eq!(
                        renderer.triangle_count > 0,
                        drawn,
                        "level {level} kind {kind} at z {z}"
                    );
                } else {
                    let mut authored = Count::default();
                    g.render_combat(
                        &mut SceneBudget {
                            sink: &mut authored,
                            count: 0,
                            limit: 174,
                            camera_y: 0.0,
                            color_override: 0,
                            extra_flags: 0,
                        },
                        &bank,
                    );
                    assert_eq!(
                        authored.0,
                        bank.face_count(kind) as usize,
                        "straddling actors must still submit their complete hull"
                    );
                }
                assert_eq!(renderer.dropped, 0);
            }
        }
    }
}
#[test]
fn actors_and_pickups_retire_only_behind_the_near_plane() {
    use crate::render::NEAR;
    let bank = test_bank(0);
    for kind in [assets::FIGHTER, assets::DIVER, assets::TURRET, assets::ROCK] {
        let mut g = running();
        // The fastest approach is 14 units per tick, so this actor stays
        // above the retire depth; the other one is already behind it.
        g.actors[0] = enemy_at(kind, Vec3::new(0.0, 0.0, ACTOR_RETIRE_Z + 31.0));
        g.actors[1] = enemy_at(kind, Vec3::new(0.0, 0.0, ACTOR_RETIRE_Z - 1.0));
        g.update_actors(&bank);
        assert_ne!(
            g.actors[0].kind, 0,
            "kind {kind} retired while still drawable"
        );
        assert_eq!(
            g.actors[1].kind, 0,
            "kind {kind} survived behind the retire depth"
        );
        assert_eq!(g.shield, 100);
    }
    let mut g = running();
    g.pickups[0] = Pickup {
        pos: Vec3 {
            x: 0.0,
            y: 0.0,
            z: NEAR + SPEED,
        },
        kind: 2,
    };
    g.pickups[1] = Pickup {
        pos: Vec3 {
            x: 0.0,
            y: 0.0,
            z: NEAR + SPEED - 1.0,
        },
        kind: 1,
    };
    g.update_pickups();
    assert_eq!((g.pickups[0].kind, g.pickups[1].kind), (2, 0));
}
#[test]
fn scaled_enemy_proxies_cover_distant_and_budget_limited_rendering() {
    #[derive(Default)]
    struct Capture(std::vec::Vec<Vec3>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, _: u8, _: u8) {
            self.0.extend([a, b, c]);
        }
    }
    for level in 0..assets::SEGMENT_COUNT {
        // Give the lightweight descriptor-only fixtures enough authored faces
        // to exercise the budget fallback as well as the distance fallback.
        let mut bytes = model_bank_for_tests();
        bytes[5] = level;
        let bank = AssetBank::new(&bytes).unwrap();
        for kind in (1..=bank.enemy_count()).chain([assets::ROCK, assets::BUILDING]) {
            for (z, limit) in [(1800, 174), (700, 2)] {
                let mut g = running();
                g.actors[0] = enemy(kind, 0, 0, z);
                let mut capture = Capture::default();
                g.render_combat(
                    &mut SceneBudget {
                        sink: &mut capture,
                        count: 0,
                        limit,
                        camera_y: 0.0,
                        color_override: 0,
                        extra_flags: 0,
                    },
                    &bank,
                );
                assert_eq!(capture.0.len(), 6);
                let radius = match kind {
                    assets::FIGHTER => assets::enemy_scaled(22),
                    assets::ROCK | assets::BUILDING => 18,
                    _ => assets::enemy_scaled(18),
                };
                let radius = f32::from(radius);
                let center_y = actor_center(g.actors[0], &bank).y;
                let xs = capture.0.iter().map(|v| v.x);
                let ys = capture.0.iter().map(|v| v.y);
                assert_eq!(
                    (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max)),
                    (-radius, radius)
                );
                assert_eq!(
                    (ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max)),
                    (center_y - radius, center_y + radius)
                );
            }
        }
    }
}
#[test]
fn all_boss_turret_shots_keep_inclusive_bounds_and_ignore_destroyed_sides() {
    // Independently recorded scaled turret bounds: X +/-84..176,
    // Y -16..76, Z 514..706 when the boss is parked at Z 680.
    for stage in [3, 7, 11] {
        for side in [-1, 1] {
            for hp in [0u8, 1, 20] {
                for (x, y, old_z, inside) in [
                    (130, 30, 562, true),
                    (83, 30, 562, false),
                    (84, 30, 562, true),
                    (176, 30, 562, true),
                    (177, 30, 562, false),
                    (130, -17, 562, false),
                    (130, -16, 562, true),
                    (130, 76, 562, true),
                    (130, 77, 562, false),
                    (130, 30, 465, false),
                    (130, 30, 466, true),
                    (130, 30, 706, true),
                    (130, 30, 707, false),
                    (84, -16, 466, true),
                    (176, 76, 706, true),
                ] {
                    let mut game = running();
                    set_rail(&mut game, stage as f32 * SECTION_TICKS + BOSS_START_TICKS);
                    game.boss_started = true;
                    game.bosses[0].pos.z = 680.0;
                    if side < 0 {
                        game.bosses[0].left = hp;
                    } else {
                        game.bosses[0].right = hp;
                    }
                    game.shots[0] = Shot {
                        pos: Vec3::new((x * side) as f32, y as f32, old_z as f32),
                        kind: 1,
                        damage: 4,
                        ..Shot::EMPTY
                    };
                    game.update_shots(&test_bank(stage as u8));
                    let hit = inside && hp != 0;
                    let actual = if side < 0 {
                        (game.bosses[0].left, game.bosses[0].right)
                    } else {
                        (game.bosses[0].right, game.bosses[0].left)
                    };
                    assert_eq!(
                        actual,
                        (if hit { hp.saturating_sub(4) } else { hp }, 40),
                        "stage {stage}, side {side}, hp {hp}, ({x},{y},{old_z})"
                    );
                    assert_eq!(
                        (game.bosses[0].core, game.boss_defeated, game.score),
                        (120, false, 0)
                    );
                    assert_eq!(game.shots[0].kind, if hit { 0 } else { 1 });
                    assert_eq!(
                        game.pop_audio().map(|event| (event.effect, event.pan)),
                        hit.then_some((if hp <= 4 {Effect::EnemyExplosion} else {Effect::BossHit}, (side * 100) as i8))
                    );
                    assert!(game.pop_audio().is_none());
                }
            }
        }
    }
}

#[test]
fn all_boss_cores_absorb_shielded_shots_at_the_same_inclusive_bounds() {
    for stage in [3, 7, 11] {
        for (left, right) in [(20, 20), (0, 20), (20, 0), (0, 0)] {
            for (x, y, old_z, hit) in [
                (0i16, 0i16, 432i16, true),
                (-60, 0, 432, true),
                (60, 0, 432, true),
                (-61, 0, 432, false),
                (61, 0, 432, false),
                (0, -60, 432, true),
                (0, 60, 432, true),
                (0, -61, 432, false),
                (0, 61, 432, false),
                (0, 0, 335, false),
                (0, 0, 336, true),
                (0, 0, 576, true),
                (0, 0, 577, false),
                (-60, -60, 336, true),
                (60, 60, 576, true),
            ] {
                let mut game = running();
                set_rail(&mut game, stage as f32 * SECTION_TICKS + BOSS_START_TICKS);
                game.boss_started = true;
                game.bosses[0].pos.z = 680.0;
                game.bosses[0].left = left;
                game.bosses[0].right = right;
                game.shots[0] = Shot {
                    pos: Vec3::new(x as f32, y as f32, old_z as f32),
                    kind: 1,
                    damage: 4,
                    ..Shot::EMPTY
                };
                game.update_shots(&test_bank(stage as u8));
                assert_eq!((game.bosses[0].left, game.bosses[0].right), (left, right));
                assert_eq!(
                    game.bosses[0].core,
                    if hit && left == 0 && right == 0 {
                        116
                    } else {
                        120
                    },
                    "stage {stage}, shields ({left},{right}), ({x},{y},{old_z})"
                );
                assert_eq!(game.shots[0].kind, if hit { 0 } else { 1 });
                assert_eq!(
                    game.pop_audio().map(|event| (event.effect, event.pan)),
                    hit.then_some((Effect::BossHit, (x.signum() * 100) as i8))
                );
                assert!(game.pop_audio().is_none());
            }
        }
    }
}

#[test]
fn all_boss_shots_keep_actor_priority_and_single_core_death_feedback() {
    for stage in [3, 7, 11] {
        let bank = test_bank(stage as u8);
        for side in [-1, 1] {
            let mut game = running();
            set_rail(&mut game, stage as f32 * SECTION_TICKS + BOSS_START_TICKS);
            game.boss_started = true;
            game.bosses[0].pos.z = 680.0;
            game.actors[0] = enemy(assets::FIGHTER, 130 * side, 30, 610);
            game.actors[0].hp = 6;
            game.shots[0] = Shot {
                pos: Vec3 {
                    x: (130 * side) as f32,
                    y: 30.0,
                    z: 562.0,
                },
                kind: 1,
                damage: 4,
                ..Shot::EMPTY
            };
            game.update_shots(&bank);
            assert_eq!(game.actors[0].hp, 2);
            assert_eq!(
                (game.bosses[0].left, game.bosses[0].right, game.bosses[0].core),
                (40, 40, 120)
            );
            assert_eq!(game.shots[0].kind, 0);
            assert_eq!(game.pop_audio().unwrap().effect, Effect::EnemyHit);
            assert!(game.pop_audio().is_none());
        }
        let mut game = running();
        set_rail(&mut game, stage as f32 * SECTION_TICKS + BOSS_START_TICKS);
        game.boss_started = true;
        game.bosses[0].pos.z = 680.0;
        game.bosses[0].left = 0;
        game.bosses[0].right = 0;
        game.bosses[0].core = 4;
        let shot = Shot {
            pos: Vec3 { x: 0.0, y: 0.0, z: 432.0 },
            kind: 1,
            damage: 4,
            ..Shot::EMPTY
        };
        // An indestructible obstacle absorbs the shot before the exposed core.
        game.actors[0] = enemy(assets::ROCK, 0, -20, 480);
        game.actors[0].hp = 255;
        game.shots[0] = shot;
        game.update_shots(&bank);
        assert_eq!((game.bosses[0].core, game.score, game.shots[0].kind), (4, 0, 0));
        assert_eq!(game.pop_audio().unwrap().effect, Effect::EnemyHit);
        assert!(game.pop_audio().is_none());
        game.actors[0] = Actor::EMPTY;
        game.shots[0] = shot;
        game.update_shots(&bank);
        assert_eq!(
            (game.bosses[0].core, game.score, game.shots[0].kind),
            (0, units(5000), 0)
        );
        assert!(game.boss_defeated);
        assert_eq!(game.pop_audio().unwrap().effect, Effect::BossExplosion);
        assert!(game.pop_audio().is_none());
        game.shots[0] = shot;
        game.update_shots(&bank);
        assert_eq!((game.score, game.shots[0].kind), (units(5000), 1));
        assert!(game.pop_audio().is_none());
    }
}

#[test]
fn enlarged_carrier_targets_are_reachable_and_fire_from_the_visible_parts() {
    for side in [-1, 1] {
        for (x, hit) in [
            (83, false),
            (84, true),
            (100, true),
            (176, true),
            (177, false),
        ] {
            let mut g = running();
            g.boss_started = true;
            g.bosses[0].pos.z = 680.0;
            g.shots[0] = Shot {
                pos: Vec3 {
                    x: (x * side) as f32,
                    y: 30.0,
                    z: 562.0,
                },
                kind: 1,
                damage: 1,
                ..Shot::EMPTY
            };
            g.update_shots(&test_bank(11));
            assert_eq!(
                if side < 0 { g.bosses[0].left } else { g.bosses[0].right },
                40 - u8::from(hit)
            );
        }
        // Center launches have room to turn during approach; at the parked
        // carrier the player can launch from the corresponding arena edge.
        for (boss_z, player_x) in [(900, 0), (680, 100 * side)] {
            let mut g = running();
            g.boss_started = true;
            g.bosses[0].pos.z = boss_z as f32;
            g.player.x = player_x as f32;
            if side < 0 {
                g.bosses[0].right = 0;
            } else {
                g.bosses[0].left = 0;
            }
            g.fire_player(255);
            for _ in 0..30 {
                g.update_shots(&test_bank(11));
            }
            assert_eq!(
                if side < 0 { g.bosses[0].left } else { g.bosses[0].right },
                36,
                "side {side}, boss_z {boss_z}"
            );
        }
    }
    let mut g = running();
    set_rail(&mut g, 11.0 * SECTION_TICKS + BOSS_START_TICKS);
    g.bosses[0].pos.z = 680.0;
    g.ticks = 40.0;
    g.update_boss();
    assert_eq!(
        g.shots[0].pos,
        Vec3 {
            x: -130.0,
            y: 66.0,
            z: 554.0
        }
    );
    assert_eq!(
        g.shots[1].pos,
        Vec3 {
            x: 130.0,
            y: 66.0,
            z: 554.0
        }
    );
    g.shots.fill(Shot::EMPTY);
    g.bosses[0].left = 0;
    g.bosses[0].right = 0;
    g.ticks = 50.0;
    g.update_boss();
    assert_eq!(
        g.shots[0].pos,
        Vec3 {
            x: -28.0,
            y: 0.0,
            z: 480.0
        }
    );
    assert_eq!(
        g.shots[1].kind, 0,
        "exposed carrier alternates fast core bursts"
    );
    g.shots.fill(Shot::EMPTY);
    g.ticks = 75.0;
    g.update_boss();
    assert_eq!(
        g.shots[0].pos,
        Vec3 {
            x: 28.0,
            y: 0.0,
            z: 480.0
        }
    );
}
#[test]
fn missiles_obey_obstacle_collision_and_boss_core_protection() {
    let mut g = running();
    g.actors[0] = enemy(assets::ROCK, 0, -20, 230);
    g.actors[0].hp = 255;
    g.fire_player(255);
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.shots[0].kind, 0);
    assert_eq!(g.actors[0].hp, 255);
    assert_eq!(g.score, 0);
    g.actors[0] = Actor::EMPTY;
    g.boss_started = true;
    g.bosses[0].pos.z = 680.0;
    g.shots[0] = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 450.0 },
        kind: 3,
        damage: 4,
        ..Shot::EMPTY
    };
    g.update_shots(&test_bank(g.segment_index()));
    assert_eq!(g.shots[0].kind, 0);
    assert_eq!(g.bosses[0].core, 120, "a missile cannot damage a shielded core");
}
#[test]
fn missile_pool_priority_preserves_charge_and_ordinary_shot_rules() {
    let missile = Shot {
        pos: Vec3 { x: 0.0, y: 0.0, z: 198.0 },
        kind: 3,
        damage: 4,
        ..Shot::EMPTY
    };
    let mut g = running();
    g.missile_targets.fill(14);
    g.add_shot(missile);
    assert_eq!(g.shots[0].kind, 3);
    assert_eq!((g.missile_lock(0), g.missile_lock(1)), (0, 14));
    for (i, shot) in g.shots.iter_mut().enumerate() {
        *shot = Shot {
            pos: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 300.0 + i as f32 * 10.0,
            },
            kind: 1,
            ..Shot::EMPTY
        };
    }
    g.shots[2].kind = 2;
    g.add_shot(missile);
    assert_eq!(g.shots[2].kind, 3, "hostiles have first eviction priority");
    assert_eq!((g.missile_lock(2), g.missile_lock(3)), (0, 14));
    assert_eq!(g.shots[23].kind, 1);
    g.add_shot(missile);
    assert_eq!(
        g.shots[23].kind, 3,
        "then replace the farthest ordinary laser"
    );
    assert_eq!((g.missile_lock(22), g.missile_lock(23)), (14, 0));
    g.add_shot(Shot {
        kind: 1,
        ..Shot::EMPTY
    });
    assert_eq!(g.shots[23].kind, 3, "ordinary lasers never evict missiles");
    for (i, shot) in g.shots.iter_mut().enumerate() {
        *shot = Shot {
            pos: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 300.0 + i as f32,
            },
            ..missile
        };
    }
    g.missile_targets.fill(13);
    g.add_shot(missile);
    assert_eq!(
        g.shots[23].pos.z, 198.0,
        "all-missile saturation still fires the charge"
    );
    assert_eq!((g.missile_lock(22), g.missile_lock(23)), (13, 0));
    g.shots[0].kind = 2;
    g.bomb(&test_bank(g.segment_index()));
    assert_eq!(g.shots[0].kind, 0);
    assert_eq!(g.shots[23].kind, 3, "bombs clear only hostile shots");
}
#[test]
fn damage_flash_is_independent_of_immunity_and_resets_with_the_run() {
    let mut g = Game::new();
    g.reset_run();
    assert_eq!((g.invulnerability, g.hit_flash_ticks), (50.0, 0.0));
    g.invulnerability = 0.0;
    g.damage_player(12);
    assert_eq!((g.shield, g.hit_flash_ticks), (88, 35.0));
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    for _ in 0..10 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    g.damage_player(12);
    assert_eq!(
        (g.shield, g.hit_flash_ticks),
        (88, 25.0),
        "ignored hits do not restart the flash"
    );
    for _ in 0..25 {
        g.tick(&segment, &test_bank(g.segment_index()));
    }
    assert_eq!(g.hit_flash_ticks, 0.0);
    g.damage_player(12);
    assert_eq!(g.hit_flash_ticks, 35.0);
    g.mode = Mode::Victory;
    assert!(!g.player_appearance().1, "victory never freezes a white hull");
    g.respawn();
    assert_eq!((g.invulnerability, g.hit_flash_ticks), (100.0, 0.0));
    g.hit_flash_ticks = 35.0;
    g.reset_run();
    assert_eq!(g.hit_flash_ticks, 0.0);
}
#[test]
fn full_eighteen_stage_campaign_is_winnable_with_regular_joystick_input() {
    let banks: [_; assets::SEGMENT_COUNT as usize] =
        core::array::from_fn(|i| mission_segment(i as u8));
    let mut g = running();
    let mut visited = 0u32;
    let mut scenic_ticks = 0u16;
    for tick in 1..=90_000u32 {
        let section = g.segment_index();
        visited |= 1 << section;
        let segment = Segment::new(&banks[section as usize]).unwrap();
        #[cfg(feature = "host-tools")]
        let model_bytes = enemies::authored::model_bank(section);
        #[cfg(feature = "host-tools")]
        let bank = AssetBank::new(&model_bytes).unwrap();
        #[cfg(not(feature = "host-tools"))]
        let bank = test_bank(section);
        let mut target = Vec3 { x: 0.0, y: 0.0, z: 800.0 };
        if g.boss_started && !g.boss_defeated {
            if let Some(boss) = g.bosses[..g.boss_count()].iter().find(|boss| boss.core > 0) {
                let part = if boss.left > 0 { 0 } else if boss.right > 0 { 1 } else { 2 };
                target = boss.part_position(part, g.boss_divisor());
                target.x = target.x.clamp(-100.0, 100.0);
                target.y = target.y.clamp(-65.0, 65.0);
            }
        } else {
            let mut nearest = 2400.0;
            for actor in &g.actors {
                if actor.kind != 0 && actor.hp != 255 && actor.pos.z > 300.0 && actor.pos.z < nearest
                {
                    target = actor_center(*actor, &bank);
                    nearest = actor.pos.z;
                }
            }
            // Recover shields before resuming a flank attack. Wide formations
            // can keep an attack target present while a reward passes behind us.
            if nearest == 2400.0 || g.shield < 100 {
                for pickup in &g.pickups {
                    if pickup.kind == 1 && pickup.pos.z > 200.0 {
                        target = pickup.pos;
                        break;
                    }
                }
            }
        }
        // The ship carries momentum: steer on where it will stop (about
        // eleven ticks of travel), as a pilot leads with the stick. Eight
        // beats of the current velocity (the old Q8 `vel >> 5`).
        let ahead_x = g.player.x + g.flight.vel[0] * 8.0 * BEAT_SECONDS;
        let ahead_y = g.player.y + g.flight.vel[1] * 8.0 * BEAT_SECONDS;
        let mut bits = FIRE;
        if target.x - ahead_x > 3.0 {
            bits |= RIGHT;
        } else if target.x - ahead_x < -3.0 {
            bits |= LEFT;
        }
        if target.y - ahead_y > 3.0 {
            bits |= UP;
        } else if target.y - ahead_y < -3.0 {
            bits |= DOWN;
        }
        // Defensive double taps use the same input path as the hardware; the
        // pilot dodges toward the target's side and commits to the roll's
        // direction while the hull spins, as the velocity model rewards.
        let dodge = if target.x > g.player.x { RIGHT } else { LEFT };
        match tick % 50 {
            49 | 1 => bits &= !(LEFT | RIGHT),
            0 | 2 => bits = (bits & !(LEFT | RIGHT)) | dodge,
            _ => {}
        }
        if g.roll_ticks > 0.0 {
            bits = (bits & !(LEFT | RIGHT)) | if g.roll_direction < 0 { LEFT } else { RIGHT };
        }
        if g.boss_started && matches!(tick % 200, 0 | 2) {
            bits &= !FIRE;
        }
        sample(&mut g, bits, tick * 20);
        g.tick(&segment, &bank);
        if g.mode == Mode::Transition {
            scenic_ticks += 1;
        }
        while g.pop_audio().is_some() {}
        assert_ne!(
            g.mode,
            Mode::GameOver,
            "pilot lost all lives in section {} at {}",
            g.segment_index(),
            g.hud().distance
        );
        if g.mode == Mode::Victory {
            assert_eq!(visited, (1 << assets::SEGMENT_COUNT) - 1);
            assert!(
                tick >= MISSION_TICKS as u32
                    + (assets::SEGMENT_COUNT as u32 - 1) * TRANSITION_TICKS as u32
            );
            assert!(scenic_ticks >= (assets::SEGMENT_COUNT as u16 - 1) * TRANSITION_TICKS as u16);
            assert!(g.score >= units(5000));
            return;
        }
    }
    panic!(
        "mission did not finish: {:?}, section {} at {}, boss {}/{}/{}, lives {}",
        g.mode,
        g.segment_index(),
        g.hud().distance,
        g.bosses[0].left,
        g.bosses[0].right,
        g.bosses[0].core,
        g.lives
    );
}
#[test]
fn level_rosters_have_distinct_movement_and_attack_tactics() {
    let player = Vec3 {
        x: 90.0,
        y: 30.0,
        z: PLAYER_Z,
    };
    let mut poses = [[[Vec3::default(); 4]; 3]; 4];
    let mut attacks = [[0u16; 3]; 4];
    for level in 0..4 {
        for kind in 1..=test_bank([0, 2, 6, 11][level as usize]).enemy_count() {
            let mut actor = enemy(kind, -90, 0, 1800);
            for age in 1..=180 {
                actor.age = age as f32;
                attacks[level as usize][kind as usize - 1] +=
                    enemies::step(level, &mut actor, &player, 0) as u16;
                if let Some(sample) = [16, 64, 112, 152].iter().position(|&v| v == age) {
                    poses[level as usize][kind as usize - 1][sample] = actor.pos;
                }
            }
        }
    }
    assert_ne!(poses[0][0][0].x, -90.0, "patrol weaves");
    assert_eq!(poses[0][1][0].x, -58.0, "diver pursues to its lane edge");
    assert_eq!(poses[0][2][2].x, -90.0, "ground gun holds its lane");
    assert!(poses[1][0][1].x > 0.0, "skimmer crosses the canyon");
    assert!(
        poses[1][1][0].y > 0.0 && poses[1][1][1].y < 0.0,
        "swooper changes altitude"
    );
    assert_eq!(attacks[1][2], 2, "wall battery fires a paired burst");
    assert_eq!(poses[2][0][0].z, 1800.0 - 16.0 * 6.0, "gunship approaches slowly");
    assert_eq!(
        poses[2][1][2].z, poses[2][1][3].z,
        "lance holds before rushing"
    );
    assert_eq!(attacks[2][1], 2, "lance fires twice during its hold");
    assert_eq!(attacks[2][2], 2, "bunker requests a fan attack");
    assert!(
        poses[3][0].iter().all(|p| (-122.0..=-58.0).contains(&p.x)),
        "guard holds the flank"
    );
    assert_eq!(poses[3][1][0].x, -58.0, "rammer tracks to its lane edge");
    for profile in [0, 3] {
        assert!(
            poses[profile][1].iter().all(|p| (-122.0..=-58.0).contains(&p.x)),
            "pursuit remains inside the authored side lane"
        );
    }
    assert_eq!(
        poses[3][1][2].x, poses[3][1][3].x,
        "rammer commits near the player"
    );
    assert_eq!(attacks[3][1], 0, "rammer has no gun");
}

#[test]
fn every_level_enemy_uses_banked_health_rewards_and_missile_guidance() {
    let mut exercised = 0;
    for level in 0..assets::SEGMENT_COUNT {
        let bank = test_bank(level);
        for kind in 1..=bank.enemy_count() {
            exercised += 1;
            let mut g = running();
            set_rail(&mut g, level as f32 * SECTION_TICKS);
            let spawn = Spawn {
                kind,
                x: 85,
                y: 25,
                ..Spawn::default()
            };
            g.spawn_actor(spawn, 0.0, &bank);
            assert_eq!(g.actors[0].hp, bank.enemy(kind).hp);
            let center = actor_center(g.actors[0], &bank);
            for _ in 0..bank.enemy(kind).hp {
                g.shots[0] = Shot {
                    pos: Vec3 {
                        z: center.z - 48.0,
                        ..center
                    },
                    damage: 1,
                    kind: 1,
                    ..Shot::EMPTY
                };
                g.update_shots(&bank);
            }
            assert_eq!(g.actors[0].kind, 0, "laser kill level {level} kind {kind}");
            assert_eq!(g.score, bank.enemy(kind).score);
            assert_eq!(g.bomb_kills, 1);

            g.spawn_actor(spawn, 0.0, &bank);
            g.player.x = -100.0;
            g.player.y = -65.0;
            let initial_hp = g.actors[0].hp;
            g.fire_player(255);
            for _ in 0..100 {
                g.update_actors(&bank);
                g.update_shots(&bank);
                if g.actors[0].kind == 0 || g.actors[0].hp < initial_hp {
                    break;
                }
            }
            assert!(
                g.actors[0].kind == 0 || g.actors[0].hp < initial_hp,
                "missile failed level {level} kind {kind}"
            );

            g.actors = [Actor::EMPTY; ACTORS];
            g.spawn_actor(spawn, 0.0, &bank);
            g.bomb(&bank);
            assert_eq!(g.actors[0].kind, 0, "bomb kill level {level} kind {kind}");
        }
    }
    assert_eq!(exercised, 49);
}

#[test]
fn lance_guidance_uses_hold_and_rush_speed_and_fans_keep_one_audio_cue() {
    let bank = test_bank(6);
    let mut g = running();
    set_rail(&mut g, 6.0 * SECTION_TICKS);
    g.actors[0] = enemy(2, 50, 0, 904);
    g.actors[0].age = 112.0;
    g.update_actors(&bank);
    assert_eq!(g.missile_target(g.player, &mut 0, &bank).unwrap().1, 32.0);
    g.actors[0].age = 152.0;
    g.update_actors(&bank);
    assert_eq!(g.missile_target(g.player, &mut 0, &bank).unwrap().1, 46.0);
    g.enemy_attack(Vec3 { x: 0.0, y: 0.0, z: 900.0 }, 2);
    let mut velocities = [0.0f32; 3];
    for (at, shot) in g.shots.iter().filter(|s| s.kind == 2).enumerate() {
        velocities[at] = shot.dx;
    }
    velocities.sort_by(f32::total_cmp);
    for (actual, expected) in velocities.into_iter().zip([-2.0, 0.0, 2.0]) {
        crate::assert_near!(actual, expected, 1e-4);
    }
    assert_eq!(g.pop_audio().unwrap().effect, Effect::EnemyFire);
    assert!(g.pop_audio().is_none());
}

#[test]
fn a_defeated_carrier_does_not_spawn_remaining_escorts() {
    let mut bytes = empty_segment(11);
    bytes[7] = 1;
    bytes[18] = assets::FIGHTER;
    let segment = Segment::new(&bytes).unwrap();
    let mut g = running();
    set_rail(&mut g, 11.0 * SECTION_TICKS);
    g.boss_defeated = true;
    g.tick(&segment, &test_bank(11));
    assert_eq!(g.spawn_cursor, 1);
    assert!(g.actors.iter().all(|a| a.kind == 0));
}

fn model_bank_for_tests() -> [u8; assets::COMMON_SIZE] {
    let mut data = test_bank_bytes(0);
    let mut cursor = assets::MODEL_DATA_OFFSET;
    for id in 0..assets::MODEL_COUNT as usize {
        let directory = 16 + id * 8;
        data[directory..directory + 2].copy_from_slice(&(cursor as u16).to_le_bytes());
        data[directory + 2] = 3;
        data[directory + 3] = if id == 4 { 17 } else { 12 };
        for vertex in [[-20.0f32, -10.0, -5.0], [20.0, -10.0, 5.0], [0.0, 20.0, 0.0]] {
            for axis in vertex {
                data[cursor..cursor + 4].copy_from_slice(&axis.to_le_bytes());
                cursor += 4;
            }
        }
        data[directory + 4..directory + 6].copy_from_slice(&(cursor as u16).to_le_bytes());
        for _ in 0..data[directory + 3] {
            data[cursor..cursor + 4].copy_from_slice(&[0, 2, 1, 15]);
            cursor += 4;
        }
    }
    data
}
#[test]
fn white_hit_flash_preserves_ship_and_exhaust_geometry_without_recoloring_the_scene() {
    struct Capture {
        faces: [([Vec3; 3], u8); 256],
        count: usize,
    }
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, _flags: u8) {
            self.faces[self.count] = ([a, b, c], color);
            self.count += 1;
        }
    }
    fn capture(game: &Game, bank: &AssetBank<'_>, segment: &Segment<'_>) -> Capture {
        let mut result = Capture {
            faces: [([Vec3::default(); 3], 0); 256],
            count: 0,
        };
        game.render(&mut result, bank, segment);
        result
    }
    let data = model_bank_for_tests();
    let bank = AssetBank::new(&data).unwrap();
    let bytes = empty_segment(0);
    let segment = Segment::new(&bytes).unwrap();
    let mut g = running();
    g.ticks = 2.0; // This was a hidden phase under the old immunity blink.
    let normal = capture(&g, &bank, &segment);
    let hull_faces = bank.face_count(assets::PLAYER) as usize;
    g.invulnerability = 35.0;
    for timer in 0..=35 {
        g.hit_flash_ticks = timer as f32;
        let actual = capture(&g, &bank, &segment);
        let white = timer != 0 && ((35 - timer) / 10) % 2 == 0;
        assert_eq!(
            actual.count, normal.count,
            "flash timer {timer} hid geometry"
        );
        for face in 0..hull_faces {
            assert_eq!(actual.faces[face].0, normal.faces[face].0);
            assert_eq!(
                actual.faces[face].1,
                if white { 1 } else { normal.faces[face].1 }
            );
        }
        assert_eq!(
            actual.faces[hull_faces..actual.count],
            normal.faces[hull_faces..normal.count],
            "flash timer {timer} changed exhaust or terrain"
        );
    }
    g.hit_flash_ticks = 0.0;
    for protection in [50.0, 35.0, 1.0, 100.0] {
        g.invulnerability = protection;
        let actual = capture(&g, &bank, &segment);
        assert_eq!(actual.faces[..actual.count], normal.faces[..normal.count]);
    }
    g.hit_flash_ticks = 35.0;
    g.mode = Mode::Victory;
    let victory = capture(&g, &bank, &segment);
    assert_eq!(victory.faces[..hull_faces], normal.faces[..hull_faces]);
    for mode in [Mode::Respawning, Mode::GameOver] {
        g.mode = mode;
        let dead = capture(&g, &bank, &segment);
        assert_eq!(
            dead.count,
            normal.count - hull_faces - 4,
            "destroyed ships retain the existing death sequence"
        );
    }
}
#[test]
fn fully_occupied_scene_keeps_critical_geometry_inside_command_budget() {
    struct CountScenery {
        total: usize,
        cloud_faces: usize,
    }
    impl GeometrySink for CountScenery {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, _: u8, _: u8) {
            self.total += 1;
            if a.z > 2400.0 && b.z > 2400.0 && c.z > 2400.0 {
                self.cloud_faces += 1;
            }
        }
    }
    let data = model_bank_for_tests();
    let bank = AssetBank::new(&data).unwrap();
    let mut g = running();
    g.boss_started = true;
    g.bosses[0].pos.z = 680.0;
    for a in &mut g.actors {
        *a = Actor {
            pos: Vec3 { x: 0.0, y: 0.0, z: 100.0 },
            kind: assets::TURRET,
            hp: 6,
            ..Actor::EMPTY
        };
    }
    for s in &mut g.shots {
        *s = Shot {
            pos: Vec3 { x: 0.0, y: 0.0, z: 300.0 },
            kind: 2,
            damage: 12,
            ..Shot::EMPTY
        };
    }
    for p in &mut g.pickups {
        *p = Pickup {
            pos: Vec3 { x: 0.0, y: 0.0, z: 400.0 },
            kind: 1,
        };
    }
    for e in &mut g.explosions {
        *e = Explosion {
            pos: Vec3 { x: 0.0, y: 0.0, z: 500.0 },
            ticks: 9.0,
            color: 7,
        };
    }
    let mut renderer = crate::render::Renderer::new();
    for theme in 0..4 {
        let mut scene = empty_segment(theme);
        scene[5] = theme;
        let segment = Segment::new(&scene).unwrap();
        for phase in 0..64 {
            set_rail(&mut g, ((theme as u32 * SECTION_TICKS as u32 + 63) & !63) + phase);
            let mut scenery = CountScenery {
                total: 0,
                cloud_faces: 0,
            };
            g.render(&mut scenery, &bank, &segment);
            assert_eq!(
                scenery.cloud_faces, 9,
                "busy scenes retain every cloud facet"
            );
            assert!(scenery.total <= 174 + crate::render::SCENERY_CAPACITY);
            renderer.begin(g.sky_color());
            g.render(&mut renderer, &bank, &segment);
            renderer.finish();
            assert_eq!(renderer.dropped, 0, "terrain phase {phase}");
            assert!(renderer.triangle_count > 100);
            assert!(renderer.triangle_count <= 256);
        }
    }
}
#[cfg(feature = "host-tools")]
#[test]
fn real_enemy_rosters_fit_saturated_and_near_scenes_with_identical_staged_pixels() {
    use crate::render::{Renderer, BAND_PIXELS};
    for level in 0..assets::SEGMENT_COUNT {
        let models = enemies::authored::model_bank(level);
        let bank = AssetBank::new(&models).unwrap();
        let bytes = mission_segment(level);
        let segment = Segment::new(&bytes).unwrap();
        for &(x, y) in &[(0, 0), (-100, -65), (100, 65), (-100, 65), (100, -65)] {
            for (near, moving) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut g = running();
                set_rail(&mut g, level as f32 * SECTION_TICKS + 60.0);
                g.player.x = x as f32;
                g.player.y = y as f32;
                g.boss_started = g.stage_info.boss_kind != 0;
                g.bosses[0].pos.z = if near { 100.0 } else { 680.0 };
                for (i, actor) in g.actors.iter_mut().enumerate() {
                    let kind = 1 + i as u8 % bank.enemy_count();
                    *actor = enemy(
                        kind,
                        (i as i16 % 3 - 1) * 50,
                        20,
                        if near { 80 } else { 700 + i as i16 * 20 },
                    );
                    actor.hp = bank.enemy(kind).hp;
                    if moving {
                        let depth = actor.pos.z;
                        actor.pos.z = 1800.0;
                        // Include extrema, the sentry's feint, and pursuit
                        // commitment before stressing the near-plane pass.
                        let age = [16, 32, 48, 80, 96, 112, 128, 192, 255, 256, 124, 92][i];
                        for tick in 1..=age {
                            actor.age = tick as f32;
                            enemies::step(level, actor, &g.player, i as u8);
                        }
                        actor.pos.z = depth;
                    }
                }
                for (i, shot) in g.shots.iter_mut().enumerate() {
                    *shot = Shot {
                        pos: Vec3 {
                            x: ((i as i16 % 3 - 1) * 40) as f32,
                            y: 0.0,
                            z: if near { 40.0 } else { 300.0 },
                        },
                        kind: 2,
                        damage: 12,
                        ..Shot::EMPTY
                    };
                }
                for pickup in &mut g.pickups {
                    *pickup = Pickup {
                        pos: Vec3 {
                            x: 60.0,
                            y: 0.0,
                            z: 300.0,
                        },
                        kind: 1,
                    };
                }
                for explosion in &mut g.explosions {
                    *explosion = Explosion {
                        pos: Vec3 {
                            x: -60.0,
                            y: 20.0,
                            z: 300.0,
                        },
                        ticks: 10.0,
                        color: 7,
                    };
                }
                let mut direct = Renderer::new();
                let mut staged = Renderer::new();
                direct.begin(g.sky_color());
                g.render(&mut direct, &bank, &segment);
                direct.finish();
                staged.begin(g.sky_color());
                let raw_count = {
                    let mut stage = staged.scenery_stage();
                    g.stage_scenery(&mut stage, &segment);
                    stage.count()
                };
                let [dx, dy] = g.sky_parallax();
                let prefix = staged.project_scenery(raw_count, dx, dy);
                g.render_foreground(&mut staged, &bank, 174.min(256 - prefix));
                staged.scenery_last(prefix);
                staged.finish();
                assert_eq!(
                    (direct.dropped, staged.dropped),
                    (0, 0),
                    "level {level}, near {near}, moving {moving}"
                );
                assert_eq!(direct.triangle_count, staged.triangle_count);
                for band in 0..25 {
                    let mut a = [0; BAND_PIXELS];
                    let mut b = [0; BAND_PIXELS];
                    direct.render_band(band, &mut a);
                    staged.render_band(band, &mut b);
                    assert_eq!(
                            a, b,
                            "level {level}, near {near}, moving {moving}, player ({x},{y}), band {band}"
                        );
                }
            }
        }
    }
}

#[test]
fn saturated_bridge_weapons_preserve_foreground_and_match_staged_rendering() {
    use crate::render::{Renderer, BAND_PIXELS};

    let data = model_bank_for_tests();
    let bank = AssetBank::new(&data).unwrap();
    let hull_faces = bank.face_count(assets::PLAYER) as u16 + 2; // Ship and exhaust.
    let essential_faces = hull_faces + SHOTS as u16 * 2 + 6 * 2;
    let mut direct = Renderer::new();
    let mut staged = Renderer::new();
    let mut isolated_ship = Renderer::new();
    for section in 0..assets::SEGMENT_COUNT - 1 {
        let bytes = empty_segment(section);
        let segment = Segment::new(&bytes).unwrap();
        for x in [-100, 100] {
            for y in [-65, 65] {
                let mut game = running();
                game.mode = Mode::Transition;
                set_rail(&mut game, (section as f32 + 1.0) * SECTION_TICKS);
                game.player.x = x as f32;
                game.player.y = y as f32;
                for (index, shot) in game.shots.iter_mut().enumerate() {
                    *shot = Shot {
                        pos: Vec3 {
                            x: ((index as i16 % 7 - 3) * 30) as f32,
                            y: ((index as i16 % 5 - 2) * 22) as f32,
                            z: (198 + index as i16 * 83) as f32,
                        },
                        kind: if index & 1 == 0 { 1 } else { 3 },
                        damage: if index & 1 == 0 { 1 } else { 4 },
                        ..Shot::EMPTY
                    };
                }
                for (index, explosion) in game.explosions.iter_mut().enumerate() {
                    *explosion = Explosion {
                        pos: Vec3 {
                            x: ((index as i16 - 3) * 36) as f32,
                            y: ((index as i16 % 3 - 1) * 35) as f32,
                            z: (400 + index as i16 * 150) as f32,
                        },
                        ticks: 1.0 + index as f32 * 3.0,
                        color: 7,
                    };
                }
                for elapsed in 0..TRANSITION_TICKS as u16 {
                    game.transition_ticks = f32::from(elapsed);
                    game.ticks = f32::from(elapsed);
                    game.roll_ticks = 1.0 + f32::from(elapsed % 25);
                    game.roll_direction = if elapsed & 1 == 0 { -1 } else { 1 };
                    direct.begin(game.sky_color());
                    game.render(&mut direct, &bank, &segment);
                    direct.finish();

                    staged.begin(game.sky_color());
                    let raw_count = {
                        let mut stage = staged.scenery_stage();
                        game.stage_scenery(&mut stage, &segment);
                        stage.count()
                    };
                    let [dx, dy] = game.sky_parallax();
                    let prefix = staged.project_scenery(raw_count, dx, dy);
                    let foreground_limit = 174.min(256 - prefix);
                    assert!(foreground_limit >= essential_faces);
                    game.render_foreground(&mut staged, &bank, foreground_limit);
                    staged.scenery_last(prefix);
                    staged.finish();
                    assert_eq!(
                        (direct.dropped, staged.dropped),
                        (0, 0),
                        "bridge {section}, tick {elapsed}, player ({x},{y})"
                    );
                    assert_eq!(direct.triangle_count, staged.triangle_count);

                    if matches!(elapsed, 0 | 199 | 399) {
                        isolated_ship.begin(0);
                        game.render_foreground(&mut isolated_ship, &bank, hull_faces);
                        isolated_ship.finish();
                        let mut visible_ship_pixels = 0;
                        let mut ship_pixels = 0;
                        for band in 0..25 {
                            let mut expected = [0; BAND_PIXELS];
                            let mut actual = [0; BAND_PIXELS];
                            let mut ship = [0; BAND_PIXELS];
                            direct.render_band(band, &mut expected);
                            staged.render_band(band, &mut actual);
                            isolated_ship.render_band(band, &mut ship);
                            assert_eq!(
                                actual, expected,
                                "bridge {section}, tick {elapsed}, player ({x},{y}), band {band}"
                            );
                            for (&hull, &scene) in ship.iter().zip(&actual) {
                                if hull != 0 {
                                    ship_pixels += 1;
                                    visible_ship_pixels += usize::from(scene == hull);
                                }
                            }
                        }
                        assert!(ship_pixels > 0, "the rolled ship left the viewport");
                        // Other foreground can overlap a rolled hull at camera extremes;
                        // saturation must not remove all essential foreground.
                        assert!(visible_ship_pixels > 0,
                                "bridge {section}, tick {elapsed}, player ({x},{y}): only {visible_ship_pixels}/{ship_pixels} ship pixels visible");
                    }
                }
            }
        }
    }
}
include!("terrain_visibility_tests.rs");

#[test]
fn missile_ready_is_once_per_recharge_and_pause_consumes_crossings_silently() {
    let mut g=running(); g.controls=Controls::NEW;
    for ms in [0,1000,1999,2000,2200,3000] {g.sample_input(InputSample{bits:0,pressed:0,ms});}
    assert_eq!(g.pop_audio().unwrap().effect,Effect::MissileReady);
    assert!(g.pop_audio().is_none());
    g.sample_input(InputSample{bits:FIRE,pressed:FIRE,ms:3100});
    g.sample_input(InputSample{bits:0,pressed:0,ms:3200});
    g.sample_input(InputSample{bits:0,pressed:0,ms:5200});
    assert_eq!(g.pop_audio().unwrap().effect,Effect::MissileReady);
    g.controls=Controls::NEW;
    g.sample_paused_input(0,2000);
    g.sample_input(InputSample{bits:0,pressed:0,ms:2100});
    assert!(g.pop_audio().is_none());
}
#[test]
fn low_shield_is_an_edge_rearms_with_healing_and_never_masks_death() {
    let mut g=running();g.shield=30;
    g.damage_player(5);assert_eq!(g.pop_audio().unwrap().effect,Effect::LowShield);
    g.invulnerability=0.0;g.damage_player(1);assert_eq!(g.pop_audio().unwrap().effect,Effect::PlayerHit);
    g.shield=50;g.invulnerability=0.0;g.damage_player(30);
    assert_eq!(g.pop_audio().unwrap().effect,Effect::LowShield);
    g.invulnerability=0.0;g.damage_player(100);
    assert_eq!(g.pop_audio().unwrap().effect,Effect::PlayerDeath);assert!(g.pop_audio().is_none());
}
#[test]
fn bomb_event_survives_every_enemy_kill_in_its_burst() {
    let mut g=running();let bank=test_bank(0);
    for i in 0..ACTORS {g.actors[i]=enemy(assets::FIGHTER,0,0,500);g.actors[i].hp=1;}
    g.bomb(&bank);
    let mut events=std::vec::Vec::new();while let Some(event)=g.pop_audio(){events.push(event.effect);}
    assert!(events.contains(&Effect::Bomb));assert!(events.contains(&Effect::EnemyExplosion));
    assert!(!events.contains(&Effect::PlayerDeath));
}

#[test]
fn laser_and_missile_contacts_emit_one_principal_impact_or_destruction_cue() {
    let bank = test_bank(0);
    for shot_kind in [1, 3] {
        for (hp, kind, expected_hp) in [(1, assets::FIGHTER, 0),
                                        (6, assets::FIGHTER, 2),
                                        (40, assets::FIGHTER, 36),
                                        (255, assets::ROCK, 255)] {
            let mut g = running();
            g.actors[0] = enemy(kind, -80, if kind == assets::ROCK { -20 } else { 0 }, 520);
            g.actors[0].hp = hp;
            g.shots[0] = Shot { pos: Vec3 { x: -80.0, y: 0.0, z: 480.0 },
                               kind: shot_kind, damage: 4, ..Shot::EMPTY };
            g.update_shots(&bank);
            assert_eq!(g.actors[0].hp, expected_hp, "kind {shot_kind}, hp {hp}");
            assert_eq!(g.shots[0].kind, 0);
            let event = g.pop_audio().expect("contact must emit feedback");
            assert_eq!(event.effect, if hp == 1 { Effect::EnemyExplosion }
                       else if shot_kind == 3 { Effect::MissileImpact } else { Effect::EnemyHit });
            assert_eq!(event.pan, -100);
            assert!(g.pop_audio().is_none(), "contact must not double its feedback");
        }
    }
}

#[test]
fn player_damage_emits_one_cue_and_protected_contacts_remain_silent() {
    for (shield, damage, expected) in [(100, 10, Effect::PlayerHit),
                                       (30, 5, Effect::LowShield),
                                       (25, 1, Effect::PlayerHit),
                                       (30, 30, Effect::PlayerDeath)] {
        let mut g = running();
        g.shield = shield;
        g.invulnerability = 0.0;
        g.damage_player(damage);
        assert_eq!(g.pop_audio().unwrap().effect, expected);
        assert!(g.pop_audio().is_none());
        // The same contact while invulnerable must not create another sound.
        g.damage_player(1);
        assert!(g.pop_audio().is_none());
    }
    let mut g = running();
    g.mode = Mode::Attract;
    g.damage_player(10);
    assert!(g.pop_audio().is_none());
}

#[test]
fn crowded_game_queue_preserves_player_damage_and_bomb_feedback() {
    let mut g = running();
    for (effect, x) in [(Effect::Fire, -100), (Effect::Fire, 100),
                         (Effect::EnemyFire, -100), (Effect::EnemyFire, 100),
                         (Effect::Footstep, 0), (Effect::BirdCall, 0),
                         (Effect::Transport, 0), (Effect::Meteor, 0)] {
        g.sound(effect, x);
    }
    g.bomb(&test_bank(0));
    g.invulnerability = 0.0;
    g.damage_player(5);
    let mut effects = Vec::new();
    while let Some(event) = g.pop_audio() { effects.push(event.effect); }
    assert!(effects.contains(&Effect::Bomb));
    assert!(effects.contains(&Effect::PlayerHit));
}

#[test]
fn weapon_onsets_follow_the_ship_with_a_narrow_screen_center() {
    let mut g = running();
    for charge in [0, 255] {
        for (x, pan) in [(-80, -100), (-10, -100), (-9, 0), (0, 0),
                         (9, 0), (10, 100), (80, 100)] {
            g.player.x = x as f32;
            g.fire_player(charge);
            assert_eq!(g.pop_audio(), Some(AudioEvent {
                effect: if charge == 255 { Effect::MissileLaunch } else { Effect::Fire },
                pan,
            }));
            assert!(g.pop_audio().is_none());
        }
    }
    // A queued onset keeps its position when the ship crosses the screen.
    g.player.x = -80.0;
    g.fire_player(0);
    g.player.x = 80.0;
    g.fire_player(0);
    assert_eq!(g.pop_audio().unwrap().pan, -100);
    assert_eq!(g.pop_audio().unwrap().pan, 100);
}

#[test]
fn enemy_fire_and_impacts_use_depth_as_well_as_world_x() {
    let bank = test_bank(0);
    // X=20 is exactly four screen pixels from center at Z=400.
    for (x, z, pan) in [(-21, 400, -100), (-20, 400, 0), (20, 400, 0),
                        (21, 400, 100), (20, 380, 100), (-20, 380, -100)] {
        let mut g = running();
        g.enemy_shot(Vec3::new(f32::from(x), 0.0, f32::from(z)));
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::EnemyFire, pan }));
        g.shots = [Shot::EMPTY; SHOTS];
        g.actors[0] = enemy(assets::FIGHTER, x, 0, z);
        g.actors[0].hp = 6;
        g.shots[0] = Shot {
            pos: Vec3::new(f32::from(x), 0.0, f32::from(z - 40)),
            kind: 1,
            damage: 4,
            ..Shot::EMPTY
        };
        g.update_shots(&bank);
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::EnemyHit, pan }));
        assert!(g.pop_audio().is_none());
    }
}

#[test]
fn player_roll_damage_and_pickup_follow_their_source() {
    for side in [-1, 1] {
        let pan = (side * 100) as i8;
        let mut g = running();
        g.player.x = (side * 80) as f32;
        g.controls.roll_pending = side as i8;
        g.update_player_controls(&test_bank(0));
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::Roll, pan }));
        g.damage_player(10);
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::PlayerHit, pan }));
        g.invulnerability = 0.0;
        g.shield = 30;
        g.damage_player(5);
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::LowShield, pan }));
        g.pickups[0] = Pickup {
            pos: Vec3 { x: g.player.x, y: g.player.y, z: PLAYER_Z + SPEED },
            kind: 1,
        };
        g.update_pickups();
        assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::Pickup, pan }));
        assert!(g.pop_audio().is_none());
    }
}

#[test]
fn bomb_destruction_keeps_each_screen_side_while_bomb_stays_global() {
    let mut g = running();
    g.player.x = 80.0;
    for (i, x) in [-80, 80].into_iter().enumerate() {
        g.actors[i] = enemy(assets::FIGHTER, x, 0, 500);
        g.actors[i].hp = 1;
    }
    g.bomb(&test_bank(0));
    assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::Bomb, pan: 0 }));
    assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::EnemyExplosion, pan: -100 }));
    assert_eq!(g.pop_audio(), Some(AudioEvent { effect: Effect::EnemyExplosion, pan: 100 }));
    assert!(g.pop_audio().is_none());
}

fn player_raster_fixture(
    game: &Game,
    bank: &AssetBank<'_>,
) -> (crate::render::Renderer, [u8; 160 * 200]) {
    struct PlayerOnly(crate::render::Renderer);
    impl GeometrySink for PlayerOnly {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, _: u8, flags: u8) {
            if flags & crate::PLAYER_GEOMETRY != 0 {
                self.0.triangle(a, b, c, 1, flags);
            }
        }
    }
    let mut scene = crate::render::Renderer::new();
    game.render_foreground(&mut scene, bank, 174);
    scene.finish();
    let mut isolated = PlayerOnly(crate::render::Renderer::new());
    game.render_foreground(&mut isolated, bank, 174);
    isolated.0.finish();
    let mut pixels = [0; 160 * 200];
    for band in 0..25 {
        let mut row = [0; 1280];
        isolated.0.render_band(band, &mut row);
        pixels[band as usize * 1280..(band as usize + 1) * 1280].copy_from_slice(&row);
    }
    (scene, pixels)
}

#[test]
fn reticle_probe_matches_player_raster_through_flight_attitudes() {
    let bank = test_bank(0);
    let mut game = Game::preview_at_for_test(0);
    game.stage_ticks = 200.0;
    let mut hits = 0;
    let mut misses = 0;
    for y in [-65.0f32, 0.0, 65.0] {
        for bank_angle in [-flight::BANK_MAX, 0.0, flight::BANK_MAX] {
            for roll in [0, 7, 15, 23] {
                game.player.y = y;
                game.player.x = if roll == 7 { -100.0 } else if roll == 23 { 100.0 } else { 0.0 };
                game.flight.bank = bank_angle;
                game.flight.pitch = if y < 0.0 { -flight::PITCH_MAX } else { flight::PITCH_MAX };
                game.roll_ticks = roll as f32;
                for boosted in [false, true] {
                    game.controls.flags &= !BOOST_ACTIVE;
                    if boosted {
                        game.controls.flags |= BOOST_ACTIVE;
                    }
                    game.boost_cycle = if boosted { BOOST_TICKS + BOOST_COOLDOWN_TICKS } else { 0.0 };
                    for phase in [0.0, 4.0] {
                        game.ticks = phase;
                        let (scene, pixels) = player_raster_fixture(&game, &bank);
                        // The real aim and a grid through the hull and both exhausts:
                        // the probe takes the pixel holding the unrounded aim point.
                        let aim = game
                            .reticle_position()
                            .map(|(x, y)| (x.floor() as i16, y.floor() as i16));
                        for py in (0..200).step_by(4) {
                            for px in (0..160).step_by(4) {
                                let points = [aim, Some((px, py)), Some((px + 1, py + 1))];
                                let mut probe = crate::render::PlayerPixelProbe::new(points);
                                scene.probe_player_pixels(&mut probe);
                                for (i, point) in points.iter().enumerate() {
                                    let (x, row) = point.unwrap();
                                    let expected = pixels[row as usize * 160 + x as usize] & 15 != 0;
                                    assert_eq!(
                                        probe.covered(i as u8), expected,
                                        "pose {y}/{bank_angle}/{roll}, boost {boosted}, phase {phase}, point {point:?}",
                                    );
                                    if expected { hits += 1; } else { misses += 1; }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(hits > 0 && misses > 0);
}

#[test]
fn reticle_probe_covers_pixels_added_by_afterburner_exhaust() {
    let bank = test_bank(0);
    let mut game = Game::preview_at_for_test(0);
    game.stage_ticks = 200.0;
    for phase in [0.0, 4.0] {
        game.ticks = phase;
        game.controls.flags &= !BOOST_ACTIVE;
        game.boost_cycle = 0.0;
        let (normal_scene, normal_pixels) = player_raster_fixture(&game, &bank);
        game.controls.flags |= BOOST_ACTIVE;
        game.boost_cycle = BOOST_TICKS + BOOST_COOLDOWN_TICKS;
        let (boosted_scene, boosted_pixels) = player_raster_fixture(&game, &bank);

        // Only the boost state changed, so this raster difference isolates the
        // extended plume outside both the normal exhaust and the unchanged hull.
        let added: Vec<_> = normal_pixels.iter().zip(&boosted_pixels).enumerate()
            .filter_map(|(index, (&normal, &boosted))| {
                (normal & 15 == 0 && boosted & 15 != 0)
                    .then_some(((index % 160) as i16, (index / 160) as i16))
            })
            .collect();
        assert!(!added.is_empty(), "phase {phase} must extend the visible plume");
        for points in added.chunks(3) {
            let queries = core::array::from_fn(|slot| points.get(slot).copied());
            let mut normal = crate::render::PlayerPixelProbe::new(queries);
            let mut boosted = crate::render::PlayerPixelProbe::new(queries);
            normal_scene.probe_player_pixels(&mut normal);
            boosted_scene.probe_player_pixels(&mut boosted);
            for slot in 0..points.len() {
                assert!(!normal.covered(slot as u8));
                assert!(boosted.covered(slot as u8), "phase {phase}, point {:?}", points[slot]);
            }
        }
    }
}

#[test]
fn victory_preserves_enabled_soundtrack_mode_and_returns_with_galactic_dash() {
    use crate::digital::Track;

    let bytes = empty_segment(assets::SEGMENT_COUNT - 1);
    let segment = Segment::new(&bytes).unwrap();
    let bank = test_bank(assets::SEGMENT_COUNT - 1);
    let mut game = Game::new();
    game.toggle_menu_music();
    game.reset_run();
    set_rail(&mut game, MISSION_TICKS - 1);
    game.boss_started = true;
    game.boss_defeated = true;
    game.bosses[0].left = 0;
    game.bosses[0].right = 0;
    game.bosses[0].core = 0;
    game.tick(&segment, &bank);

    assert_eq!(game.mode, Mode::Victory);
    assert!(game.menu_soundtrack);
    assert!(!game.menu_soundtrack_enabled(), "results keep their own music");
    assert_eq!(game.menu_music_track, Track::GalacticDash as u8);
    game.reset_scene(Mode::Title, 0, 0.0);
    assert!(game.menu_soundtrack_enabled());
    assert_eq!(game.menu_music_override(), Track::GalacticDash as u8);
    assert_eq!(game.hud().menu_music, MenuMusicStatus::Soundtrack);
}
