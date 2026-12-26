//! Screens, seen the same way on Plasma and Hyprland.

use serde::{Deserialize, Serialize};

/// Display mode: resolution and refresh rate.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Refresh rate in mHz (143981 for 143.981 Hz).
    pub refresh_mhz: u32,
}

impl Mode {
    pub fn new(width: u32, height: u32, refresh_hz: f64) -> Self {
        Self { width, height, refresh_mhz: (refresh_hz * 1000.0).round() as u32 }
    }

    pub fn refresh_hz(&self) -> f64 {
        f64::from(self.refresh_mhz) / 1000.0
    }

    /// Same mode give or take rounding, so a rate read back with two decimals
    /// (Hyprland) still matches.
    pub fn matches(&self, other: &Mode) -> bool {
        self.width == other.width && self.height == other.height && self.refresh_mhz.abs_diff(other.refresh_mhz) <= 5
    }
}

/// The item whose mode is closest to `target` (59.997 Hz and 60 Hz stay
/// apart, the closest one wins).
pub fn closest<'a, T>(items: &'a [T], mode: impl Fn(&T) -> &Mode, target: &Mode) -> Option<&'a T> {
    items
        .iter()
        .filter(|item| mode(item).matches(target))
        .min_by_key(|item| mode(item).refresh_mhz.abs_diff(target.refresh_mhz))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rotation {
    #[default]
    Normal,
    /// Portrait, quarter turn left.
    Left,
    Inverted,
    /// Portrait, flipped.
    Right,
}

impl Rotation {
    pub fn is_portrait(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// Variable refresh rate (G-SYNC, FreeSync).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Vrr {
    Never,
    Always,
    /// Fullscreen apps only (games).
    Fullscreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    /// Output name: "DP-2".
    pub name: String,
    /// Screen name from EDID: "AW2723DF".
    pub label: String,
    pub enabled: bool,
    /// The main screen: exactly one of those that are on.
    pub primary: bool,
    /// Main only because nobody picked one (Hyprland has no such thing): games
    /// there still open wherever the player is.
    #[serde(default)]
    pub primary_by_default: bool,
    /// Name of the screen it shows the same picture as ("duplicate"): it has no
    /// place of its own on the desktop, nobody arranges it.
    #[serde(default)]
    pub mirror_of: Option<String>,
    /// The same, even while that one is off and it shows a picture of its own: it's
    /// a duplicate again once that one is back. Not for the window.
    #[serde(skip)]
    pub twin_of: Option<String>,
    /// Available modes, biggest first, highest rate first.
    pub modes: Vec<Mode>,
    pub current_mode: Option<Mode>,
    pub preferred_mode: Option<Mode>,
    pub position: Position,
    pub scale: f64,
    pub rotation: Rotation,
    /// None if the screen (or desktop) can't do VRR.
    pub vrr: Option<Vrr>,
    /// None if HDR isn't possible.
    pub hdr: Option<bool>,
    /// Bits per color (0 = auto). None if we can't set it.
    pub bit_depth: Option<u32>,
    /// Current ICC profile (empty = none). None if ICC isn't supported.
    pub icc_profile: Option<String>,
}

impl Output {
    /// Size on the desktop (pixels divided by scale, rotated).
    pub fn logical_size(&self) -> (i32, i32) {
        let (w, h) = self.current_mode.as_ref().map(|m| (m.width, m.height)).unwrap_or((0, 0));
        let (w, h) = if self.rotation.is_portrait() { (h, w) } else { (w, h) };
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        ((f64::from(w) / scale).round() as i32, (f64::from(h) / scale).round() as i32)
    }

    /// The main screen, because the player (or Plasma) says so.
    pub fn is_main(&self) -> bool {
        self.primary && !self.primary_by_default
    }

    /// On, with a place of its own on the desktop.
    fn is_placed(&self) -> bool {
        self.enabled && self.mirror_of.is_none()
    }

