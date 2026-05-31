//! Deterministic test and benchmark input generators.
//!
//! This module is compiled into the library crate so benchmarks (which cannot
//! see `#[cfg(test)]` items) can import it as `dry4ts::testgen`. It is never
//! referenced by `main.rs` or `cli.rs`, so the compiler dead-code-eliminates it
//! from the shipped binary.
//!
//! All generators are fully deterministic: no randomness, no wall-clock reads.
//! A given (seed, n, depth, …) combination always produces the same byte string.
//! This property is the load-bearing contract — any change that alters output
//! for a previously-passing seed is a breaking change.

/// Controls how similar successive declarations are in a [`corpus`] output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Similarity {
    /// Every declaration is a byte-identical copy of the first.
    Identical,
    /// Every declaration has the same structure but different identifier names
    /// (Type-2 clones: rename-only). The normalizer must treat these as
    /// identical; a pair of Renamed declarations should score Jaccard 1.0.
    Renamed,
    /// Every even-indexed declaration differs by exactly one statement
    /// (one extra guard added to the body). Near-miss: fractional Jaccard,
    /// neither clearly identical nor clearly distinct.
    NearMiss,
    /// Every declaration uses a structurally different form (interface vs
    /// function). Pairs should score well below the default 0.82 threshold.
    Distinct,
}

/// Controls what kind of deep-nesting structure [`deep_nesting`] generates.
/// Each variant targets a different stack-overflow vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NestKind {
    /// Nested parentheses: `(((…value…)))`. Exercises the parser's paren
    /// handling, the shallowest overflow vector.
    Paren,
    /// Nested array literals: `[[[…value…]]]`. Exercises array expression
    /// parsing.
    Array,
    /// Nested object literals: `{k:{k:{k:…}}}`. Exercises object expression
    /// parsing.
    Object,
    /// Right-associative ternary chain: `a?1:a?1:…0`. No brackets; can
    /// overflow the parser without any paren/bracket nesting.
    Ternary,
    /// Member-access chain: `a.b.b.b.….b`. No brackets; parses fine but
    /// overflows the Visit walk and `node_count`/`fingerprint` at large depth.
    MemberChain,
    /// Binary-operator chain: `a+a+a+…+a`. No brackets; similar overflow
    /// vector to ternary but left-associative.
    BinaryChain,
}

/// A small, fixed vocabulary of seed-derived names. Index wraps modulo the
/// vocabulary size so every seed produces a valid, distinct-looking identifier.
const NAMES: &[&str] = &[
    "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa",
    "lambda", "mu", "nu", "xi", "omicron", "pi",
];

const TYPES: &[&str] = &[
    "number", "string", "boolean", "object", "symbol", "bigint", "number[]", "string[]",
];

/// Pick a name from the fixed vocabulary, rotating by `seed`.
fn name(seed: usize) -> &'static str {
    NAMES[seed % NAMES.len()]
}

/// Pick a type annotation from the fixed vocabulary, rotating by `seed`.
fn type_name(seed: usize) -> &'static str {
    TYPES[seed % TYPES.len()]
}

/// Generate a realistic multi-statement TypeScript function declaration.
///
/// The output contains a for-of loop with an if-branch and a push, sized
/// comfortably above the default `--min-lines 4` and `--min-nodes 20` filters.
/// All identifiers and literal values are derived from `seed`, so:
///
/// - `function_decl(n) == function_decl(n)` for all n  (determinism)
/// - `function_decl(m) != function_decl(n)` for m != n (distinct names)
///
/// Structurally the output is identical for all seeds — only names differ.
/// Two declarations with different seeds will score Jaccard 1.0 after
/// normalization (identifiers are erased).
pub fn function_decl(seed: usize) -> String {
    let fn_name = name(seed);
    let param = name(seed.wrapping_add(1));
    let elem = name(seed.wrapping_add(2));
    let result = name(seed.wrapping_add(3));
    let item_type = type_name(seed);
    // The threshold value in the if-branch is derived from seed so the literal
    // differs across seeds. Because literals are erased during normalization,
    // this does not affect fingerprints or Jaccard scores.
    let threshold = (seed % 10) as i32 + 1;

    format!(
        "\
export function {fn_name}({param}: {item_type}[]): {item_type}[] {{
  const {result}: {item_type}[] = [];
  for (const {elem} of {param}) {{
    if ({elem} > {threshold}) {{
      {result}.push({elem});
    }}
  }}
  return {result};
}}"
    )
}

