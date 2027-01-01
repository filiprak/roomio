//! Length and area formatting and parsing.
//!
//! Every length in Roomio is stored in millimetres. Units only exist at the
//! edges: what the user reads, and what the user types.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MM_PER_INCH: f64 = 25.4;
const MM_PER_FOOT: f64 = 304.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnitSystem {
    #[default]
    Metric,
    Imperial,
}

#[derive(Debug, thiserror::Error, PartialEq)]
#[error("cannot read '{0}' as a length (try 3.5m, 350cm, 3500mm, 11'6\" or 138in)")]
pub struct ParseLengthError(String);

impl UnitSystem {
    /// Formats a length: `3.50 m`, `45 cm` or `11' 6"`.
    pub fn length(self, mm: f64) -> String {
        match self {
            Self::Metric if mm.abs() < 995.0 => {
                let cm = mm / 10.0;
                if (cm - cm.round()).abs() < 0.05 {
                    format!("{cm:.0} cm")
                } else {
                    format!("{cm:.1} cm")
                }
            }
            Self::Metric => format!("{:.2} m", mm / 1000.0),
            Self::Imperial => {
                let sign = if mm < 0.0 { "-" } else { "" };
                // Nearest quarter inch, the finest mark that matters on a plan.
                let quarters = (mm.abs() / MM_PER_INCH * 4.0).round() as i64;
                let (feet, rest) = (quarters / 48, quarters % 48);
                let fraction = ["", "¼", "½", "¾"][(rest % 4) as usize];
                let whole = rest / 4;
                let inches = match (whole, fraction) {
                    (0, f) if !f.is_empty() => f.to_string(),
                    (w, f) => format!("{w}{f}"),
                };
                if feet == 0 {
                    format!("{sign}{inches}\"")
                } else {
                    format!("{sign}{feet}' {inches}\"")
                }
            }
        }
    }

    /// Formats an area given in mm²: `12.4 m²` or `133 ft²`.
    pub fn area(self, mm2: f64) -> String {
        let mm2 = mm2 + 0.0; // an empty sum is -0
        match self {
            Self::Metric => format!("{:.1} m²", mm2 / 1e6),
            Self::Imperial => format!("{:.0} ft²", mm2 / (MM_PER_FOOT * MM_PER_FOOT)),
        }
    }

    /// Parses a typed length into millimetres. Explicit units always win; a
    /// bare number means centimetres in metric projects and inches in imperial.
    pub fn parse_length(self, text: &str) -> Result<f64, ParseLengthError> {
        let err = || ParseLengthError(text.trim().to_string());
        let s = text.trim().to_lowercase().replace(',', ".").replace('″', "\"").replace('′', "'");
        let num = |s: &str| -> Result<f64, ParseLengthError> {
            let v: f64 = s.trim().parse().map_err(|_| err())?;
            if v.is_finite() { Ok(v) } else { Err(err()) }
        };
        if let Some((feet, inches)) = s.split_once('\'').or_else(|| s.split_once("ft")) {
            let feet = num(feet)?;
            let inches = inches.trim().trim_end_matches('"').trim_end_matches("in");
            let inches = if inches.trim().is_empty() { 0.0 } else { num(inches)? };
            return Ok((feet.abs() * MM_PER_FOOT + inches * MM_PER_INCH).copysign(feet));
        }
        for (suffix, scale) in
            [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", MM_PER_INCH), ("\"", MM_PER_INCH)]
        {
            if let Some(n) = s.strip_suffix(suffix) {
                return Ok(num(n)? * scale);
            }
        }
        Ok(num(&s)?
            * match self {
                Self::Metric => 10.0,
                Self::Imperial => MM_PER_INCH,
            })
    }

    /// The editing grid that feels natural in this system.
    pub fn grid_step(self) -> f64 {
        match self {
            Self::Metric => 100.0,
            Self::Imperial => MM_PER_INCH * 3.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::UnitSystem::*;

    #[test]
    fn formats_lengths() {
        assert_eq!(Metric.length(3500.0), "3.50 m");
        assert_eq!(Metric.length(450.0), "45 cm");
        assert_eq!(Metric.length(125.0), "12.5 cm");
        assert_eq!(Metric.length(999.0), "1.00 m");
        assert_eq!(Imperial.length(3505.2), "11' 6\"");
        assert_eq!(Imperial.length(304.7), "1' 0\"");
        assert_eq!(Imperial.length(12.7), "½\"");
    }

    #[test]
    fn formats_areas() {
        assert_eq!(Metric.area(12_440_000.0), "12.4 m²");
        assert_eq!(Imperial.area(12_440_000.0), "134 ft²");
    }

    #[test]
    fn parses_lengths() {
        assert_eq!(Metric.parse_length("350"), Ok(3500.0));
        assert_eq!(Metric.parse_length("3,5 m"), Ok(3500.0));
        assert_eq!(Metric.parse_length("3500mm"), Ok(3500.0));
        assert_eq!(Imperial.parse_length("10"), Ok(254.0));
        assert!((Metric.parse_length("11' 6\"").unwrap() - 3505.2).abs() < 1e-9);
        assert!((Imperial.parse_length("11ft 6in").unwrap() - 3505.2).abs() < 1e-9);
        for bad in ["", "abc", "nan", "3x", "inf"] {
            assert!(Metric.parse_length(bad).is_err(), "{bad}");
        }
    }
}
