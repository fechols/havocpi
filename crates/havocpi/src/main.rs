//! H.A.V.O.C. for the Raspberry Pi and the desktop: the C64 Ultimate rail shooter's own game code,
//! drawn by a Vulkan graphics card model through a CRT monitor model, with eight emulated SIDs.
mod app;
mod audio;
mod backdrop;
mod draw;
mod input;
mod world;

const USAGE: &str = "H.A.V.O.C.
  havoc [--fullscreen] [--crt monitor|classic|off] [--stage 1..18] [--no-music] [--seconds S]
        [--screenshot FILE.png]

--crt: monitor (the default) is the tube behind its curved glass, in its bezel; classic is the flat
picture with scanlines and glow; off is the card's pixels as they are.

Keys: W/A/S/D or arrows move, Space fires, Shift boosts; P pauses, Y story mode (title), F shows the
frame rate, M the soundtrack player (title; , and . change the song); F1 CRT (monitor, classic, off),
F2 shadow mask, F3 curvature, F11 fullscreen, Esc quits. Gamepad: stick or D-pad, A fires, B/X/RB/RT boost, Start pauses.

Environment: HAVOC_ASSETS (the directory holding music/), HAVOC_CRT=monitor|classic|off
(where --crt is not given), HAVOC_MODE=WxH or native (the display's mode when
fullscreen; a console without a desktop takes 1920x1080), HAVOC_VSYNC=0, HAVOC_MASK=<0..1>.";

fn options() -> Result<Option<app::Options>, String> {
    let mut o = app::Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--fullscreen" => o.fullscreen = true,
            "--no-music" => o.music = false,
            "--crt" => o.crt = Some(app::tier_named(&value("monitor, classic or off")?).ok_or("--crt needs monitor, classic or off")?),
            "--stage" => {
                let stage: u8 = value("a stage, 1..18")?.parse().map_err(|_| "--stage needs a number 1..18".to_string())?;
                if !(1..=havoc::assets::SEGMENT_COUNT).contains(&stage) {
                    return Err("--stage needs a number 1..18".into());
                }
                o.stage = Some(stage - 1);
            }
            "--seconds" => o.seconds = Some(value("a duration")?.parse().map_err(|_| "--seconds needs a number".to_string())?),
            "--screenshot" => o.screenshot = Some(value("a file")?.into()),
            "-h" | "--help" => return Ok(None),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Some(o))
}

fn main() {
    let result = match options() {
        Ok(Some(o)) => app::run(&o).map_err(|e| e.to_string()),
        Ok(None) => {
            println!("{USAGE}");
            Ok(())
        }
        Err(e) => Err(format!("{e}\n\n{USAGE}")),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
