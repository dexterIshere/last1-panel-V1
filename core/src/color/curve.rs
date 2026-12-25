//! Screen color curves: brightness, contrast and gamma, like "Adjust desktop
//! color settings" in the NVIDIA control panel.
//!
//! Same values as on Windows (brightness and contrast at 50%, gamma 1.00 by
//! default) and the same curve, so people get their old settings back. The math
//! is the Windows gamma ramp the NVIDIA tools use there (WindowsDisplayAPI's
//! `DisplayGammaRamp`, LGPL-3.0, rewritten here).
//!
//! Contrast stretches or squeezes the curve around the middle (black clipped
//! by 10% max, or raised by 12.5% max), brightness shifts it by a fifth max,
//! then gamma as a power. nvidia-settings' X11 version is way stronger (up to
//! 3x the slope) and crushed shadows: 72% contrast on blue only, a common
//! Windows tweak, turned every dark scene yellow.

use serde::{Deserialize, Serialize};

/// NVIDIA control panel bounds.
pub const PERCENT_MIN: f64 = 0.0;
pub const PERCENT_MAX: f64 = 100.0;
pub const PERCENT_DEFAULT: f64 = 50.0;
pub const GAMMA_MIN: f64 = 0.30;
pub const GAMMA_MAX: f64 = 2.80;
pub const GAMMA_DEFAULT: f64 = 1.0;

/// Points per curve written to the profile (the ICC VCGT tag, lcms2 writes
/// 256 points anyway).
pub const RAMP_SIZE: usize = 256;

/// Settings for one channel (or all three at once).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    /// Brightness, 0 to 100% (50 = unchanged).
    pub brightness: f64,
    /// Contrast, 0 to 100% (50 = unchanged).
    pub contrast: f64,
    /// Gamma, 0.30 to 2.80 (1.00 = unchanged).
    pub gamma: f64,
}

impl Default for Channel {
    fn default() -> Self {
        Self { brightness: PERCENT_DEFAULT, contrast: PERCENT_DEFAULT, gamma: GAMMA_DEFAULT }
    }
}

impl Channel {
    /// Same settings, clamped to the NVIDIA panel bounds.
    pub fn clamped(self) -> Self {
        let clamp = |value: f64, min: f64, max: f64, default: f64| {
            if value.is_finite() { value.clamp(min, max) } else { default }
        };
        Self {
            brightness: clamp(self.brightness, PERCENT_MIN, PERCENT_MAX, PERCENT_DEFAULT),
            contrast: clamp(self.contrast, PERCENT_MIN, PERCENT_MAX, PERCENT_DEFAULT),
            gamma: clamp(self.gamma, GAMMA_MIN, GAMMA_MAX, GAMMA_DEFAULT),
        }
    }

    /// Same settings, give or take slider rounding.
    pub fn approx_eq(&self, other: &Channel) -> bool {
        let (a, b) = (self.clamped(), other.clamped());
        (a.brightness - b.brightness).abs() < 0.05
            && (a.contrast - b.contrast).abs() < 0.05
            && (a.gamma - b.gamma).abs() < 0.0005
    }

    pub fn is_neutral(&self) -> bool {
        let c = self.clamped();
        (c.brightness - PERCENT_DEFAULT).abs() < 1e-6
            && (c.contrast - PERCENT_DEFAULT).abs() < 1e-6
            && (c.gamma - GAMMA_DEFAULT).abs() < 1e-6
    }

    /// Output value (0 to 1) for input `x` (0 to 1).
    pub fn apply(&self, x: f64) -> f64 {
        let c = self.clamped();
        // -1 to 1
        let contrast = (c.contrast - PERCENT_DEFAULT) / PERCENT_DEFAULT;
        let brightness = (c.brightness - PERCENT_DEFAULT) / PERCENT_DEFAULT;

        // contrast: moves the start of the curve (25.4 or 32 out of 255 max),
        // and shrinks or grows its height by as much on both ends
        let mut offset = if contrast > 0.0 { -contrast * 25.4 / 255.0 } else { -contrast * 32.0 / 255.0 };
        let range = 1.0 + 2.0 * offset;

        // brightness: a fifth of that height max
        offset += brightness * range / 5.0;

        let y = (x + offset) / range;
        if y <= 0.0 { 0.0 } else { y.powf(1.0 / c.gamma).min(1.0) }
    }
}