    /// Where it starts and ends on the desktop, across (0) or down (1).
    fn span(&self, axis: usize) -> (i32, i32) {
        let ((w, h), at) = (self.logical_size(), self.position);
        if axis == 0 { (at.x, at.x + w) } else { (at.y, at.y + h) }
    }

    fn shift(&mut self, axis: usize, by: i32) {
        *(if axis == 0 { &mut self.position.x } else { &mut self.position.y }) += by;
    }

    /// What two screens have in common along an axis: 0 when their edges meet,
    /// less when they're apart.
    fn common(&self, other: &Output, axis: usize) -> i32 {
        let (ours, theirs) = (self.span(axis), other.span(axis));
        ours.1.min(theirs.1) - ours.0.max(theirs.0)
    }

    /// Do these two share a piece of the desktop?
    fn overlaps(&self, other: &Output) -> bool {
        self.common(other, 0) > 0 && self.common(other, 1) > 0
    }

    /// How far to slide along an axis to share a quarter of an edge with the
    /// other one: a corner isn't enough for the pointer to go through.
    fn reach(&self, other: &Output, axis: usize) -> i32 {
        let (ours, theirs) = (self.span(axis), other.span(axis));
        let (length, room) = (ours.1 - ours.0, theirs.1 - theirs.0);
        let grip = (length.min(room) + 3) / 4;
        ours.0.clamp(theirs.0 - length + grip, theirs.1 - grip) - ours.0
    }

    /// The axis along which these two are edge to edge: the pointer goes from
    /// one to the other. A scale that doesn't fall right may cost a pixel.
    fn beside(&self, other: &Output) -> Option<usize> {
        (0..2).find(|&axis| (-1..=0).contains(&self.common(other, axis)) && self.common(other, 1 - axis) > 0)
    }
}

/// Change asked for an output (None = unchanged).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutputChange {
    pub name: String,
    pub enabled: Option<bool>,
    pub primary: Option<bool>,
    pub mode: Option<Mode>,
    pub position: Option<Position>,
    pub scale: Option<f64>,
    pub rotation: Option<Rotation>,
    pub vrr: Option<Vrr>,
    pub hdr: Option<bool>,
    pub bit_depth: Option<u32>,
}

impl OutputChange {
    /// Nothing but the place of a screen, or which one is the main one: the
    /// picture can't be lost.
    pub fn is_harmless(&self) -> bool {
        let Self { name: _, enabled, primary: _, mode, position: _, scale, rotation, vrr, hdr, bit_depth } = self;
        enabled.is_none()
            && mode.is_none()
            && scale.is_none()
            && rotation.is_none()
            && vrr.is_none()
            && hdr.is_none()
            && bit_depth.is_none()
    }

    /// Full state of an output, to roll back to.
    pub fn restore(output: &Output) -> Self {
        Self {
            name: output.name.clone(),
            enabled: Some(output.enabled),
            primary: output.primary.then_some(true),
            mode: output.current_mode.clone(),
            position: Some(output.position),
            scale: Some(output.scale),
            rotation: Some(output.rotation),
            vrr: output.vrr,
            hdr: output.hdr,
            bit_depth: output.bit_depth,
        }
    }

    /// The output as it'll be after this change.
    pub fn applied_to(&self, output: &Output) -> Output {
        let mut next = output.clone();
        if let Some(enabled) = self.enabled {
            next.enabled = enabled;
        }
        if let Some(primary) = self.primary {
            next.primary = primary;
            next.primary_by_default = false;
        }
        if let Some(mode) = &self.mode {
            next.current_mode = Some(mode.clone());
        }
        if let Some(position) = self.position {
            next.position = position;
        }
        if let Some(scale) = self.scale {
            next.scale = scale;
        }
        if let Some(rotation) = self.rotation {
            next.rotation = rotation;
        }
        if self.vrr.is_some() {
            next.vrr = self.vrr;
        }
        if self.hdr.is_some() {
            next.hdr = self.hdr;
        }
        if self.bit_depth.is_some() {
            next.bit_depth = self.bit_depth;
        }
        next
    }
}