/// Generate a corpus of `n` TypeScript declarations concatenated with newlines,
/// where successive declarations are controlled by `sim`.
///
/// The output is always the same for the same `(n, sim)` pair (determinism).
pub fn corpus(n: usize, sim: Similarity) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(n);
    for i in 0..n {
        let decl = match sim {
            Similarity::Identical => {
                // All copies share the same seed — byte-identical TS.
                function_decl(0)
            }
            Similarity::Renamed => {
                // Each copy uses a different seed, producing different names
                // but identical structure. The normalizer erases names, so
                // every pair scores Jaccard 1.0.
                function_decl(i)
            }
            Similarity::NearMiss => {
                // Even-indexed declarations are the base form; odd-indexed
                // declarations add an extra early-return guard so they differ
                // by one statement.
                if i % 2 == 0 {
                    function_decl(i)
                } else {
                    near_miss_decl(i)
                }
            }
            Similarity::Distinct => {
                // Alternate between a function and an interface so structure
                // alternates between completely different forms.
                if i % 2 == 0 {
                    function_decl(i)
                } else {
                    interface_decl(i)
                }
            }
        };
        parts.push(decl);
    }
    parts.join("\n\n")
}

/// A variant of [`function_decl`] that adds one extra guard statement before
/// the loop. Used by [`Similarity::NearMiss`] to produce pairs that are similar
/// but not identical.
fn near_miss_decl(seed: usize) -> String {
    let fn_name = name(seed);
    let param = name(seed.wrapping_add(1));
    let elem = name(seed.wrapping_add(2));
    let result = name(seed.wrapping_add(3));
    let item_type = type_name(seed);
    let threshold = (seed % 10) as i32 + 1;

    format!(
        "\
export function {fn_name}({param}: {item_type}[]): {item_type}[] {{
  const {result}: {item_type}[] = [];
  if ({param}.length === 0) {{
    return {result};
  }}
  for (const {elem} of {param}) {{
    if ({elem} > {threshold}) {{
      {result}.push({elem});
    }}
  }}
  return {result};
}}"
    )
}

/// A structurally distinct declaration (interface rather than function), used
/// by [`Similarity::Distinct`].
fn interface_decl(seed: usize) -> String {
    let iface_name = name(seed);
    let prop_a = name(seed.wrapping_add(1));
    let prop_b = name(seed.wrapping_add(2));
    let prop_c = name(seed.wrapping_add(3));
    let type_a = type_name(seed);
    let type_b = type_name(seed.wrapping_add(1));
    let type_c = type_name(seed.wrapping_add(2));

    format!(
        "\
export interface {iface_name} {{
  {prop_a}: {type_a};
  {prop_b}: {type_b};
  {prop_c}: {type_c};
  readonly id: string;
}}"
    )
}

/// Generate a deeply nested TypeScript expression wrapped in a minimal
/// function body, sized to exercise a specific stack-overflow vector.
///
/// The output is always the same for the same `(depth, kind)` pair. At large
/// depths these strings will trigger the robustness guards in the duplicate
/// finder (pre-parse nesting check, post-normalize depth cap); that is their
/// purpose.
pub fn deep_nesting(depth: usize, kind: NestKind) -> String {
    if depth == 0 {
        return "export function empty(): void {}".to_string();
    }
    let inner = build_nesting(depth, kind);
    format!("export function deep(): unknown {{\n  return {inner};\n}}")
}

