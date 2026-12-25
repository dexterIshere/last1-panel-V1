//! Screen ICC profiles carrying our color curves.
//!
//! Neither KWin nor Hyprland do per-screen brightness, contrast and gamma, but
//! both apply the calibration curve (VCGT tag) of the ICC profile picked for a
//! screen. The profile describes a plain sRGB screen (no gamut correction) and
//! only carries our curves. Same trick calibration tools use (DisplayCAL),
//! minus the probe.

use crate::color::curve::ColorAdjust;
use crate::error::{CoreError, CoreResult};
use lcms2::{CIExyY, CIExyYTRIPLE, Locale, MLU, Profile, ProfileClassSignature, Tag, TagSignature, ToneCurve};

/// Transfer function in the profile. Matches what the compositor already
/// assumes for an SDR screen, so the profile alone changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// Piecewise sRGB (IEC 61966-2-1).
    Srgb,
    /// Same, for a Hyprland that reads the profile through a table (`table`).
    SrgbTable,
    /// Plain 2.2 power.
    Gamma22,
}

/// Hyprland 0.55 to 0.57.2 turns a profile into a table of 33 points evenly
/// spaced in linear light (buildIcc3DLut, src/helpers/cm/ICC.cpp) and draws
/// straight lines between them. That's far too few in the shadows: whatever the
/// profile says, 25 out of 255 comes out at 15. Our curves come after the
/// table, so they start by taking that back.
mod table {
    const LAST: f64 = 32.0;

    pub fn encode(light: f64) -> f64 {
        if light <= 0.0031308 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
    }

    /// What a value was, from what the table made of it.
    pub fn original(out: f64) -> f64 {
        let point = |i: f64| encode(i / LAST);
        let mut i = 0.0;
        while i < LAST - 1.0 && point(i + 1.0) <= out {
            i += 1.0;
        }
        let along = (out - point(i)) / (point(i + 1.0) - point(i));
        encode(((i + along) / LAST).clamp(0.0, 1.0))
    }
}

/// ICC profile file bytes: an sRGB screen using `transfer`, with our `adjust`
/// curves in the VCGT tag.
pub fn build_profile(description: &str, adjust: &ColorAdjust, transfer: Transfer) -> CoreResult<Vec<u8>> {
    // D65 white and sRGB primaries (Rec. 709)
    let white = CIExyY { x: 0.3127, y: 0.3290, Y: 1.0 };
    let primaries = CIExyYTRIPLE {
        Red: CIExyY { x: 0.64, y: 0.33, Y: 1.0 },
        Green: CIExyY { x: 0.30, y: 0.60, Y: 1.0 },
        Blue: CIExyY { x: 0.15, y: 0.06, Y: 1.0 },
    };

    let trc = match transfer {
        // parametric curve type 4: Y = (aX + b)^g if X >= d, else cX
        Transfer::Srgb | Transfer::SrgbTable => {
            ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045])
        }
        Transfer::Gamma22 => Ok(ToneCurve::new(2.2)),
    }
    .map_err(|error| CoreError::message(format!("lcms2 : {error}")))?;

    let mut profile = Profile::new_rgb(&white, &primaries, &[&trc, &trc, &trc])
        .map_err(|error| CoreError::message(format!("lcms2 : {error}")))?;
    profile.set_device_class(ProfileClassSignature::DisplayClass);

    let mut text = MLU::new(1);
    text.set_text(description, Locale::none());
    profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&text));
    let mut copyright = MLU::new(1);
    copyright.set_text("Last1 Panel (GPL-3.0-or-later)", Locale::none());
    profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright));

    let [red, green, blue] = curves(adjust, transfer);
    let curves = [ToneCurve::new_tabulated(&red), ToneCurve::new_tabulated(&green), ToneCurve::new_tabulated(&blue)];
    if !profile.write_tag(TagSignature::VcgtTag, Tag::VcgtCurves([&curves[0], &curves[1], &curves[2]])) {
        return Err(CoreError::message("lcms2 : VCGT"));
    }
    profile.icc().map_err(|error| CoreError::message(format!("lcms2 : {error}")))
}

/// The curves the profile carries.
fn curves(adjust: &ColorAdjust, transfer: Transfer) -> [Vec<u16>; 3] {
    match transfer {
        Transfer::SrgbTable => adjust.ramps_after(table::original),
        Transfer::Srgb | Transfer::Gamma22 => adjust.ramps(),
    }
}