/// Sorts and dedups modes (biggest resolution, then highest rate).
pub fn sort_modes(modes: &mut Vec<Mode>) {
    modes.sort_by(|a, b| {
        (u64::from(b.width) * u64::from(b.height), b.width, b.refresh_mhz).cmp(&(
            u64::from(a.width) * u64::from(a.height),
            a.width,
            a.refresh_mhz,
        ))
    });
    modes.dedup();
}

/// Positions after a size change: a screen that touched a neighbour's right
/// (or bottom) edge, facing it, still touches it, no overlap, no gap. A
/// screen moved by hand keeps its position, and nobody follows it.
pub fn relayout(before: &[Output], after: &mut [Output]) {
    fn overlap(a: (i32, i32), b: (i32, i32)) -> bool {
        a.0 < b.0 + b.1 && b.0 < a.0 + a.1
    }
    let by_hand: Vec<String> = after
        .iter()
        .filter(|next| before.iter().any(|old| old.name == next.name && old.position != next.position))
        .map(|next| next.name.clone())
        .collect();

    for horizontal in [true, false] {
        let mut order: Vec<usize> = (0..after.len()).filter(|&i| after[i].is_placed()).collect();
        order.sort_by_key(|&i| if horizontal { after[i].position.x } else { after[i].position.y });
        for i in order {
            let Some(old) = before.iter().find(|o| o.name == after[i].name) else { continue };
            let moved =
                if horizontal { after[i].position.x != old.position.x } else { after[i].position.y != old.position.y };
            if moved {
                continue;
            }

            let (ow, oh) = old.logical_size();
            let neighbour = before.iter().filter(|n| n.is_placed() && n.name != old.name).find(|n| {
                let (nw, nh) = n.logical_size();
                if horizontal {
                    n.position.x + nw == old.position.x && overlap((n.position.y, nh), (old.position.y, oh))
                } else {
                    n.position.y + nh == old.position.y && overlap((n.position.x, nw), (old.position.x, ow))
                }
            });
            let next = neighbour.filter(|n| !by_hand.contains(&n.name));
            let Some(next) = next.and_then(|n| after.iter().find(|o| o.name == n.name)).cloned() else { continue };
            let (nw, nh) = next.logical_size();
            if horizontal {
                after[i].position.x = next.position.x + nw;
            } else {
                after[i].position.y = next.position.y + nh;
            }
            // it got shorter: still facing it, on the same side
            let across = usize::from(horizontal);
            if next.is_placed() && after[i].common(&next, across) <= 0 {
                let by = after[i].reach(&next, across);
                after[i].shift(across, by);
            }
        }
    }
}

/// The screens that are on, from the top left corner. Not the ones that show the
/// same as another: it has their place.
fn lit(outputs: &[Output]) -> Vec<usize> {
    let mut lit: Vec<usize> = (0..outputs.len()).filter(|&i| outputs[i].is_placed()).collect();
    lit.sort_by_key(|&i| (outputs[i].position.x + outputs[i].position.y, outputs[i].position.x));
    lit
}

/// Screens the pointer can go between, group by group: only one, most often.
fn groups(outputs: &[Output]) -> Vec<Vec<usize>> {
    let mut left = lit(outputs);
    let mut groups = Vec::new();
    while !left.is_empty() {
        let mut group = vec![left.remove(0)];
        let mut next = 0;
        while let Some(at) = group.get(next).map(|&i| &outputs[i]) {
            let (with, without) =
                left.iter().partition(|&&i| outputs[i].beside(at).is_some() || outputs[i].overlaps(at));
            left = without;
            group.extend::<Vec<usize>>(with);
            next += 1;
        }
        groups.push(group);
    }
    groups
}

