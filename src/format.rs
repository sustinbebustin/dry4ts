//! Renders candidate lists as text or JSON.
//!
//! Text uses two-decimal scores and two-space-indented locations. JSON uses
//! snake_case keys, 2-space indentation, and a trailing newline, with the empty
//! case marshaled as `"candidates": null` (matching the reference's nil slice).

use serde::Serialize;

use crate::candidate::Candidate;

/// Formats `score` to exactly two decimals using round-half-away-from-zero, to
/// match JS `toFixed(2)` (e.g. 0.125 -> "0.13"). Rust's `f64::round` rounds
/// half away from zero; the integer cents are formatted directly so the
/// default `{:.2}` formatter (round-half-to-even) never re-rounds.
fn format_two_dp(score: f64) -> String {
    if !score.is_finite() {
        // Mirror JS Number.prototype.toFixed for non-finite values.
        if score.is_nan() {
            return "NaN".to_string();
        }
        return if score > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let cents = (score * 100.0).round();
    let negative = cents < 0.0;
    let magnitude = cents.abs() as u64;
    let whole = magnitude / 100;
    let frac = magnitude % 100;
    let sign = if negative && magnitude != 0 { "-" } else { "" };
    format!("{sign}{whole}.{frac:02}")
}

#[derive(Serialize)]
struct JsonLocation {
    file: String,
    start_line: u32,
    end_line: u32,
}

#[derive(Serialize)]
struct JsonCandidate {
    score: f64,
    left: JsonLocation,
    right: JsonLocation,
    left_nodes: usize,
    right_nodes: usize,
}

#[derive(Serialize)]
struct JsonOutput {
    candidates: Option<Vec<JsonCandidate>>,
}

fn json_location(loc: &crate::location::Location) -> JsonLocation {
    JsonLocation {
        file: loc.file.clone(),
        start_line: loc.start_line,
        end_line: loc.end_line,
    }
}

/// Text output. Empty -> `No duplicate candidates found.\n`. Otherwise each
/// candidate is a three-line block joined by a blank line, with a trailing
/// newline. Scores use round-half-away-from-zero two-decimal formatting.
pub fn text(candidates: &[Candidate]) -> String {
    if candidates.is_empty() {
        return "No duplicate candidates found.\n".to_string();
    }
    let blocks: Vec<String> = candidates
        .iter()
        .map(|candidate| {
            format!(
                "DUPLICATE score={}\n  {}\n  {}",
                format_two_dp(candidate.score),
                candidate.left.line_range(),
                candidate.right.line_range(),
            )
        })
        .collect();
    format!("{}\n", blocks.join("\n\n"))
}

/// JSON output. Field order follows declaration order (serde preserves it):
/// score, left, right, left_nodes, right_nodes; file, start_line, end_line.
/// Empty -> `{"candidates": null}`. 2-space indented with a trailing newline.
/// `score` is the raw `f64` (full precision), not the 2dp text value.
///
/// `serde_json::to_string_pretty` does not fail for this owned, finite,
/// non-recursive struct; the unreachable failure is mapped to an empty-document
/// fallback rather than panicking.
pub fn json(candidates: &[Candidate]) -> String {
    let output = JsonOutput {
        candidates: if candidates.is_empty() {
            None
        } else {
            Some(
                candidates
                    .iter()
                    .map(|candidate| JsonCandidate {
                        score: candidate.score,
                        left: json_location(&candidate.left),
                        right: json_location(&candidate.right),
                        left_nodes: candidate.left_nodes,
                        right_nodes: candidate.right_nodes,
                    })
                    .collect(),
            )
        },
    };
    match serde_json::to_string_pretty(&output) {
        Ok(rendered) => format!("{rendered}\n"),
        Err(_) => "{\n  \"candidates\": null\n}\n".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::Location;

    fn sample() -> Candidate {
        Candidate::new(
            0.875,
            Location::new("a.ts".to_string(), 10, 14),
            Location::new("b.ts".to_string(), 20, 24),
            88,
            91,
        )
    }

    #[test]
    fn renders_a_candidate_with_two_decimal_rounding() {
        assert_eq!(
            text(&[sample()]),
            "DUPLICATE score=0.88\n  a.ts:10-14\n  b.ts:20-24\n"
        );
    }

    #[test]
    fn reports_empty_message_when_no_candidates() {
        assert_eq!(text(&[]), "No duplicate candidates found.\n");
    }

    #[test]
    fn joins_multiple_candidates_with_a_blank_line() {
        let other = Candidate::new(
            0.9,
            Location::new("c.ts".to_string(), 1, 5),
            Location::new("d.ts".to_string(), 1, 5),
            30,
            30,
        );
        assert_eq!(
            text(&[other, sample()]),
            "DUPLICATE score=0.90\n  c.ts:1-5\n  d.ts:1-5\n\nDUPLICATE score=0.88\n  a.ts:10-14\n  b.ts:20-24\n"
        );
    }

    #[test]
    fn json_uses_snake_case_keys_and_round_trips() {
        let rendered = json(&[sample()]);
        assert!(rendered.ends_with('\n'));
        let parsed: serde_json::Value = serde_json::from_str(&rendered).expect("valid json");
        let expected: serde_json::Value = serde_json::json!({
            "candidates": [
                {
                    "score": 0.875,
                    "left": { "file": "a.ts", "start_line": 10, "end_line": 14 },
                    "right": { "file": "b.ts", "start_line": 20, "end_line": 24 },
                    "left_nodes": 88,
                    "right_nodes": 91
                }
            ]
        });
        assert_eq!(parsed, expected);
    }

    #[test]
    fn json_marshals_empty_case_as_null() {
        assert_eq!(json(&[]), "{\n  \"candidates\": null\n}\n");
    }

    #[test]
    fn two_dp_rounds_half_away_from_zero() {
        assert_eq!(format_two_dp(0.125), "0.13");
        assert_eq!(format_two_dp(0.82), "0.82");
        assert_eq!(format_two_dp(1.0), "1.00");
        assert_eq!(format_two_dp(0.0), "0.00");
        assert_eq!(format_two_dp(0.8918918918918919), "0.89");
    }

    #[test]
    fn json_field_order_matches_contract() {
        let rendered = json(&[sample()]);
        let score_pos = rendered.find("\"score\"").expect("score key");
        let left_pos = rendered.find("\"left\"").expect("left key");
        let right_pos = rendered.find("\"right\"").expect("right key");
        let left_nodes_pos = rendered.find("\"left_nodes\"").expect("left_nodes key");
        let right_nodes_pos = rendered.find("\"right_nodes\"").expect("right_nodes key");
        assert!(score_pos < left_pos);
        assert!(left_pos < right_pos);
        assert!(right_pos < left_nodes_pos);
        assert!(left_nodes_pos < right_nodes_pos);
    }
}