/// Full settings for one screen: the three channels, linked or not.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorAdjust {
    pub red: Channel,
    pub green: Channel,
    pub blue: Channel,
    /// UI sliders, saved along but they don't change the curves (red, green
    /// and blue above are the result). The "All" ones...
    #[serde(default, rename = "all", skip_serializing_if = "Option::is_none")]
    pub all_channels: Option<Channel>,
    /// ...and the per-channel ones, which win over "All" wherever they're not
    /// at their default.
    #[serde(default, rename = "own", skip_serializing_if = "Option::is_none")]
    pub own_channels: Option<OwnChannels>,
}

/// Red, green and blue sliders of their own (see [`ColorAdjust`]).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct OwnChannels {
    pub red: Channel,
    pub green: Channel,
    pub blue: Channel,
}

impl ColorAdjust {
    /// All three channels set the same (the "All channels" slider).
    pub fn all(channel: Channel) -> Self {
        Self { red: channel, green: channel, blue: channel, ..Self::default() }
    }

    pub fn is_neutral(&self) -> bool {
        self.red.is_neutral() && self.green.is_neutral() && self.blue.is_neutral()
    }

    pub fn approx_eq(&self, other: &ColorAdjust) -> bool {
        self.red.approx_eq(&other.red) && self.green.approx_eq(&other.green) && self.blue.approx_eq(&other.blue)
    }

    /// Red, green and blue curves, [`RAMP_SIZE`] 16-bit points each.
    pub fn ramps(&self) -> [Vec<u16>; 3] {
        self.ramps_after(|x| x)
    }

