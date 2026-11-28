//! The display mode: what the virtual card scans out and the CRT model times itself to.
use core::fmt;

/// A video mode of the virtual card. The game runs in the 540-line wide-pixel family
/// (`Mode::wide540`), its width fitted to the window; other A2410 modes stay possible through this type
/// (the presenter takes its timing from here, never from constants).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    /// Image-buffer pixels across one scanline and visible scanlines.
    pub width: u16,
    pub height: u16,
    /// How many scan-out pixels one image pixel lasts (2 = the wide C64-style colour pixel).
    pub pixel_aspect: u8,
    /// Overlay-plane pixels across one scanline (the overlays run at the scan clock: 1:1 pixels).
    pub overlay_width: u16,
    /// Scan-out timing: total clocks per line and total lines per frame at `scan_clock_hz`.
    pub total_width: u16,
    pub total_lines: u16,
    pub scan_clock_hz: u32,
    pub interlaced: bool,
}

/// Visible lines of the wide540 family.
pub const WIDE540_LINES: u16 = 540;
/// Image widths of the wide540 family: 4:3 (360, scanned out as 720) up to one buffer row (1024, an
/// aspect of about 3.8:1).
pub const MIN_WIDE540: u16 = 360;
pub const MAX_WIDE540: u16 = 1024;
/// The game's default mode: 4:3, 360 x 540 image pixels scanned out as 720 x 540.
pub const DEFAULT_MODE: Mode = Mode::wide540(MIN_WIDE540);

/// Visible lines of the wide360 family.
pub const WIDE360_LINES: u16 = 360;
/// Widths of the wide360 family, in steps of `WIDE360_STEP`: 4:3 (480) up to 12:5 (864).
pub const MIN_WIDE360: u16 = 480;
pub const MAX_WIDE360: u16 = 864;
pub const WIDE360_STEP: u16 = 8;

impl Mode {
    /// H.A.V.O.C.'s 360-line family: `width` x 360 square pixels (the image and the overlay alike) at
    /// exactly 60 Hz, on a third of 1080p60's raster (375 total lines, 22.5 kHz).
    pub const fn wide360(width: u16) -> Mode {
        assert!(width >= MIN_WIDE360 && width <= MAX_WIDE360, "a wide360 width is 480..=864");
        let total_width = width as u32 + 96;
        Mode { width, height: WIDE360_LINES, pixel_aspect: 1, overlay_width: width, total_width: total_width as u16, total_lines: 375, scan_clock_hz: total_width * 375 * 60, interlaced: false }
    }

    /// The wide360 mode nearest the shape of a `pixel_w` x `pixel_h` window: width 360 w / h rounded to
    /// a `WIDE360_STEP`, clamped to the family.
    pub const fn fit360(pixel_w: u32, pixel_h: u32) -> Mode {
        let h = if pixel_h == 0 { 1 } else { pixel_h as u64 };
        let step = WIDE360_STEP as u64;
        let w = (WIDE360_LINES as u64 * pixel_w as u64 * 2 + h * step) / (2 * h * step) * step;
        let w = if w < MIN_WIDE360 as u64 { MIN_WIDE360 } else if w > MAX_WIDE360 as u64 { MAX_WIDE360 } else { w as u16 };
        Mode::wide360(w)
    }

    /// The old VGA-timed mode, 320 x 480 wide pixels scanned out as 640 x 480 at 60.00 Hz (800 x 525
    /// total, 31.5 kHz). Kept as a card mode: the card's semantic tests and fuzzers are pinned in it.
    pub const VGA_WIDE: Mode = Mode {
        width: 320,
        height: 480,
        pixel_aspect: 2,
        overlay_width: 640,
        total_width: 800,
        total_lines: 525,
        scan_clock_hz: 25_200_000,
        interlaced: false,
    };

    /// H.A.V.O.C.'s mode: the C64's multicolour picture, 160 x 200 wide pixels, inside its border
    /// (`HAVOC_PICTURE`), scanned out as 384 x 272 at 50 Hz on a PAL raster (312 lines, 15.6 kHz).
    pub const HAVOC: Mode = Mode {
        width: 192,
        height: 272,
        pixel_aspect: 2,
        overlay_width: 384,
        total_width: 504,
        total_lines: 312,
        scan_clock_hz: 504 * 312 * 50,
        interlaced: false,
    };
    /// Where the 160 x 200 picture lies in `HAVOC` (image pixels): x, y, width, height.
    pub const HAVOC_PICTURE: (i32, i32, u32, u32) = (16, 36, 160, 200);

