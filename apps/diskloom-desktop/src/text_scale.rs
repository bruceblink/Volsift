//! Product text scale is a bounded preference, independent of monitor DPI.
//! Keep the wire value an integer percentage and reject unknown values.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub(super) enum TextScale {
    #[default]
    Normal,
    Larger125,
    Larger150,
    Larger175,
    Larger200,
}

impl TextScale {
    pub(super) const ALL: [Self; 5] = [
        Self::Normal,
        Self::Larger125,
        Self::Larger150,
        Self::Larger175,
        Self::Larger200,
    ];

    pub(super) const fn percent(self) -> u16 {
        match self {
            Self::Normal => 100,
            Self::Larger125 => 125,
            Self::Larger150 => 150,
            Self::Larger175 => 175,
            Self::Larger200 => 200,
        }
    }

    pub(super) fn factor(self) -> f32 {
        f32::from(self.percent()) / 100.0
    }

    pub(super) fn is_default(&self) -> bool {
        *self == Self::Normal
    }

    pub(super) fn is_enlarged(self) -> bool {
        !self.is_default()
    }

    pub(super) fn compact_layout(self, width: f32, height: f32) -> bool {
        self.is_enlarged() || width < 1160.0 || height < 735.0
    }

    pub(super) fn sidebar_width(self, compact: bool) -> f32 {
        if self.is_enlarged() {
            242.0
        } else if compact {
            178.0
        } else {
            224.0
        }
    }

    pub(super) fn nav_height(self) -> f32 {
        // Keep all six destinations reachable in the minimum-height window.
        // The 200% label is 28 logical px (35 px line height); 60 px suffices.
        44.0 + (self.factor() - 1.0) * 16.0
    }
}

impl TryFrom<u16> for TextScale {
    type Error = &'static str;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|scale| scale.percent() == value)
            .ok_or("unsupported text scale percentage")
    }
}

impl From<TextScale> for u16 {
    fn from(value: TextScale) -> Self {
        value.percent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlarged_navigation_preserves_minimum_window_budget() {
        for scale in TextScale::ALL {
            assert!(scale.compact_layout(980.0, 640.0));
            assert_eq!(scale.compact_layout(1320.0, 850.0), scale.is_enlarged());
            assert!(scale.nav_height() >= 14.0 * scale.factor() * 1.25 + 8.0);
            assert!(6.0 * scale.nav_height() + 39.0 + 140.0 + 52.0 <= 640.0);
            assert!(980.0 - scale.sidebar_width(true) - 56.0 >= 680.0);
        }
        assert_eq!(TextScale::Normal.sidebar_width(false), 224.0);
        assert_eq!(TextScale::Normal.nav_height(), 44.0);
    }

    #[test]
    fn text_scale_wire_values_are_exact_and_bounded() {
        for (scale, percent) in TextScale::ALL.into_iter().zip([100, 125, 150, 175, 200]) {
            assert_eq!(scale.percent(), percent);
            assert_eq!(scale.factor(), f32::from(percent) / 100.0);
            assert_eq!(scale.is_enlarged(), percent != 100);
            assert_eq!(serde_json::to_string(&scale).unwrap(), percent.to_string());
            assert_eq!(
                serde_json::from_str::<TextScale>(&percent.to_string()).unwrap(),
                scale
            );
        }
        for value in [
            "0", "99", "101", "199", "201", "65536", "-1", "null", "true", "\"200\"", "200.5",
        ] {
            assert!(serde_json::from_str::<TextScale>(value).is_err(), "{value}");
        }
    }
}