/// Slides a group until it sticks to the screens `placed`, by the shortest way,
/// side by side rather than one above the other.
fn join(outputs: &mut [Output], placed: &[usize], group: &[usize]) {
    let mut best: Option<(i32, [i32; 2])> = None;
    for (&held, &to) in group.iter().flat_map(|held| placed.iter().map(move |to| (held, to))) {
        for (axis, past) in [(0, true), (0, false), (1, true), (1, false)] {
            let (ours, theirs) = (outputs[held].span(axis), outputs[to].span(axis));
            let mut by = [0; 2];
            by[axis] = if past { theirs.1 - ours.0 } else { theirs.0 - ours.1 };
            by[1 - axis] = outputs[held].reach(&outputs[to], 1 - axis);
            let cost = by[0].abs() + 2 * by[1].abs();
            let free = group.iter().all(|&i| {
                let mut there = outputs[i].clone();
                (0..2).for_each(|axis| there.shift(axis, by[axis]));
                placed.iter().all(|&other| !there.overlaps(&outputs[other]))
            });
            if free && best.is_none_or(|(least, _)| cost < least) {
                best = Some((cost, by));
            }
        }
    }
    if let Some((_, by)) = best {
        group.iter().for_each(|&i| (0..2).for_each(|axis| outputs[i].shift(axis, by[axis])));
    }
}

/// A screen turned back on takes the place it had between the others, or before
/// them, and those make room for it; at the end when they've been arranged
/// otherwise since.
fn make_room(before: &[Output], after: &mut [Output]) {
    for i in 0..after.len() {
        let back = before.iter().any(|o| o.name == after[i].name && !o.enabled && o.position == after[i].position);
        let others: Vec<usize> = lit(after).into_iter().filter(|&other| other != i).collect();
        let taken = |outputs: &[Output]| others.iter().any(|&other| outputs[i].overlaps(&outputs[other]));
        if !after[i].is_placed() || !back || !taken(after) {
            continue;
        }
        let mut roomy = after.to_vec();
        let start = |other: usize, axis: usize| after[other].span(axis).0;
        // what's past where it starts, or starts before the first of them
        let first =
            |axis: usize| others.iter().map(|&o| start(o, axis)).filter(|&at| at >= after[i].span(axis).0).min();
        let beside = others.iter().find_map(|&other| after[i].beside(&after[other]));
        let before_all = |axis: &usize| others.iter().all(|&o| start(o, *axis) > after[i].span(*axis).0);
        if let Some(axis) = beside.or_else(|| [0, 1].into_iter().find(before_all))
            && let Some(first) = first(axis)
        {
            for &other in others.iter().filter(|&&other| start(other, axis) >= first) {
                roomy[other].shift(axis, after[i].span(axis).1 - first);
            }
        }
        if !taken(&roomy) {
            after.clone_from_slice(&roomy);
        } else if let Some(&last) = others.iter().max_by_key(|&&other| after[other].span(0).1) {
            after[i].position = Position { x: after[last].span(0).1, y: after[last].position.y };
        }
    }
}

/// No screen sits on top of another: the one further along is pushed next to it.
/// No hole either where there was none, the one a screen turned off would leave.
/// Screens that already showed the same thing `before` and weren't touched stay
/// that way. Arranged by hand, the desktop starts at its top left corner; it
/// never goes before it, where X11 clicks land next to their target (Hyprland).
pub fn tidy(before: &[Output], after: &mut [Output], by_hand: bool) {
    make_room(before, after);
    let same_place = |output: &Output| {
        let old = before.iter().find(|o| o.name == output.name);
        old.is_some_and(|o| o.is_placed() && o.position == output.position && o.logical_size() == output.logical_size())
    };
    let order = lit(after);
    for (rank, &i) in order.iter().enumerate() {
        // each push goes past a screen for good: there's an end to it
        while let Some(&under) = order[..rank]
            .iter()
            .find(|&&other| after[i].overlaps(&after[other]) && !(same_place(&after[i]) && same_place(&after[other])))
        {
            let (w, h) = after[under].logical_size();
            let right = after[under].position.x + w - after[i].position.x;
            let down = after[under].position.y + h - after[i].position.y;
            if right <= down {
                after[i].position.x += right;
            } else {
                after[i].position.y += down;
            }
        }
    }

    if groups(before).len() == 1 {
        let mut groups = groups(after).into_iter();
        let mut placed = groups.next().unwrap_or_default();
        for group in groups {
            join(after, &placed, &group);
            placed.extend(group);
        }
    }

    let Some(left) = order.iter().map(|&i| after[i].position.x).min() else { return };
    let top = order.iter().map(|&i| after[i].position.y).min().unwrap_or(0);
    if by_hand || left < 0 || top < 0 {
        for i in order {
            after[i].position.x -= left;
            after[i].position.y -= top;
        }
    }
}