/// Does this profile carry these curves? Not one made for another Hyprland.
pub fn carries(bytes: &[u8], adjust: &ColorAdjust, transfer: Transfer) -> bool {
    let wanted = curves(adjust, transfer);
    let Ok(Some(written)) = read_vcgt(bytes, wanted[0].len()) else { return false };
    // lcms2 rewrites the table in 16 bits
    wanted.iter().flatten().zip(written.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 16)
}

/// A profile's VCGT curves, `points` 16-bit points each.
pub fn read_vcgt(bytes: &[u8], points: usize) -> CoreResult<Option<[Vec<u16>; 3]>> {
    let profile = Profile::new_icc(bytes).map_err(|error| CoreError::message(format!("lcms2 : {error}")))?;
    let sample = |curve: &lcms2::ToneCurveRef| -> Vec<u16> {
        (0..points)
            .map(|i| {
                let x = i as f32 / (points - 1) as f32;
                (curve.eval(x).clamp(0.0, 1.0) * 65535.0).round() as u16
            })
            .collect()
    };
    Ok(match profile.read_tag(TagSignature::VcgtTag) {
        Tag::VcgtCurves([red, green, blue]) => Some([sample(red), sample(green), sample(blue)]),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::curve::Channel;

    fn close(a: &[u16], b: &[u16], tolerance: u16) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= tolerance)
    }

    #[test]
    fn profile_is_a_display_profile_with_our_curves() {
        let adjust = ColorAdjust {
            red: Channel { brightness: 55.0, contrast: 60.0, gamma: 1.1 },
            green: Channel::default(),
            blue: Channel { brightness: 45.0, contrast: 50.0, gamma: 0.9 },
            ..Default::default()
        };
        let bytes = build_profile("Last1 Panel DP-1", &adjust, Transfer::Gamma22).unwrap();
        assert_eq!(&bytes[36..40], b"acsp", "ICC signature");
        assert_eq!(&bytes[12..16], b"mntr", "display profile");
        assert_eq!(&bytes[16..20], b"RGB ", "RGB space");

        let [red, green, blue] = read_vcgt(&bytes, 256).unwrap().expect("VCGT tag");
        let [want_red, want_green, want_blue] = adjust.ramps();
        // rounding gap only (lcms2 rewrites the table in 16 bits)
        assert!(close(&red, &want_red, 2));
        assert!(close(&green, &want_green, 2));
        assert!(close(&blue, &want_blue, 2));
    }

    /// Hyprland only takes a 3-channel 16-bit VCGT table
    /// ("VCGT formula type is not supported").
    #[test]
    fn vcgt_is_a_16_bit_table() {
        let bytes =
            build_profile("table", &ColorAdjust::all(Channel { gamma: 1.2, ..Default::default() }), Transfer::Srgb)
                .unwrap();
        let u32_at = |offset: usize| u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let u16_at = |offset: usize| u16::from_be_bytes(bytes[offset..offset + 2].try_into().unwrap());
        let count = u32_at(128);
        let entry = (0..count).map(|i| 132 + i * 12).find(|&at| &bytes[at..at + 4] == b"vcgt").expect("vcgt tag");
        let data = u32_at(entry + 4);
        assert_eq!(&bytes[data..data + 4], b"vcgt");
        assert_eq!(u32_at(data + 8), 0, "table type");
        assert_eq!(u16_at(data + 12), 3, "three channels");
        assert_eq!(u16_at(data + 14), 256, "256 points");
        assert_eq!(u16_at(data + 16), 2, "16 bits");
    }

    #[test]
    fn profile_describes_srgb_primaries() {
        let bytes = build_profile("sRGB", &ColorAdjust::default(), Transfer::Srgb).unwrap();
        let profile = Profile::new_icc(&bytes).unwrap();
        match profile.read_tag(TagSignature::RedColorantTag) {
            // sRGB red primary adapted to D50 (values from the reference sRGB profile)
            Tag::CIEXYZ(xyz) => {
                assert!((xyz.X - 0.4361).abs() < 0.002, "{}", xyz.X);
                assert!((xyz.Y - 0.2225).abs() < 0.002, "{}", xyz.Y);
            }
            _ => panic!("no red primary"),
        }
    }

    /// The whole way through Hyprland 0.57.2, with the lcms2 it uses: table of 33
    /// points per channel built by buildIcc3DLut, read like applyIcc3DLut does
    /// (straight lines between points), then the VCGT curve in the graphics card.
    fn shown(profile: &[u8], rgb: [f64; 3]) -> [f64; 3] {
        use lcms2::{Flags, Intent, PixelFormat, Transform};
        let decode = |x: f64| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
        let linear = ToneCurve::new(1.0);
        let white = CIExyY { x: 0.3127, y: 0.3290, Y: 1.0 };
        let primaries = CIExyYTRIPLE {
            Red: CIExyY { x: 0.64, y: 0.33, Y: 1.0 },
            Green: CIExyY { x: 0.30, y: 0.60, Y: 1.0 },
            Blue: CIExyY { x: 0.15, y: 0.06, Y: 1.0 },
        };
        let source = Profile::new_rgb(&white, &primaries, &[&linear, &linear, &linear]).unwrap();
        let screen = Profile::new_icc(profile).unwrap();
        let transform: Transform<[f32; 3], [f32; 3]> = Transform::new_flags(
            &source,
            PixelFormat::RGB_FLT,
            &screen,
            PixelFormat::RGB_FLT,
            Intent::RelativeColorimetric,
            Flags::BLACKPOINT_COMPENSATION | Flags::HIGHRES_PRECALC,
        )
        .unwrap();

        let at = rgb.map(|x| decode(x) * 32.0);
        let mut mixed = [0.0; 3];
        for corner in 0..8 {
            let (mut point, mut weight) = ([0f32; 3], 1.0);
            for axis in 0..3 {
                let low = at[axis].floor().min(31.0);
                let along = at[axis] - low;
                let high = corner >> axis & 1 == 1;
                point[axis] = ((low + f64::from(u8::from(high))) / 32.0) as f32;
                weight *= if high { along } else { 1.0 - along };
            }
            let mut out = [[0f32; 3]];
            transform.transform_pixels(&[point], &mut out);
            for axis in 0..3 {
                mixed[axis] += weight * f64::from(out[0][axis].clamp(0.0, 1.0));
            }
        }

        let curves = read_vcgt(profile, 256).unwrap().unwrap();
        std::array::from_fn(|axis| {
            // the frame has 8 bits per color on its way to the card
            let x = (mixed[axis] * 255.0).round();
            f64::from(curves[axis][x as usize]) / 65535.0
        })
    }

    #[test]
    fn hyprland_shows_the_shadows_as_asked() {
        let settings = [
            ColorAdjust::all(Channel { gamma: 1.2, ..Default::default() }),
            ColorAdjust::all(Channel { contrast: 60.0, ..Default::default() }),
            ColorAdjust {
                red: Channel { brightness: 55.0, ..Default::default() },
                blue: Channel { gamma: 0.9, ..Default::default() },
                ..Default::default()
            },
        ];
        // largest gap with what the settings ask, out of 255
        let gap = |adjust: &ColorAdjust, transfer| {
            let profile = build_profile("Last1 Panel DP-1", adjust, transfer).unwrap();
            let mut worst: f64 = 0.0;
            for rgb in
                [[5, 5, 5], [13, 13, 13], [25, 25, 25], [38, 38, 38], [96, 96, 96], [255, 255, 255], [20, 60, 200]]
            {
                let rgb = rgb.map(|x| f64::from(x) / 255.0);
                let want = [adjust.red.apply(rgb[0]), adjust.green.apply(rgb[1]), adjust.blue.apply(rgb[2])];
                for (want, got) in want.iter().zip(shown(&profile, rgb)) {
                    worst = worst.max((want - got).abs() * 255.0);
                }
            }
            worst
        };
        for adjust in &settings {
            assert!(gap(adjust, Transfer::Srgb) > 8.0, "crushed without it: {}", gap(adjust, Transfer::Srgb));
            assert!(gap(adjust, Transfer::SrgbTable) < 2.0, "{}", gap(adjust, Transfer::SrgbTable));
        }
        // told apart, whatever the date in the file
        let profile = build_profile("DP-1", &settings[0], Transfer::Srgb).unwrap();
        assert!(carries(&profile, &settings[0], Transfer::Srgb));
        assert!(!carries(&profile, &settings[0], Transfer::SrgbTable) && !carries(b"", &settings[0], Transfer::Srgb));
    }

    #[test]
    fn neutral_profile_has_identity_curves() {
        let bytes = build_profile("neutral", &ColorAdjust::default(), Transfer::Srgb).unwrap();
        let [red, ..] = read_vcgt(&bytes, 256).unwrap().unwrap();
        let identity: Vec<u16> = (0..256).map(|i| (i as f64 / 255.0 * 65535.0).round() as u16).collect();
        assert!(close(&red, &identity, 2));
    }
}
