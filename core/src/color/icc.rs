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
    /// Plain 2.2 power.
    Gamma22,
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
        Transfer::Srgb => ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045]),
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

    let [red, green, blue] = adjust.ramps();
    let curves = [ToneCurve::new_tabulated(&red), ToneCurve::new_tabulated(&green), ToneCurve::new_tabulated(&blue)];
    if !profile.write_tag(TagSignature::VcgtTag, Tag::VcgtCurves([&curves[0], &curves[1], &curves[2]])) {
        return Err(CoreError::message("lcms2 : VCGT"));
    }
    profile.icc().map_err(|error| CoreError::message(format!("lcms2 : {error}")))
}

/// A profile's VCGT curves, `points` 16-bit points each (for tests, and to
/// check a profile that's already set).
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

    #[test]
    fn neutral_profile_has_identity_curves() {
        let bytes = build_profile("neutral", &ColorAdjust::default(), Transfer::Srgb).unwrap();
        let [red, ..] = read_vcgt(&bytes, 256).unwrap().unwrap();
        let identity: Vec<u16> = (0..256).map(|i| (i as f64 / 255.0 * 65535.0).round() as u16).collect();
        assert!(close(&red, &identity, 2));
    }
}