    /// The invented 540-line family: `width` x 540 image pixels, each two scan clocks wide, scanned out
    /// as (2 x `width`) x 540 at exactly 60 Hz. The raster is half of 1080p60's (563 total lines, 140
    /// clocks of horizontal blank), so the line rate is a fixed 33.78 kHz whatever the width: the card's
    /// programmable sync stretches the pixel clock, as a multisync monitor expects.
    pub const fn wide540(width: u16) -> Mode {
        assert!(width >= MIN_WIDE540 && width <= MAX_WIDE540, "a wide540 width is 360..=1024");
        let scan = width as u32 * 2;
        let total_width = scan + 140;
        Mode {
            width,
            height: WIDE540_LINES,
            pixel_aspect: 2,
            overlay_width: scan as u16,
            total_width: total_width as u16,
            total_lines: 563,
            scan_clock_hz: total_width * 563 * 60,
            interlaced: false,
        }
    }

    /// The wide540 mode whose scan-out has the aspect of a `pixel_w` x `pixel_h` window: image width
    /// round(270 * w / h), clamped to the family.
    pub const fn fit(pixel_w: u32, pixel_h: u32) -> Mode {
        let h = if pixel_h == 0 { 1 } else { pixel_h as u64 };
        let half = WIDE540_LINES as u64 / 2;
        let w = (half * pixel_w as u64 * 2 + h) / (2 * h);
        let w = if w < MIN_WIDE540 as u64 { MIN_WIDE540 } else if w > MAX_WIDE540 as u64 { MAX_WIDE540 } else { w as u16 };
        Mode::wide540(w)
    }

    /// Scan-out pixels across the visible line.
    pub const fn scan_width(&self) -> u16 { self.width * self.pixel_aspect as u16 }
    /// Horizontal scan rate in Hz.
    pub const fn line_rate_hz(&self) -> u32 { self.scan_clock_hz / self.total_width as u32 }
    /// Refresh (field) rate in millihertz.
    pub const fn refresh_mhz(&self) -> u32 {
        (self.scan_clock_hz as u64 * 1000 / (self.total_width as u64 * self.total_lines as u64)) as u32
    }
    /// Image pixel clock in Hz.
    pub const fn pixel_clock_hz(&self) -> u32 { self.scan_clock_hz / self.pixel_aspect as u32 }
}

/// The mode's name, e.g. `360x540w@60` (`w`: wide pixels).
impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let wide = if self.pixel_aspect > 1 { "w" } else { "" };
        let hz = self.refresh_mhz().div_ceil(1000);
        write!(f, "{}x{}{wide}@{hz}", self.width, self.height)
    }
}

/// The image coordinate space the drawing operations clip to: 1024 x 1024 pixels (the A2410's buffer;
/// a mode shows its top-left `width` x `height`).
pub const VRAM_WIDTH: usize = 1024;
pub const VRAM_HEIGHT: usize = 1024;
/// Palette entries and the overlay colours (overlay index 0 is transparent).
pub const PALETTE_SIZE: usize = 256;
pub const OVERLAY_COLOURS: usize = 3;
/// Pixel value 0 is transparent when transparency is on: palette entry 0 is the key colour of every sprite.
pub const TRANSPARENT: u8 = 0;

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn the_vga_mode_keeps_its_timing() {
        let m = Mode::VGA_WIDE;
        assert_eq!(m.scan_width(), 640);
        assert_eq!(m.line_rate_hz(), 31_500);
        assert_eq!(m.refresh_mhz(), 60_000);
        assert_eq!(m.pixel_clock_hz(), 12_600_000);
        assert_eq!(format!("{m}"), "320x480w@60");
    }

    #[test]
    fn the_wide540_family_is_60_hz_at_one_line_rate() {
        for w in [MIN_WIDE540, 432, 480, 640, 645, MAX_WIDE540] {
            let m = Mode::wide540(w);
            assert_eq!((m.height, m.pixel_aspect, m.scan_width(), m.overlay_width), (540, 2, w * 2, w * 2));
            assert_eq!(m.refresh_mhz(), 60_000, "{m}");
            assert_eq!(m.line_rate_hz(), 33_780, "{m}");
            assert!(m.width as usize <= VRAM_WIDTH && m.height as usize <= VRAM_HEIGHT);
        }
        assert_eq!(format!("{DEFAULT_MODE}"), "360x540w@60");
        assert_eq!(DEFAULT_MODE.scan_width(), 720);
    }

    #[test]
    fn the_fit_follows_the_window_aspect() {
        let fit = |w, h| Mode::fit(w, h).width;
        assert_eq!(fit(1440, 1080), 360, "4:3");
        assert_eq!(fit(1680, 1050), 432, "16:10");
        assert_eq!(fit(1920, 1080), 480, "16:9");
        assert_eq!(fit(2560, 1080), 640);
        assert_eq!(fit(3440, 1440), 645, "1290 x 540 exactly");
        assert_eq!(fit(5120, 1440), 960, "32:9");
        assert_eq!(fit(1600, 1200), 360);
        assert_eq!(fit(1000, 1200), 360, "narrower than 4:3 clamps");
        assert_eq!(fit(9000, 1000), 1024, "one buffer row at most");
        assert_eq!(fit(100, 0), 1024, "a zero-height window does not divide by zero");
    }
}