/// Build the nested expression string without the surrounding function wrapper.
fn build_nesting(depth: usize, kind: NestKind) -> String {
    match kind {
        NestKind::Paren => {
            // (((…value…)))
            let open = "(".repeat(depth);
            let close = ")".repeat(depth);
            format!("{open}1{close}")
        }
        NestKind::Array => {
            // [[[…1…]]]
            let open = "[".repeat(depth);
            let close = "]".repeat(depth);
            format!("{open}1{close}")
        }
        NestKind::Object => {
            // {k:{k:{k:1}}}
            // Each level wraps the previous in `{k: …}`.
            let mut s = "1".to_string();
            for _ in 0..depth {
                s = format!("{{k: {s}}}");
            }
            s
        }
        NestKind::Ternary => {
            // a?1:a?1:…0  (right-associative, no brackets)
            // depth levels of `a?1:` followed by a final `0`.
            let mut s = "0".to_string();
            for _ in 0..depth {
                s = format!("a?1:{s}");
            }
            s
        }
        NestKind::MemberChain => {
            // a.b.b.b.….b  (no brackets)
            // `a` followed by depth `.b` segments.
            let chain: String = ".b".repeat(depth);
            format!("a{chain}")
        }
        NestKind::BinaryChain => {
            // a+a+a+…+a  (left-associative, no brackets)
            // depth+1 operands joined by `+`.
            let segments: Vec<&str> = std::iter::repeat_n("a", depth + 1).collect();
            segments.join("+")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Determinism ---

    #[test]
    fn function_decl_is_deterministic() {
        assert_eq!(function_decl(7), function_decl(7));
    }

    #[test]
    fn function_decl_differs_across_seeds() {
        // Different seeds should produce different identifier names, though the
        // structure is identical.
        assert_ne!(function_decl(0), function_decl(1));
    }

    #[test]
    fn corpus_identical_is_deterministic() {
        assert_eq!(
            corpus(3, Similarity::Identical),
            corpus(3, Similarity::Identical)
        );
    }

    #[test]
    fn corpus_renamed_is_deterministic() {
        assert_eq!(
            corpus(3, Similarity::Renamed),
            corpus(3, Similarity::Renamed)
        );
    }

    #[test]
    fn corpus_near_miss_is_deterministic() {
        assert_eq!(
            corpus(3, Similarity::NearMiss),
            corpus(3, Similarity::NearMiss)
        );
    }

    #[test]
    fn corpus_distinct_is_deterministic() {
        assert_eq!(
            corpus(3, Similarity::Distinct),
            corpus(3, Similarity::Distinct)
        );
    }

    // --- Output shape / size ---

    #[test]
    fn function_decl_clears_min_lines() {
        // Must exceed the default --min-lines 4 filter.
        let decl = function_decl(0);
        let lines: usize = decl.lines().count();
        assert!(lines >= 4, "expected >= 4 lines, got {lines}");
    }

    #[test]
    fn corpus_zero_declarations_is_empty() {
        assert_eq!(corpus(0, Similarity::Identical), "");
    }

    #[test]
    fn corpus_one_declaration_equals_function_decl() {
        assert_eq!(corpus(1, Similarity::Renamed), function_decl(0));
    }

    #[test]
    fn corpus_n_declarations_contains_n_export_keywords() {
        let n = 5;
        let src = corpus(n, Similarity::Renamed);
        // Every declaration begins with `export function` or `export interface`.
        let count = src.matches("export ").count();
        assert_eq!(count, n, "expected {n} `export` keywords, got {count}");
    }

    #[test]
    fn corpus_identical_all_identical_declarations() {
        let src = corpus(4, Similarity::Identical);
        // All 4 declarations must be the same string. Split on double-newline.
        let decls: Vec<&str> = src.split("\n\n").collect();
        assert_eq!(decls.len(), 4);
        assert!(decls.windows(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn corpus_distinct_alternates_forms() {
        let src = corpus(4, Similarity::Distinct);
        // Even declarations are functions; odd are interfaces.
        assert!(src.contains("for (const"), "should contain a for-of loop");
        assert!(
            src.contains("interface"),
            "should contain an interface declaration"
        );
    }

    // --- deep_nesting shape ---

    #[test]
    fn deep_nesting_paren_matches_requested_depth() {
        let s = deep_nesting(5, NestKind::Paren);
        // 5 opening parens inside the expression.
        let open_count = s.chars().filter(|&c| c == '(').count();
        // The function wrapper itself contributes 1 `(` via `return (((((1)))))`.
        // The nesting of depth 5 adds 5 `(` in the return expression.
        // There is 1 `{` for the function body but no `(` there except the return.
        // Actually the function signature `deep()` adds 2 parens.
        // Count only the ones inside the return value by checking the substring.
        let inner = build_nesting(5, NestKind::Paren);
        assert_eq!(inner, "(((((1)))))");
        let _ = open_count; // used above via `inner` check
    }

    #[test]
    fn deep_nesting_array_matches_requested_depth() {
        let inner = build_nesting(4, NestKind::Array);
        assert_eq!(inner, "[[[[1]]]]");
    }

    #[test]
    fn deep_nesting_object_matches_requested_depth() {
        let inner = build_nesting(3, NestKind::Object);
        assert_eq!(inner, "{k: {k: {k: 1}}}");
    }

    #[test]
    fn deep_nesting_ternary_matches_requested_depth() {
        let inner = build_nesting(3, NestKind::Ternary);
        assert_eq!(inner, "a?1:a?1:a?1:0");
    }

    #[test]
    fn deep_nesting_member_chain_matches_requested_depth() {
        // depth 4 -> a.b.b.b.b (4 `.b` segments)
        let inner = build_nesting(4, NestKind::MemberChain);
        assert_eq!(inner, "a.b.b.b.b");
    }

    #[test]
    fn deep_nesting_binary_chain_matches_requested_depth() {
        // depth 3 -> a+a+a+a (3+1=4 operands)
        let inner = build_nesting(3, NestKind::BinaryChain);
        assert_eq!(inner, "a+a+a+a");
    }

    #[test]
    fn deep_nesting_zero_returns_empty_function() {
        let s = deep_nesting(0, NestKind::Paren);
        assert!(s.contains("export function empty"), "got: {s}");
    }

    #[test]
    fn deep_nesting_wraps_in_function_body() {
        for kind in [
            NestKind::Paren,
            NestKind::Array,
            NestKind::Object,
            NestKind::Ternary,
            NestKind::MemberChain,
            NestKind::BinaryChain,
        ] {
            let s = deep_nesting(3, kind);
            assert!(
                s.starts_with("export function deep()"),
                "expected function wrapper for {kind:?}, got: {s}"
            );
        }
    }

    #[test]
    fn deep_nesting_is_deterministic() {
        for kind in [
            NestKind::Paren,
            NestKind::Array,
            NestKind::Object,
            NestKind::Ternary,
            NestKind::MemberChain,
            NestKind::BinaryChain,
        ] {
            assert_eq!(
                deep_nesting(100, kind),
                deep_nesting(100, kind),
                "non-deterministic for {kind:?}"
            );
        }
    }
}