    /// Same curves for values something already changed on their way:
    /// `original` gives back what they were.
    pub fn ramps_after(&self, original: impl Fn(f64) -> f64) -> [Vec<u16>; 3] {
        [self.red, self.green, self.blue].map(|channel| {
            (0..RAMP_SIZE)
                .map(|i| {
                    let x = i as f64 / (RAMP_SIZE - 1) as f64;
                    (channel.apply(original(x)) * 65535.0).round() as u16
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(brightness: f64, contrast: f64, gamma: f64) -> Channel {
        Channel { brightness, contrast, gamma }
    }

    #[test]
    fn default_is_identity() {
        let ramps = ColorAdjust::default().ramps();
        for curve in &ramps {
            assert_eq!(curve[0], 0);
            assert_eq!(curve[RAMP_SIZE - 1], 65535);
            for (i, value) in curve.iter().enumerate() {
                let expected = (i as f64 / 255.0 * 65535.0).round() as u16;
                assert_eq!(*value, expected, "point {i}");
            }
        }
        assert!(ColorAdjust::default().is_neutral());
    }

    #[test]
    fn gamma_above_one_brightens_midtones() {
        let brighter = channel(50.0, 50.0, 1.5);
        let darker = channel(50.0, 50.0, 0.7);
        assert!(brighter.apply(0.5) > 0.5);
        assert!(darker.apply(0.5) < 0.5);
        // black and white stay put
        assert_eq!(brighter.apply(0.0), 0.0);
        assert_eq!(brighter.apply(1.0), 1.0);
        assert!((brighter.apply(0.5) - 0.5f64.powf(1.0 / 1.5)).abs() < 1e-12);
    }

    #[test]
    fn brightness_shifts_by_up_to_a_fifth() {
        assert!((channel(100.0, 50.0, 1.0).apply(0.0) - 0.2).abs() < 1e-12);
        assert!((channel(0.0, 50.0, 1.0).apply(1.0) - 0.8).abs() < 1e-12);
        assert!((channel(75.0, 50.0, 1.0).apply(0.5) - 0.6).abs() < 1e-12);
    }

    #[test]
    fn contrast_turns_around_mid_grey() {
        let strong = channel(50.0, 100.0, 1.0);
        let weak = channel(50.0, 0.0, 1.0);
        assert!((strong.apply(0.5) - 0.5).abs() < 1e-12);
        assert!((weak.apply(0.5) - 0.5).abs() < 1e-12);
        // at max, black is clipped up to 25.4/255; at min, raised to 32/319
        assert_eq!(strong.apply(25.0 / 255.0), 0.0);
        assert!(strong.apply(26.0 / 255.0) > 0.0);
        assert!((weak.apply(0.0) - 32.0 / 319.0).abs() < 1e-12);
        assert!((weak.apply(1.0) - 287.0 / 319.0).abs() < 1e-12);
    }

    /// Settings from an Arc Raiders NVIDIA panel guide: all channels at
    /// 52% / 47% / 1.47, then blue alone at 62% / 72% / 1.65. On Windows the
    /// picture gets brighter with no tint, shadows keep their blue.
    #[test]
    fn guide_settings_brighten_without_a_yellow_cast() {
        let all = channel(52.0, 47.0, 1.47);
        let blue = channel(62.0, 72.0, 1.65);
        // Windows ramp values (DisplayGammaRamp), within 0.001
        for (x, want_all, want_blue) in [(0.1, 0.228, 0.262), (0.2, 0.349, 0.399), (0.5, 0.631, 0.695)] {
            assert!((all.apply(x) - want_all).abs() < 1e-3, "all {x}");
            assert!((blue.apply(x) - want_blue).abs() < 1e-3, "blue {x}");
        }

        // shadows get brighter and blue never drops far below the others
        // (from 2% up, below that it's near black and you can't see it)
        for i in 2..=20 {
            let x = i as f64 / 100.0;
            assert!(all.apply(x) > x);
            assert!(blue.apply(x) > 0.9 * all.apply(x), "shadow {x}");
        }
    }

    #[test]
    fn curves_never_go_down() {
        for c in [channel(0.0, 100.0, 0.3), channel(100.0, 0.0, 2.8), channel(37.0, 81.0, 1.2)] {
            let curve = ColorAdjust::all(c).ramps()[0].clone();
            assert!(curve.windows(2).all(|pair| pair[0] <= pair[1]), "{c:?}");
        }
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let wild = channel(500.0, -20.0, f64::NAN).clamped();
        assert_eq!(wild, channel(100.0, 0.0, 1.0));
        assert_eq!(channel(50.0, 50.0, 9.0).clamped().gamma, GAMMA_MAX);
    }

    #[test]
    fn channels_are_independent() {
        let adjust = ColorAdjust { blue: channel(40.0, 50.0, 1.0), ..Default::default() };
        let [red, green, blue] = adjust.ramps();
        assert_eq!(red, green);
        assert!(blue[255] < red[255]);
        assert!(!adjust.is_neutral());
    }

    #[test]
    fn all_values_are_kept_but_change_no_curve() {
        let mut adjust = ColorAdjust { blue: channel(62.0, 72.0, 1.65), ..ColorAdjust::all(channel(52.0, 47.0, 1.47)) };
        let curves = adjust.ramps();
        adjust.all_channels = Some(channel(52.0, 47.0, 1.47));
        assert_eq!(adjust.ramps(), curves);
        adjust.own_channels = Some(OwnChannels { blue: channel(62.0, 72.0, 1.65), ..Default::default() });
        assert_eq!(adjust.ramps(), curves);
        let json = serde_json::to_value(adjust).unwrap();
        assert_eq!(json["all"]["gamma"], 1.47);
        assert_eq!(json["own"]["blue"]["contrast"], 72.0);
        assert_eq!(serde_json::from_value::<ColorAdjust>(json).unwrap(), adjust);

        // older settings, no "all"
        let old: ColorAdjust = serde_json::from_str(
            r#"{"red":{"brightness":50,"contrast":50,"gamma":1},"green":{"brightness":50,"contrast":50,"gamma":1},"blue":{"brightness":50,"contrast":50,"gamma":1}}"#,
        )
        .unwrap();
        assert!(old.all_channels.is_none() && old.is_neutral());
        assert!(old.own_channels.is_none());
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("all") && !text.contains("own"));
    }
}