/// Changes to send to go from `before` to `after` (changed outputs only,
/// positions included).
pub fn diff(before: &[Output], after: &[Output]) -> Vec<OutputChange> {
    after
        .iter()
        .filter_map(|next| {
            let old = before.iter().find(|o| o.name == next.name)?;
            let mut change = OutputChange { name: next.name.clone(), ..Default::default() };
            let mut any = false;
            macro_rules! field {
                ($field:ident, $value:expr) => {
                    if old.$field != next.$field {
                        change.$field = $value;
                        any = true;
                    }
                };
            }
            field!(enabled, Some(next.enabled));
            if old.is_main() != next.is_main() {
                change.primary = Some(next.primary);
                any = true;
            }
            if old.current_mode != next.current_mode {
                change.mode = next.current_mode.clone();
                any = true;
            }
            field!(position, Some(next.position));
            field!(scale, Some(next.scale));
            field!(rotation, Some(next.rotation));
            field!(vrr, next.vrr);
            field!(hdr, next.hdr);
            field!(bit_depth, next.bit_depth);
            any.then_some(change)
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn output(name: &str, x: i32, width: u32, height: u32, scale: f64) -> Output {
        let mode = Mode::new(width, height, 60.0);
        Output {
            name: name.into(),
            label: name.into(),
            enabled: true,
            primary: false,
            primary_by_default: false,
            mirror_of: None,
            twin_of: None,
            modes: vec![mode.clone()],
            current_mode: Some(mode.clone()),
            preferred_mode: Some(mode),
            position: Position { x, y: 0 },
            scale,
            rotation: Rotation::Normal,
            vrr: Some(Vrr::Fullscreen),
            hdr: None,
            bit_depth: Some(0),
            icc_profile: Some(String::new()),
        }
    }

    #[test]
    fn modes_are_sorted_biggest_and_fastest_first() {
        let mut modes = vec![
            Mode::new(1920, 1080, 60.0),
            Mode::new(2560, 1440, 59.951),
            Mode::new(2560, 1440, 165.0),
            Mode::new(1920, 1080, 60.0),
            Mode::new(1280, 1024, 75.0),
        ];
        sort_modes(&mut modes);
        assert_eq!(
            modes,
            [
                Mode::new(2560, 1440, 165.0),
                Mode::new(2560, 1440, 59.951),
                Mode::new(1920, 1080, 60.0),
                Mode::new(1280, 1024, 75.0)
            ]
        );
        assert!(Mode::new(2560, 1440, 143.981).matches(&Mode::new(2560, 1440, 143.98)));
        let both = [Mode::new(3840, 2160, 59.997), Mode::new(3840, 2160, 60.0)];
        assert_eq!(closest(&both, |m| m, &Mode::new(3840, 2160, 60.0)), Some(&both[1]));
        assert_eq!(closest(&both, |m| m, &Mode::new(3840, 2160, 59.997)), Some(&both[0]));
        assert_eq!(closest(&both, |m| m, &Mode::new(3840, 2160, 120.0)), None);
    }

    #[test]
    fn logical_size_follows_scale_and_rotation() {
        let mut screen = output("DP-1", 0, 3840, 2160, 1.5);
        assert_eq!(screen.logical_size(), (2560, 1440));
        screen.rotation = Rotation::Left;
        assert_eq!(screen.logical_size(), (1440, 2560));
    }

    #[test]
    fn neighbours_stay_side_by_side() {
        let before = vec![output("DP-1", 0, 2560, 1440, 1.0), output("HDMI-A-1", 2560, 1920, 1080, 1.0)];
        let mut after = before.clone();
        after[0].current_mode = Some(Mode::new(1920, 1080, 144.0));
        relayout(&before, &mut after);
        assert_eq!(after[1].position, Position { x: 1920, y: 0 });

        let changes = diff(&before, &after);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].mode, Some(Mode::new(1920, 1080, 144.0)));
        assert_eq!(changes[1].position, Some(Position { x: 1920, y: 0 }));
        assert_eq!(changes[1].mode, None);
    }

    /// DP-1 at (0,0), laptop eDP-1 below it (0,1440), HDMI-A-1 right of DP-1.
    fn three_screens() -> Vec<Output> {
        let mut laptop = output("eDP-1", 0, 2560, 1600, 1.0);
        laptop.position.y = 1440;
        vec![output("DP-1", 0, 2560, 1440, 1.0), laptop, output("HDMI-A-1", 2560, 1920, 1080, 1.0)]
    }

    #[test]
    fn only_facing_neighbours_follow() {
        // narrower laptop: HDMI-A-1 isn't facing it, so it stays put
        let before = three_screens();
        let mut after = before.clone();
        after[1].current_mode = Some(Mode::new(1920, 1200, 60.0));
        relayout(&before, &mut after);
        assert_eq!(after[2].position, Position { x: 2560, y: 0 });

        // narrower DP-1: HDMI-A-1 follows it, the laptop stays below and moves
        // up since DP-1 got shorter
        let mut after = before.clone();
        after[0].current_mode = Some(Mode::new(1920, 1080, 60.0));
        relayout(&before, &mut after);
        assert_eq!(after[2].position, Position { x: 1920, y: 0 });
        assert_eq!(after[1].position, Position { x: 0, y: 1080 });
    }

    #[test]
    fn moved_screens_keep_their_position() {
        let before = three_screens();
        let mut after = before.clone();
        after[0].current_mode = Some(Mode::new(1920, 1080, 60.0));
        after[2].position = Position { x: 4000, y: 0 };
        relayout(&before, &mut after);
        assert_eq!(after[2].position, Position { x: 4000, y: 0 });
    }

    /// The one that asked for it: portrait on the left, the other on the right.
    fn dell_and_p27() -> Vec<Output> {
        let mut dell = output("DP-1", 0, 1920, 1080, 1.0);
        dell.rotation = Rotation::Left;
        vec![dell, output("DP-2", 1080, 2560, 1440, 1.0)]
    }

    fn places(outputs: &[Output]) -> Vec<(i32, i32)> {
        outputs.iter().map(|o| (o.position.x, o.position.y)).collect()
    }

    #[test]
    fn two_screens_trade_places() {
        let before = dell_and_p27();
        let mut after = before.clone();
        (after[0].position.x, after[1].position.x) = (2560, 0);
        relayout(&before, &mut after);
        tidy(&before, &mut after, true);
        assert_eq!(places(&after), [(2560, 0), (0, 0)]);
        assert!(diff(&before, &after).iter().all(OutputChange::is_harmless));

        // dropped on the left of the other: the desktop starts there
        let mut after = before.clone();
        after[1].position.x = -2560;
        relayout(&before, &mut after);
        tidy(&before, &mut after, true);
        assert_eq!(places(&after), [(2560, 0), (0, 0)]);
        // above, and a third one that was never touched
        let before = [dell_and_p27(), vec![output("DP-3", 3640, 1920, 1080, 1.25)]].concat();
        let mut after = before.clone();
        after[1].position = Position { x: 0, y: -1440 };
        relayout(&before, &mut after);
        assert_eq!(after[2].position, before[2].position, "nobody follows a screen moved by hand");
        tidy(&before, &mut after, true);
        assert_eq!(places(&after), [(0, 1440), (0, 0), (2176, 1440)], "and none is left behind a hole");
    }

    #[test]
    fn no_screen_ends_up_on_top_of_another() {
        let before = dell_and_p27();
        for (dell, p27, expected) in [
            // both at the same spot, then a bit too close on each side
            ((0, 0), (0, 0), [(0, 0), (1080, 0)]),
            ((0, 0), (1000, 0), [(0, 0), (1080, 0)]),
            ((2500, 0), (0, 0), [(2560, 0), (0, 0)]),
            ((0, 1400), (0, 0), [(0, 1440), (0, 0)]),
            // and a bit too far
            ((-50, -30), (1080, 0), [(0, 0), (1080, 30)]),
        ] {
            let mut after = before.clone();
            after[0].position = Position { x: dell.0, y: dell.1 };
            after[1].position = Position { x: p27.0, y: p27.1 };
            tidy(&before, &mut after, true);
            assert_eq!(places(&after), expected);
            assert!(!after[0].overlaps(&after[1]));
        }
        // duplicated screens stay so as long as nobody moves them
        let mut same = vec![output("DP-1", 0, 2560, 1440, 1.0), output("DP-2", 0, 1920, 1080, 1.0)];
        let duplicated = same.clone();
        same.push(output("DP-3", 2000, 1920, 1080, 1.0));
        tidy(&duplicated, &mut same, true);
        assert_eq!(places(&same), [(0, 0), (0, 0), (2560, 0)]);
        // one that's off takes no room
        let mut off = dell_and_p27();
        off[0].enabled = false;
        tidy(&before, &mut off, false);
        assert_eq!(places(&off), [(0, 0), (1080, 0)], "its place waits for it");
        off[1].position.x = 500;
        tidy(&before, &mut off, true);
        assert_eq!(places(&off), [(0, 0), (0, 0)]);
    }

    /// `before` once this screen is turned on or off.
    fn switched(before: &[Output], name: &str, on: bool) -> Vec<Output> {
        let mut after = before.to_vec();
        after.iter_mut().find(|o| o.name == name).unwrap().enabled = on;
        relayout(before, &mut after);
        tidy(before, &mut after, false);
        after
    }

    #[test]
    fn a_screen_turned_off_leaves_no_hole_and_comes_back_to_its_place() {
        // a wide one in the middle, the last one lower down
        let side_by_side = {
            let mut last = output("DP-3", 1080 + 3440, 1920, 1080, 1.25);
            last.position.y = 300;
            let mut dell = dell_and_p27().remove(0);
            dell.position.y = 100;
            vec![dell, output("DP-2", 1080, 3440, 1440, 1.0), last]
        };
        let off = switched(&side_by_side, "DP-2", false);
        assert_eq!(places(&off), [(0, 100), (1080, 0), (1080, 300)]);
        assert_eq!(switched(&off, "DP-2", true), side_by_side);

        // one above the other
        let mut stacked = side_by_side.clone();
        for (screen, y) in stacked.iter_mut().zip([0, 1920, 3360]) {
            screen.position = Position { x: 0, y };
        }
        let off = switched(&stacked, "DP-2", false);
        assert_eq!(places(&off), [(0, 0), (0, 1920), (0, 1920)]);
        assert_eq!(switched(&off, "DP-2", true), stacked);

        // on the edge, or with another way around: the others don't move
        for name in ["DP-1", "DP-3"] {
            let off = switched(&side_by_side, name, false);
            assert_eq!(places(&off), places(&side_by_side));
            assert_eq!(switched(&off, name, true), side_by_side);
        }
        let mut square: Vec<Output> = (1..=4).map(|n| output(&format!("DP-{n}"), 0, 1920, 1080, 1.0)).collect();
        for (screen, (x, y)) in square.iter_mut().zip([(0, 0), (1920, 0), (0, 1080), (1920, 1080)]) {
            screen.position = Position { x, y };
        }
        assert_eq!(places(&switched(&square, "DP-1", false)), places(&square));

        // arranged otherwise meanwhile: it goes at the end
        let mut off = switched(&side_by_side, "DP-2", false);
        (off[2].position, off[0].position) = (Position { x: 0, y: 0 }, Position { x: 1536, y: 0 });
        assert_eq!(places(&switched(&off, "DP-2", true)), [(1536, 0), (2616, 0), (0, 0)]);

        // a hole that was there is the player's
        let mut apart = side_by_side.clone();
        apart[2].position.x += 500;
        assert_eq!(places(&switched(&apart, "DP-2", false)), places(&apart));
    }

    #[test]
    fn a_duplicate_is_never_arranged() {
        // DP-2 shows what DP-1 does, DP-3 next to them
        let mut before = vec![
            output("DP-1", 0, 2560, 1440, 1.0),
            output("DP-2", 0, 1920, 1080, 1.0),
            output("DP-3", 2560, 1920, 1080, 1.0),
        ];
        before[1].mirror_of = Some("DP-1".into());
        let arranged = |change: &dyn Fn(&mut [Output]), by_hand: bool| {
            let mut after = before.clone();
            change(&mut after);
            relayout(&before, &mut after);
            tidy(&before, &mut after, by_hand);
            places(&after)
        };
        // sized, turned, the third one moved to the left, then turned off
        assert_eq!(arranged(&|o| o[0].scale = 1.25, false), [(0, 0), (0, 0), (2048, 0)]);
        assert_eq!(arranged(&|o| o[1].scale = 1.5, false), [(0, 0), (0, 0), (2560, 0)]);
        assert_eq!(arranged(&|o| o[1].rotation = Rotation::Left, false), [(0, 0), (0, 0), (2560, 0)]);
        let left = |o: &mut [Output]| (o[0].position.x, o[2].position.x) = (1920, 0);
        assert_eq!(arranged(&left, true), [(1920, 0), (0, 0), (0, 0)]);
        assert_eq!(arranged(&|o| o[2].enabled = false, false), [(0, 0), (0, 0), (2560, 0)]);
    }

    #[test]
    fn a_smaller_screen_keeps_its_neighbour_within_reach() {
        // facing the bottom of the portrait one, which gets turned
        let mut before = dell_and_p27();
        before[1].position.y = 1500;
        let mut after = before.clone();
        after[0].rotation = Rotation::Normal;
        relayout(&before, &mut after);
        tidy(&before, &mut after, false);
        assert_eq!(places(&after), [(0, 0), (1920, 810)]);
    }

    #[test]
    fn a_main_screen_nobody_picked_is_not_a_change() {
        let mut before = dell_and_p27();
        (before[0].primary, before[0].primary_by_default) = (true, true);
        assert!(!before[0].is_main() && diff(&before, &before).is_empty());
        // picked for good, the same one included
        for name in ["DP-1", "DP-2"] {
            let main = OutputChange { name: name.into(), primary: Some(true), ..Default::default() };
            let after: Vec<Output> =
                before.iter().map(|o| if o.name == name { main.applied_to(o) } else { o.clone() }).collect();
            assert_eq!(diff(&before, &after), [main]);
        }
    }

    #[test]
    fn restore_brings_back_the_previous_state() {
        let before = output("DP-1", 0, 2560, 1440, 1.0);
        let mut changed = before.clone();
        changed.scale = 1.25;
        changed.vrr = Some(Vrr::Never);
        assert_eq!(OutputChange::restore(&before).applied_to(&changed), before);
        assert!(diff(std::slice::from_ref(&before), std::slice::from_ref(&before)).is_empty());
    }
}
